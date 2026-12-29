//! Standalone CSV Attack executor & dry-run planner (external diamond edge, no redline).
//!
//! Intentionally keeps its own geometry, 8-slice mapping, and drop planning helpers
//! so SmartFarm code is never disturbed.

use crate::attack::models::{AttackBar, AttackSlot, AttackSummary, LootInfo, UnitKind};
use crate::attack::smart_farm::{monitor_battle_until_end, Side4};
use crate::attack_csv::{parse_u64_range, AttackCsv, CsvStep, DropCommand, MakeCommand};
use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::click::rand_range;
use crate::screen::{capture_screen, detect_screen_in_context, ScreenContext, ScreenStep};
use xbemod_vision::ColorAnalyzer;
use crate::village::scenery::ScanScope;
use crate::village::size::get_village_size_with_scope;
use anyhow::Result;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Safe deploy bounds `(min_x, max_x, min_y, max_y)` calibrated specifically for CSV on 1080x760.
/// Kept separate from `AttackRoiConfig::deploy_bounds` so SmartFarm stays untouched.
pub const CSV_DEPLOY_BOUNDS: (i32, i32, i32, i32) = (18, 1062, 58, 635);

/// Half of a standard 44x44 Clash of Clans village (edge midpoint -> village center in tiles).
pub const CSV_HALF_VILLAGE_TILES: f32 = 22.0;

/// Compute zoom-aware perpendicular pixels-per-tile directly from the detected village diamond.
pub fn diamond_tile_px(diamond: (i32, i32, i32, i32)) -> f32 {
    let half_w = ((diamond.1 - diamond.0) as f32 * 0.5).abs().max(1.0);
    let half_h = ((diamond.3 - diamond.2) as f32 * 0.5).abs().max(1.0);
    let dist_edge_to_center = 0.5 * (half_w * half_w + half_h * half_h).sqrt();
    (dist_edge_to_center / CSV_HALF_VILLAGE_TILES).max(1.0)
}

/// Eight half-edges around the village diamond (matches AutoIt `Slice8` / `ParseAttackCSV` table).
///
/// Each variant splits one of the 4 outer edges at its midpoint:
/// - `UP` = upper half (closer to Top/Left/Right corner above the midpoint)
/// - `DOWN` = lower half (closer to Bottom/Left/Right corner below the midpoint)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slice8 {
    TopLeftUp,
    TopLeftDown,
    TopRightUp,
    TopRightDown,
    BottomLeftUp,
    BottomLeftDown,
    BottomRightUp,
    BottomRightDown,
}

impl Slice8 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeftUp => "TOP-LEFT-UP",
            Self::TopLeftDown => "TOP-LEFT-DOWN",
            Self::TopRightUp => "TOP-RIGHT-UP",
            Self::TopRightDown => "TOP-RIGHT-DOWN",
            Self::BottomLeftUp => "BOTTOM-LEFT-UP",
            Self::BottomLeftDown => "BOTTOM-LEFT-DOWN",
            Self::BottomRightUp => "BOTTOM-RIGHT-UP",
            Self::BottomRightDown => "BOTTOM-RIGHT-DOWN",
        }
    }

    pub fn parent_edge(self) -> Side4 {
        match self {
            Self::TopLeftUp | Self::TopLeftDown => Side4::TopLeft,
            Self::TopRightUp | Self::TopRightDown => Side4::TopRight,
            Self::BottomLeftUp | Self::BottomLeftDown => Side4::BottomLeft,
            Self::BottomRightUp | Self::BottomRightDown => Side4::BottomRight,
        }
    }

    /// Returns `(ext_corner, edge_midpoint)` on the given `diamond = (left, right, top, bottom)`.
    /// `EXT-INT` runs `ext_corner -> edge_midpoint`; `INT-EXT` runs `edge_midpoint -> ext_corner`.
    pub fn ext_int_segment(self, diamond: (i32, i32, i32, i32)) -> ((f32, f32), (f32, f32)) {
        let (left, right, top, bottom) = (
            diamond.0 as f32,
            diamond.1 as f32,
            diamond.2 as f32,
            diamond.3 as f32,
        );
        let mid_x = (left + right) * 0.5;
        let mid_y = (top + bottom) * 0.5;

        let t = (mid_x, top);
        let b = (mid_x, bottom);
        let l = (left, mid_y);
        let r = (right, mid_y);

        let m_tl = ((l.0 + t.0) * 0.5, (l.1 + t.1) * 0.5);
        let m_tr = ((t.0 + r.0) * 0.5, (t.1 + r.1) * 0.5);
        let m_bl = ((l.0 + b.0) * 0.5, (l.1 + b.1) * 0.5);
        let m_br = ((r.0 + b.0) * 0.5, (r.1 + b.1) * 0.5);

        match self {
            Self::TopLeftUp => (t, m_tl),
            Self::TopLeftDown => (l, m_tl),
            Self::TopRightUp => (t, m_tr),
            Self::TopRightDown => (r, m_tr),
            Self::BottomLeftUp => (l, m_bl),
            Self::BottomLeftDown => (b, m_bl),
            Self::BottomRightUp => (r, m_br),
            Self::BottomRightDown => (b, m_br),
        }
    }
}

/// Result of planning a single `MAKE` directive.
#[derive(Debug, Clone)]
pub struct PlannedVector {
    pub line_no: usize,
    pub vector: String,
    pub side_raw: String,
    pub slice8: Option<Slice8>,
    pub add_tiles: i32,
    pub versus: String,
    pub target_building: Option<String>,
    pub points: Vec<(i32, i32)>,
    pub skip_reason: Option<String>,
}

/// Full dry-run preview of a CSV attack script on a concrete diamond/bounds.
#[derive(Debug, Clone)]
pub struct CsvDryRunPlan {
    pub main_side: Side4,
    pub forced_side_raw: String,
    pub diamond: (i32, i32, i32, i32),
    pub deploy_bounds: (i32, i32, i32, i32),
    pub tile_px: f32,
    pub vectors: Vec<PlannedVector>,
    pub ok_count: usize,
    pub skipped_count: usize,
}

/// Deterministic helper for `resolve_main_side` (unit tests & reproducible previews).
pub fn resolve_main_side_deterministic(forced_side: &str, pick_second: bool, quad_idx: u8) -> Side4 {
    let s = forced_side.trim().to_ascii_uppercase();
    match s.as_str() {
        "TOP-LEFT" | "LEFT-TOP" | "TL" => Side4::TopLeft,
        "TOP-RIGHT" | "RIGHT-TOP" | "TR" => Side4::TopRight,
        "BOTTOM-LEFT" | "LEFT-BOTTOM" | "BL" => Side4::BottomLeft,
        "BOTTOM-RIGHT" | "RIGHT-BOTTOM" | "BR" => Side4::BottomRight,
        "TOP-RAND" => {
            if pick_second {
                Side4::TopRight
            } else {
                Side4::TopLeft
            }
        }
        "BOTTOM-RAND" => {
            if pick_second {
                Side4::BottomRight
            } else {
                Side4::BottomLeft
            }
        }
        "LEFT-RAND" => {
            if pick_second {
                Side4::BottomLeft
            } else {
                Side4::TopLeft
            }
        }
        "RIGHT-RAND" => {
            if pick_second {
                Side4::BottomRight
            } else {
                Side4::TopRight
            }
        }
        "RANDOM" => match quad_idx % 4 {
            0 => Side4::TopLeft,
            1 => Side4::TopRight,
            2 => Side4::BottomLeft,
            _ => Side4::BottomRight,
        },
        _ => Side4::TopLeft,
    }
}

/// Resolve CSV `SIDE` forced keyword (`TOP-LEFT`, `TOP-RIGHT`, `BOTTOM-LEFT`, `BOTTOM-RIGHT`,
/// `TOP-RAND`, `BOTTOM-RAND`, `LEFT-RAND`, `RIGHT-RAND`, `RANDOM`).
pub fn resolve_main_side(forced_side: &str) -> Side4 {
    let pick_second = rand_range(0, 1) == 1;
    let quad_idx = rand_range(0, 3).max(0) as u8;
    resolve_main_side_deterministic(forced_side, pick_second, quad_idx)
}

/// Resolve CSV `MAKE` side string relative to `main_side` using the exact AutoIt 8-slice table
/// (`ParseAttackCSV.au3 L824-861`).
pub fn resolve_csv_slice8(main_side: Side4, side_str: &str) -> Option<Slice8> {
    let s = side_str.trim().to_ascii_uppercase();

    // Direct absolute slice overrides if explicitly written in custom CSVs
    match s.as_str() {
        "TOP-LEFT-UP" | "TL-UP" => return Some(Slice8::TopLeftUp),
        "TOP-LEFT-DOWN" | "TL-DOWN" => return Some(Slice8::TopLeftDown),
        "TOP-RIGHT-UP" | "TR-UP" => return Some(Slice8::TopRightUp),
        "TOP-RIGHT-DOWN" | "TR-DOWN" => return Some(Slice8::TopRightDown),
        "BOTTOM-LEFT-UP" | "BL-UP" => return Some(Slice8::BottomLeftUp),
        "BOTTOM-LEFT-DOWN" | "BL-DOWN" => return Some(Slice8::BottomLeftDown),
        "BOTTOM-RIGHT-UP" | "BR-UP" => return Some(Slice8::BottomRightUp),
        "BOTTOM-RIGHT-DOWN" | "BR-DOWN" => return Some(Slice8::BottomRightDown),
        "RANDOM" => {
            let pick = rand_range(0, 7).max(0) as usize;
            return Some([
                Slice8::TopLeftUp,
                Slice8::TopLeftDown,
                Slice8::TopRightUp,
                Slice8::TopRightDown,
                Slice8::BottomLeftUp,
                Slice8::BottomLeftDown,
                Slice8::BottomRightUp,
                Slice8::BottomRightDown,
            ][pick]);
        }
        _ => {}
    }

    let out = match main_side {
        Side4::TopLeft => match s.as_str() {
            "FRONT-LEFT" => Slice8::TopLeftUp,
            "FRONT-RIGHT" => Slice8::TopLeftDown,
            "RIGHT-FRONT" => Slice8::BottomLeftUp,
            "RIGHT-BACK" => Slice8::BottomLeftDown,
            "LEFT-FRONT" => Slice8::TopRightUp,
            "LEFT-BACK" => Slice8::TopRightDown,
            "BACK-LEFT" => Slice8::BottomRightUp,
            "BACK-RIGHT" => Slice8::BottomRightDown,
            _ => return None,
        },
        Side4::TopRight => match s.as_str() {
            "FRONT-LEFT" => Slice8::TopRightDown,
            "FRONT-RIGHT" => Slice8::TopRightUp,
            "RIGHT-FRONT" => Slice8::TopLeftUp,
            "RIGHT-BACK" => Slice8::TopLeftDown,
            "LEFT-FRONT" => Slice8::BottomRightUp,
            "LEFT-BACK" => Slice8::BottomRightDown,
            "BACK-LEFT" => Slice8::BottomLeftDown,
            "BACK-RIGHT" => Slice8::BottomLeftUp,
            _ => return None,
        },
        Side4::BottomLeft => match s.as_str() {
            "FRONT-LEFT" => Slice8::BottomLeftUp,
            "FRONT-RIGHT" => Slice8::BottomLeftDown,
            "RIGHT-FRONT" => Slice8::BottomRightDown,
            "RIGHT-BACK" => Slice8::BottomRightUp,
            "LEFT-FRONT" => Slice8::TopLeftDown,
            "LEFT-BACK" => Slice8::TopLeftUp,
            "BACK-LEFT" => Slice8::TopRightUp,
            "BACK-RIGHT" => Slice8::TopRightDown,
            _ => return None,
        },
        Side4::BottomRight => match s.as_str() {
            "FRONT-LEFT" => Slice8::BottomRightDown,
            "FRONT-RIGHT" => Slice8::BottomRightUp,
            "RIGHT-FRONT" => Slice8::TopRightDown,
            "RIGHT-BACK" => Slice8::TopRightUp,
            "LEFT-FRONT" => Slice8::BottomLeftDown,
            "LEFT-BACK" => Slice8::BottomLeftUp,
            "BACK-LEFT" => Slice8::TopLeftDown,
            "BACK-RIGHT" => Slice8::TopLeftUp,
            _ => return None,
        },
    };
    Some(out)
}

/// Normalized outward normal for an isometric diamond edge (`+` outward, `-` inward toward center).
fn isometric_outward_normal(side: Side4, diamond: (i32, i32, i32, i32)) -> (f32, f32) {
    let half_w = ((diamond.1 - diamond.0) as f32 * 0.5).abs().max(1.0);
    let half_h = ((diamond.3 - diamond.2) as f32 * 0.5).abs().max(1.0);
    let (sx, sy) = match side {
        Side4::TopLeft => (-half_w, -half_h),
        Side4::TopRight => (half_w, -half_h),
        Side4::BottomLeft => (-half_w, half_h),
        Side4::BottomRight => (half_w, half_h),
    };
    let len = (sx * sx + sy * sy).sqrt().max(1e-6);
    (sx / len, sy / len)
}

/// Liang-Barsky segment clipping against `(min_x, max_x, min_y, max_y)`.
fn clip_segment_to_bounds(
    a: (f32, f32),
    b: (f32, f32),
    bounds: (i32, i32, i32, i32),
) -> Option<((f32, f32), (f32, f32))> {
    let (min_x, max_x, min_y, max_y) = (
        bounds.0 as f32,
        bounds.1 as f32,
        bounds.2 as f32,
        bounds.3 as f32,
    );
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let mut t0 = 0.0_f32;
    let mut t1 = 1.0_f32;

    for (p, q) in [
        (-dx, a.0 - min_x),
        (dx, max_x - a.0),
        (-dy, a.1 - min_y),
        (dy, max_y - a.1),
    ] {
        if p.abs() < 1e-6 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }

    Some(((a.0 + t0 * dx, a.1 + t0 * dy), (a.0 + t1 * dx, a.1 + t1 * dy)))
}

fn interpolate_f32(a: (f32, f32), b: (f32, f32), count: usize) -> Vec<(i32, i32)> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![(((a.0 + b.0) * 0.5).round() as i32, ((a.1 + b.1) * 0.5).round() as i32)];
    }
    let denom = (count - 1) as f32;
    (0..count)
        .map(|i| {
            let t = i as f32 / denom;
            (
                (a.0 + (b.0 - a.0) * t).round() as i32,
                (a.1 + (b.1 - a.1) * t).round() as i32,
            )
        })
        .collect()
}

/// Build a `MAKE` vector directly from the external village diamond edge (no redline).
///
/// Positive `add_tiles` pushes outward from the edge; negative `add_tiles` pushes inward
/// toward the village center (for Spell drops).
pub fn build_make_vector(
    cmd: &MakeCommand,
    diamond: (i32, i32, i32, i32),
    main_side: Side4,
    tile_px_override: Option<f32>,
    bounds: (i32, i32, i32, i32),
    apply_jitter: bool,
) -> std::result::Result<(Slice8, Vec<(i32, i32)>), String> {
    if let Some(bldg) = &cmd.target_building {
        return Err(format!("building_target_unsupported:{}", bldg));
    }
    let Some(slice8) = resolve_csv_slice8(main_side, &cmd.side) else {
        return Err(format!("unknown_side:{}", cmd.side));
    };

    let tile_px = tile_px_override
        .unwrap_or_else(|| diamond_tile_px(diamond))
        .max(1.0);
    let (ext_pt, int_pt) = slice8.ext_int_segment(diamond);
    let (nx, ny) = isometric_outward_normal(slice8.parent_edge(), diamond);
    let shift = cmd.add_tiles as f32 * tile_px;

    let shifted_ext = (ext_pt.0 + nx * shift, ext_pt.1 + ny * shift);
    let shifted_int = (int_pt.0 + nx * shift, int_pt.1 + ny * shift);

    let v = cmd.versus.trim().to_ascii_uppercase();
    let (ordered_a, ordered_b) = if v == "INT-EXT" {
        (shifted_int, shifted_ext)
    } else {
        (shifted_ext, shifted_int)
    };

    let (p0, p1) = clip_segment_to_bounds(ordered_a, ordered_b, bounds).unwrap_or((
        (
            ordered_a.0.clamp(bounds.0 as f32, bounds.1 as f32),
            ordered_a.1.clamp(bounds.2 as f32, bounds.3 as f32),
        ),
        (
            ordered_b.0.clamp(bounds.0 as f32, bounds.1 as f32),
            ordered_b.1.clamp(bounds.2 as f32, bounds.3 as f32),
        ),
    ));

    let count = cmd.drop_points.max(1) as usize;
    let mut pts = interpolate_f32(p0, p1, count);

    if apply_jitter {
        let rx = cmd.random_x as i32;
        let ry = cmd.random_y as i32;
        for pt in &mut pts {
            if rx > 0 {
                pt.0 += rand_range(-rx, rx);
            }
            if ry > 0 {
                pt.1 += rand_range(-ry, ry);
            }
            pt.0 = pt.0.clamp(bounds.0, bounds.1);
            pt.1 = pt.1.clamp(bounds.2, bounds.3);
        }
    } else {
        for pt in &mut pts {
            pt.0 = pt.0.clamp(bounds.0, bounds.1);
            pt.1 = pt.1.clamp(bounds.2, bounds.3);
        }
    }

    Ok((slice8, pts))
}

/// Build a deterministic dry-run plan for all `MAKE` lines in `csv` (for Vision Tester preview).
pub fn plan_csv_dry_run(
    csv: &AttackCsv,
    diamond: (i32, i32, i32, i32),
    main_side: Side4,
    tile_px_override: Option<f32>,
    deploy_bounds: (i32, i32, i32, i32),
) -> CsvDryRunPlan {
    let tile_px = tile_px_override
        .unwrap_or_else(|| diamond_tile_px(diamond))
        .max(1.0);
    let mut vectors = Vec::with_capacity(csv.make.len());
    let mut ok_count = 0usize;
    let mut skipped_count = 0usize;

    for cmd in &csv.make {
        match build_make_vector(cmd, diamond, main_side, Some(tile_px), deploy_bounds, false) {
            Ok((slice8, pts)) => {
                ok_count += 1;
                vectors.push(PlannedVector {
                    line_no: cmd.line_no,
                    vector: cmd.vector.clone(),
                    side_raw: cmd.side.clone(),
                    slice8: Some(slice8),
                    add_tiles: cmd.add_tiles,
                    versus: cmd.versus.clone(),
                    target_building: cmd.target_building.clone(),
                    points: pts,
                    skip_reason: None,
                });
            }
            Err(reason) => {
                skipped_count += 1;
                vectors.push(PlannedVector {
                    line_no: cmd.line_no,
                    vector: cmd.vector.clone(),
                    side_raw: cmd.side.clone(),
                    slice8: None,
                    add_tiles: cmd.add_tiles,
                    versus: cmd.versus.clone(),
                    target_building: cmd.target_building.clone(),
                    points: Vec::new(),
                    skip_reason: Some(reason),
                });
            }
        }
    }

    CsvDryRunPlan {
        main_side,
        forced_side_raw: csv.side.forced_side.clone(),
        diamond,
        deploy_bounds,
        tile_px,
        vectors,
        ok_count,
        skipped_count,
    }
}

/// Parse delay string like `"50-70"` or `"200"` into milliseconds.
pub fn parse_delay_ms(spec: &str) -> u64 {
    let (lo, hi) = parse_u64_range(spec);
    if lo == hi {
        lo
    } else {
        rand_range(lo.min(i32::MAX as u64) as i32, hi.min(i32::MAX as u64) as i32).max(0) as u64
    }
}

/// Parse quantity string like `"8"` or `"4-8"` (minimum 1).
pub fn parse_qty(spec: &str) -> u32 {
    let (lo, hi) = parse_u64_range(spec);
    let lo = lo.max(1).min(u32::MAX as u64) as u32;
    let hi = hi.max(lo as u64).min(u32::MAX as u64) as u32;
    if lo == hi {
        lo
    } else {
        rand_range(lo as i32, hi as i32).max(1) as u32
    }
}

/// Distribute `total_qty` evenly across `num_indices` (AutoIt `qtyxpoint` + `extraunit`).
pub fn split_qty_across_indices(total_qty: u32, num_indices: usize) -> Vec<u32> {
    if num_indices == 0 {
        return Vec::new();
    }
    let n = num_indices as u32;
    let base = total_qty / n;
    let extra = (total_qty % n) as usize;
    (0..num_indices)
        .map(|i| base + if i < extra { 1 } else { 0 })
        .collect()
}

/// Parse 1-based point index specification (`"1"`, `"1-5"`, `"1,3,5"`, `"0"` = all).
pub fn parse_indices(spec: &str, max_len: usize) -> Vec<usize> {
    if max_len == 0 {
        return Vec::new();
    }
    let s = spec.trim();
    if s.is_empty() || s == "0" {
        return (0..max_len).collect();
    }
    let mut out = Vec::new();
    for part in s.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once('-') {
            let start = a.trim().parse::<usize>().unwrap_or(1).max(1);
            let end = b.trim().parse::<usize>().unwrap_or(start).min(max_len);
            if start <= end {
                for idx in start..=end {
                    out.push(idx - 1);
                }
            }
        } else if let Ok(v) = p.parse::<usize>() {
            if v >= 1 && v <= max_len {
                out.push(v - 1);
            }
        }
    }
    out
}

/// Parse vector selector (`"A"`, `"M-N"`, `"A,C,E"`).
pub fn parse_vector_keys(spec: &str) -> Vec<String> {
    let s = spec.trim().to_ascii_uppercase();
    if s.is_empty() {
        return Vec::new();
    }
    if s.contains(',') {
        return s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
    }
    if let Some((a, b)) = s.split_once('-') {
        let ta = a.trim();
        let tb = b.trim();
        if ta.len() == 1 && tb.len() == 1 {
            let c1 = ta.chars().next().unwrap();
            let c2 = tb.chars().next().unwrap();
            if c1.is_ascii_alphabetic() && c2.is_ascii_alphabetic() && c1 <= c2 {
                return (c1..=c2).map(|c| c.to_string()).collect();
            }
        }
        return vec![ta.to_string(), tb.to_string()];
    }
    vec![s]
}

/// Complete alias table matching real template stems in `assets/templates/attack_bar/`.
pub fn unit_aliases(name: &str) -> &'static [&'static str] {
    match name.trim().to_ascii_lowercase().as_str() {
        // Normal Elixir / Dark troops
        "barb" | "barbarian" => &["Barbarian"],
        "arch" | "archer" => &["Archer"],
        "giant" => &["Giant"],
        "gobl" | "goblin" => &["Goblin"],
        "wall" | "wallbreaker" => &["WallBreaker"],
        "ball" | "balloon" => &["Balloon"],
        "wiza" | "wizard" => &["Wizard"],
        "heal" | "healer" => &["Healer"],
        "drag" | "dragon" => &["Dragon"],
        "pekk" | "pekka" => &["Pekka"],
        "babyd" | "babydragon" => &["BabyDragon"],
        "mine" | "miner" => &["Miner"],
        "edrag" | "electrodragon" => &["ElectroDragon"],
        "yeti" => &["Yeti"],
        "rdrag" | "dragr" | "dragonrider" => &["DragonRider"],
        "etitan" | "electrotitan" => &["ElectroTitan"],
        "rootr" | "rootrider" => &["RootRider"],
        "thrower" | "throwel" => &["Thrower"],
        "meteorgolem" | "mgolem" => &["MeteorGolem"],
        "druid" => &["Druid"],
        "mini" | "minion" => &["Minion"],
        "hogs" | "hogrider" => &["HogRider"],
        "valk" | "valkyrie" => &["Valkyrie"],
        "gole" | "golem" => &["Golem"],
        "witc" | "witch" => &["Witch"],
        "lava" | "lavahound" => &["LavaHound"],
        "bowl" | "bowler" => &["Bowler"],
        "iceg" | "icegolem" => &["IceGolem"],
        "hunt" | "headhunter" => &["Headhunter"],
        "appward" | "apprenticewarden" => &["ApprenticeWarden"],
        "furn" | "furnace" => &["Furnace"],
        // Super troops
        "sbarb" | "superbarb" | "superbarbarian" => &["SuperBarbarian"],
        "sarch" | "superarch" | "superarcher" => &["SuperArcher"],
        "sgiant" | "supergiant" => &["SuperGiant"],
        "sgob" | "sgobl" | "sneakygob" | "sneakygoblin" => &["SneakyGoblin"],
        "swall" | "swallb" | "superwall" | "superwallbreaker" => &["SuperWallBreaker"],
        "rball" | "rockb" | "rocketball" | "rocketballoon" => &["RocketBalloon"],
        "swiza" | "superwiz" | "superwizard" => &["SuperWizard"],
        "sdrag" | "superdrag" | "superdragon" => &["SuperDragon"],
        "idrag" | "infdrag" | "infernodragon" => &["InfernoDragon"],
        "smini" | "superminion" => &["SuperMinion"],
        "svalk" | "supervalk" | "supervalkyrie" => &["SuperValkyrie"],
        "switc" | "superwitch" => &["SuperWitch"],
        "ihound" | "icehound" => &["IceHound"],
        "sbowl" | "superbowl" | "superbowler" => &["SuperBowler"],
        "sminer" | "smin" | "superminer" => &["SuperMiner"],
        "shog" | "shogr" | "superhog" | "superhogrider" => &["SuperHogRider"],
        "syeti" | "superyeti" => &["SuperYeti"],
        // Spells
        "lspell" | "lightning" | "lightningspell" => &["LightningSpell"],
        "hspell" | "healspell" | "healingspell" => &["HealSpell"],
        "rspell" | "rage" | "ragespell" => &["RageSpell"],
        "jspell" | "jump" | "jumpspell" => &["JumpSpell"],
        "fspell" | "freeze" | "freezespell" => &["FreezeSpell"],
        "cspell" | "clone" | "clonespell" => &["CloneSpell"],
        "ispell" | "invis" | "invisibility" | "invisibilityspell" => &["InvisibilitySpell"],
        "rclspell" | "recall" | "recallspell" => &["RecallSpell"],
        "revspell" | "revive" | "revivespell" => &["ReviveSpell"],
        "pspell" | "poison" | "poisonspell" => &["PoisonSpell"],
        "espell" | "earthquake" | "earthquakespell" => &["EarthquakeSpell"],
        "haspell" | "haste" | "hastespell" => &["HasteSpell"],
        "skspell" | "skeleton" | "skeletonspell" => &["SkeletonSpell"],
        "bspell" | "bat" | "batspell" => &["BatSpell"],
        "ogspell" | "overgrowth" | "overgrowthspell" => &["OverGrowthSpell"],
        "ibspell" | "iceblock" | "iceblockspell" => &["IceBlockSpell"],
        "tspell" | "totem" | "totemspell" => &["TotemSpell"],
        // Heroes
        "king" | "barbarianking" => &["BarbarianKing"],
        "queen" | "archerqueen" => &["ArcherQueen"],
        "warden" | "grandwarden" => &["GrandWarden"],
        "champion" | "royalchampion" => &["RoyalChampion"],
        "minionp" | "prince" | "minionprince" => &["MinionPrince"],
        "duke" | "dragonduke" => &["DragonDuke"],
        // Sieges & Clan Castle
        "wallw" | "wallwrecker" => &["WallWrecker"],
        "battleb" | "battleblimp" => &["BattleBlimp"],
        "stones" | "stoneslammer" => &["StoneSlammer"],
        "siegeb" | "siegebarracks" => &["SiegeBarracks"],
        "logl" | "loglauncher" => &["LogLauncher"],
        "flamef" | "flameflinger" => &["FlameFlinger"],
        "battled" | "battledrill" => &["BattleDrill"],
        "troopl" | "trooplauncher" => &["TroopLauncher"],
        "castle" | "clancastle" | "cc" => &[
            "ClanCastle",
            "WallWrecker",
            "BattleBlimp",
            "StoneSlammer",
            "SiegeBarracks",
            "LogLauncher",
            "FlameFlinger",
            "BattleDrill",
            "TroopLauncher",
        ],
        _ => &[],
    }
}

fn find_slot_pos(bar: &AttackBar, troop_name: &str) -> Option<usize> {
    let target = troop_name.trim();
    if let Some(pos) = bar
        .slots
        .iter()
        .position(|s| s.amount > 0 && s.name.eq_ignore_ascii_case(target))
    {
        return Some(pos);
    }
    let aliases = unit_aliases(target);
    bar.slots.iter().position(|s| {
        s.amount > 0 && aliases.iter().any(|a| s.name.eq_ignore_ascii_case(a))
    })
}

/// Single planned tap within a `DROP` directive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedDropTap {
    pub pt_idx: usize,
    pub vkey: String,
    pub x: i32,
    pub y: i32,
    /// True on the last tap of the last vector for a non-final index (`delay_change` applies).
    pub change_after: bool,
}

/// Flatten a `DROP` command into its exact symmetrical tap order (outer = `index`, inner = `vector`).
pub fn build_drop_tap_schedule(
    vec_keys: &[String],
    vectors: &HashMap<String, Vec<(i32, i32)>>,
    index_spec: &str,
    total_qty_per_vec: u32,
) -> Vec<PlannedDropTap> {
    let max_len = vec_keys
        .iter()
        .filter_map(|k| vectors.get(k).map(|v| v.len()))
        .max()
        .unwrap_or(0);
    let indices = parse_indices(index_spec, max_len);
    if indices.is_empty() {
        return Vec::new();
    }
    let qty_plan = split_qty_across_indices(total_qty_per_vec, indices.len());
    let mut out = Vec::new();

    for (i_pos, &pt_idx) in indices.iter().enumerate() {
        let is_last_index = i_pos + 1 == indices.len();
        let qty_at_idx = qty_plan[i_pos];
        if qty_at_idx == 0 {
            continue;
        }
        let mut last_idx_in_round: Option<usize> = None;
        for vkey in vec_keys {
            let Some(pts) = vectors.get(vkey) else {
                continue;
            };
            let Some(&(px, py)) = pts.get(pt_idx) else {
                continue;
            };
            for _ in 0..qty_at_idx {
                out.push(PlannedDropTap {
                    pt_idx,
                    vkey: vkey.clone(),
                    x: px,
                    y: py,
                    change_after: false,
                });
                last_idx_in_round = Some(out.len() - 1);
            }
        }
        if !is_last_index {
            if let Some(pos) = last_idx_in_round {
                out[pos].change_after = true;
            }
        }
    }
    out
}

struct CsvDroppedHero {
    name: String,
    tap_x: i32,
    tap_y: i32,
    dropped_at: Instant,
    activated: bool,
}

async fn activate_due_csv_heroes(
    bot: &Bot,
    dropped_heroes: &mut [CsvDroppedHero],
    phase: &str,
) {
    for hero in dropped_heroes {
        if hero.activated {
            continue;
        }
        let delay = Duration::from_secs(
            bot.config
                .attack
                .hero_delays
                .delay_for(&hero.name, bot.config.attack.hero_ability_delay_secs),
        );
        if hero.dropped_at.elapsed() >= delay {
            tracing::info!(
                "CSV {}: aktivasi ability Hero {} ({}s sejak turun)",
                phase,
                hero.name,
                hero.dropped_at.elapsed().as_secs()
            );
            let _ = bot.emulator.tap(hero.tap_x, hero.tap_y).await;
            hero.activated = true;
        }
    }
}

/// Sleep until `Instant::now() + total_ms` (accurate even with screen capture overhead),
/// activating due hero abilities and checking every ~1s for early battle end.
/// Returns `Ok(true)` if the battle has already ended.
async fn sleep_csv_checking_end(
    bot: &mut Bot,
    total_ms: u64,
    label: &str,
    dropped_heroes: &mut [CsvDroppedHero],
) -> Result<bool> {
    if total_ms == 0 {
        return Ok(false);
    }
    let deadline = Instant::now() + Duration::from_millis(total_ms);
    let analyzer = ColorAnalyzer::new();
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        let chunk = rem.min(Duration::from_millis(1000));
        sleep_control(chunk).await?;
        check_control().await?;
        activate_due_csv_heroes(bot, dropped_heroes, label).await;

        if total_ms > 1000
            && deadline.saturating_duration_since(Instant::now()) >= Duration::from_millis(400)
        {
            if let Ok(img) =
                capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await
            {
                let step = detect_screen_in_context(
                    &analyzer,
                    &img,
                    &bot.screen_cfg,
                    ScreenContext::Attack,
                );
                if matches!(step, ScreenStep::ReturnHome | ScreenStep::ReturnHomeLose) {
                    tracing::info!(
                        "CSV {}: battle ended early ({:?}) with {}ms remaining",
                        label,
                        step,
                        deadline.saturating_duration_since(Instant::now()).as_millis()
                    );
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn push_hero_once(dropped_heroes: &mut Vec<CsvDroppedHero>, slot: &AttackSlot) {
    if slot.kind == UnitKind::Hero
        && !dropped_heroes.iter().any(|h| h.name == slot.name)
    {
        dropped_heroes.push(CsvDroppedHero {
            name: slot.name.clone(),
            tap_x: slot.tap_x,
            tap_y: slot.tap_y,
            dropped_at: Instant::now(),
            activated: false,
        });
    }
}

/// Execute a `DROP` schedule draining across all matching slots (e.g. own + CC `LightningSpell`).
async fn execute_drop_multi_slot(
    bot: &mut Bot,
    cmd: &DropCommand,
    vec_keys: &[String],
    vectors: &HashMap<String, Vec<(i32, i32)>>,
    bar: &mut AttackBar,
    fixed_slot_pos: Option<usize>,
    total_qty: u32,
    last_selected_slot: &mut Option<usize>,
    dropped_heroes: &mut Vec<CsvDroppedHero>,
) -> Result<(u32, bool)> {
    let schedule = build_drop_tap_schedule(vec_keys, vectors, &cmd.index, total_qty);
    if schedule.is_empty() {
        tracing::debug!(
            "CSV DROP line {}: skip_reason=no_valid_taps vector='{}' index='{}' qty={}",
            cmd.line_no,
            cmd.vector,
            cmd.index,
            total_qty
        );
        return Ok((0, false));
    }

    let mut active_pos = match fixed_slot_pos {
        Some(p) if bar.slots.get(p).map_or(false, |s| s.amount > 0) => p,
        _ => match find_slot_pos(bar, &cmd.troop_name) {
            Some(p) => p,
            None => {
                tracing::debug!(
                    "CSV DROP line {}: skip_reason=troop_unavailable '{}'",
                    cmd.line_no,
                    cmd.troop_name
                );
                return Ok((0, false));
            }
        },
    };

    let mut deployed = 0u32;
    let mut slot_switches = 0u32;
    let mut exhausted = false;
    let mut primary_name = bar.slots[active_pos].name.clone();

    for tap in &schedule {
        if bar.slots[active_pos].amount == 0 {
            if fixed_slot_pos.is_some() {
                exhausted = true;
                break;
            }
            let Some(next_pos) = find_slot_pos(bar, &cmd.troop_name) else {
                exhausted = true;
                break;
            };
            tracing::info!(
                "CSV DROP line {}: slot_switch {}[{}] empty -> {}[{}] (x{})",
                cmd.line_no,
                bar.slots[active_pos].name,
                bar.slots[active_pos].slot_index,
                bar.slots[next_pos].name,
                bar.slots[next_pos].slot_index,
                bar.slots[next_pos].amount
            );
            active_pos = next_pos;
            slot_switches += 1;
            primary_name = bar.slots[active_pos].name.clone();
        }

        let slot_idx = bar.slots[active_pos].slot_index;
        let tap_x = bar.slots[active_pos].tap_x;
        let tap_y = bar.slots[active_pos].tap_y;
        if *last_selected_slot != Some(slot_idx) {
            check_control().await?;
            bot.emulator.tap(tap_x, tap_y).await?;
            *last_selected_slot = Some(slot_idx);
            let select_ms = parse_delay_ms(&cmd.delay_change).max(50);
            sleep_control(Duration::from_millis(select_ms)).await?;
        }

        check_control().await?;
        bot.emulator.tap(tap.x, tap.y).await?;
        bar.slots[active_pos].amount -= 1;
        deployed += 1;
        push_hero_once(dropped_heroes, &bar.slots[active_pos]);

        let drop_ms = parse_delay_ms(&cmd.delay_drop);
        if drop_ms > 0 {
            sleep_control(Duration::from_millis(drop_ms)).await?;
        }
        if tap.change_after {
            let change_ms = parse_delay_ms(&cmd.delay_change);
            if change_ms > 0 {
                sleep_control(Duration::from_millis(change_ms)).await?;
            }
        }
    }

    let sleep_after_ms = parse_delay_ms(&cmd.sleep_after);
    let ended = sleep_csv_checking_end(
        bot,
        sleep_after_ms,
        &format!("DROP#{}", cmd.line_no),
        dropped_heroes,
    )
    .await?;

    tracing::info!(
        "CSV DROP line {}: {} x{}/{} on vectors={:?} index='{}' switches={} exhausted={} (cur_slot_left={})",
        cmd.line_no,
        primary_name,
        deployed,
        schedule.len(),
        vec_keys,
        cmd.index,
        slot_switches,
        exhausted,
        bar.slots[active_pos].amount
    );
    Ok((deployed, ended))
}

async fn execute_drop(
    bot: &mut Bot,
    cmd: &DropCommand,
    vectors: &HashMap<String, Vec<(i32, i32)>>,
    bar: &mut AttackBar,
    last_selected_slot: &mut Option<usize>,
    dropped_heroes: &mut Vec<CsvDroppedHero>,
) -> Result<(u32, bool)> {
    let vec_keys = parse_vector_keys(&cmd.vector);
    if vec_keys.is_empty() {
        tracing::warn!(
            "CSV DROP line {}: skip_reason=empty_vector '{}'",
            cmd.line_no,
            cmd.vector
        );
        return Ok((0, false));
    }

    if !vec_keys.iter().any(|k| vectors.contains_key(k)) {
        tracing::debug!(
            "CSV DROP line {}: skip_reason=all_vectors_missing {:?} troop='{}'",
            cmd.line_no,
            vec_keys,
            cmd.troop_name
        );
        return Ok((0, false));
    }

    if cmd.troop_name.eq_ignore_ascii_case("REMAIN") {
        let mut total_deployed = 0u32;
        for pos in 0..bar.slots.len() {
            if bar.slots[pos].kind != UnitKind::Troop || bar.slots[pos].amount == 0 {
                continue;
            }
            let avail = bar.slots[pos].amount.max(1);
            let (dep, ended) = execute_drop_multi_slot(
                bot,
                cmd,
                &vec_keys,
                vectors,
                bar,
                Some(pos),
                avail,
                last_selected_slot,
                dropped_heroes,
            )
            .await?;
            total_deployed += dep;
            if ended {
                return Ok((total_deployed, true));
            }
        }
        return Ok((total_deployed, false));
    }

    let total_qty = parse_qty(&cmd.qty_spec);
    execute_drop_multi_slot(
        bot,
        cmd,
        &vec_keys,
        vectors,
        bar,
        None,
        total_qty,
        last_selected_slot,
        dropped_heroes,
    )
    .await
}

/// Execute a parsed CSV attack script (`MAKE`, `DROP`, `WAIT`, `RECALC`) then monitor battle until ReturnHome.
pub async fn run_csv_attack(
    bot: &mut Bot,
    csv: &AttackCsv,
    bar: &mut AttackBar,
    target_loot: &LootInfo,
) -> Result<AttackSummary> {
    let started = Instant::now();
    let img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let vs = get_village_size_with_scope(&img, ScanScope::AllSceneries);
    let diamond = vs.diamond.unwrap_or((99, 903, 59, 672));
    let main_side = resolve_main_side(&csv.side.forced_side);

    tracing::info!(
        "CSV Attack: scenery={} diamond={:?} forced='{}' main_side={} steps={} ignored_legacy={} warnings={}",
        vs.scenery,
        diamond,
        csv.side.forced_side,
        main_side.as_str(),
        csv.steps.len(),
        csv.ignored_legacy_lines,
        csv.parse_warnings.len()
    );

    let mut vectors: HashMap<String, Vec<(i32, i32)>> = HashMap::new();
    let mut last_selected_slot: Option<usize> = None;
    let mut dropped_heroes: Vec<CsvDroppedHero> = Vec::new();
    let mut units_deployed = 0u32;

    for step in &csv.steps {
        check_control().await?;
        match step {
            CsvStep::Make(cmd) => {
                match build_make_vector(
                    cmd,
                    diamond,
                    main_side,
                    None,
                    CSV_DEPLOY_BOUNDS,
                    true,
                ) {
                    Ok((slice8, pts)) => {
                        tracing::debug!(
                            "CSV MAKE line {} '{}': side={} -> {} pts={} add_tiles={} versus={} first={:?} last={:?}",
                            cmd.line_no,
                            cmd.vector,
                            cmd.side,
                            slice8.as_str(),
                            pts.len(),
                            cmd.add_tiles,
                            cmd.versus,
                            pts.first(),
                            pts.last()
                        );
                        vectors.insert(cmd.vector.clone(), pts);
                    }
                    Err(reason) => {
                        tracing::debug!(
                            "CSV MAKE line {} '{}': skip_reason={}",
                            cmd.line_no,
                            cmd.vector,
                            reason
                        );
                    }
                }
            }
            CsvStep::Drop(cmd) => {
                let (dep, ended) = execute_drop(
                    bot,
                    cmd,
                    &vectors,
                    bar,
                    &mut last_selected_slot,
                    &mut dropped_heroes,
                )
                .await?;
                units_deployed += dep;
                if ended {
                    break;
                }
            }
            CsvStep::Wait(cmd) => {
                let wait_ms = parse_delay_ms(&cmd.ms_spec);
                if wait_ms > 0 {
                    tracing::info!(
                        "CSV WAIT line {}: {}ms (spec='{}', break_cond={:?})",
                        cmd.line_no,
                        wait_ms,
                        cmd.ms_spec,
                        cmd.break_cond
                    );
                    if sleep_csv_checking_end(
                        bot,
                        wait_ms,
                        &format!("WAIT#{}", cmd.line_no),
                        &mut dropped_heroes,
                    )
                    .await?
                    {
                        break;
                    }
                }
            }
            CsvStep::Recalc => {
                let fresh =
                    capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
                let save_debug = xbemod_common::save_debug_images(bot.config.advanced.debug_images);
                let new_bar = {
                    let ocr = bot.auto_upgrade_ocr.borrow();
                    crate::attack::bar::scan_attack_bar(
                        &fresh,
                        &ocr,
                        &bot.attack_roi,
                        &bot.attack_assets,
                        save_debug,
                    )
                };
                tracing::info!(
                    "CSV RECALC: rescanned AttackBar slots={} total_remaining={}",
                    new_bar.slots.len(),
                    new_bar.total_remaining()
                );
                *bar = new_bar;
                last_selected_slot = None;
            }
        }
        activate_due_csv_heroes(bot, &mut dropped_heroes, "CSV step").await;
    }

    let remaining_hero_taps: Vec<(String, i32, i32)> = dropped_heroes
        .into_iter()
        .filter(|h| !h.activated)
        .map(|h| (h.name, h.tap_x, h.tap_y))
        .collect();
    let outcome =
        monitor_battle_until_end(bot, bar, target_loot, &remaining_hero_taps, started).await?;

    Ok(AttackSummary {
        searches: 0,
        target_loot: *target_loot,
        remaining_loot: outcome.remaining_loot,
        return_home_gain: outcome.gain_loot,
        bonus_loot: outcome.bonus_loot,
        units_deployed,
        duration_secs: started.elapsed().as_secs(),
        stars: outcome.stars,
        destruction_pct: outcome.destruction_pct,
        won: outcome.won,
        end_reason: outcome.end_reason,
        strategy: "CSV".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attack_csv::parse_attack_csv_str;

    #[test]
    fn resolve_main_side_supports_top_rand() {
        assert_eq!(
            resolve_main_side_deterministic("TOP-RAND", false, 0),
            Side4::TopLeft
        );
        assert_eq!(
            resolve_main_side_deterministic("TOP-RAND", true, 0),
            Side4::TopRight
        );
        assert_eq!(
            resolve_main_side_deterministic("BOTTOM-RIGHT", false, 0),
            Side4::BottomRight
        );
    }

    #[test]
    fn slice8_matches_autoit_top_left_table() {
        assert_eq!(
            resolve_csv_slice8(Side4::TopLeft, "FRONT-LEFT"),
            Some(Slice8::TopLeftUp)
        );
        assert_eq!(
            resolve_csv_slice8(Side4::TopLeft, "FRONT-RIGHT"),
            Some(Slice8::TopLeftDown)
        );
        assert_eq!(
            resolve_csv_slice8(Side4::TopLeft, "LEFT-FRONT"),
            Some(Slice8::TopRightUp)
        );
        assert_eq!(
            resolve_csv_slice8(Side4::TopLeft, "RIGHT-FRONT"),
            Some(Slice8::BottomLeftUp)
        );
        assert_eq!(
            resolve_csv_slice8(Side4::TopLeft, "BACK-LEFT"),
            Some(Slice8::BottomRightUp)
        );
        assert_eq!(
            resolve_csv_slice8(Side4::TopLeft, "BACK-RIGHT"),
            Some(Slice8::BottomRightDown)
        );
    }

    #[test]
    fn negative_add_tiles_moves_inward_toward_center() {
        let diamond = (99, 903, 59, 672);
        let bounds = (18, 1062, 58, 588);
        let cx = (diamond.0 + diamond.1) as f32 * 0.5;
        let cy = (diamond.2 + diamond.3) as f32 * 0.5;
        let dist_center = |p: (i32, i32)| ((p.0 as f32 - cx).powi(2) + (p.1 as f32 - cy).powi(2)).sqrt();

        let mk = |tiles: i32| MakeCommand {
            line_no: 1,
            vector: "O".to_string(),
            side: "FRONT-LEFT".to_string(),
            drop_points: 5,
            add_tiles: tiles,
            versus: "INT-EXT".to_string(),
            random_x: 0,
            random_y: 0,
            target_building: None,
        };

        let (_, on_edge) = build_make_vector(&mk(0), diamond, Side4::TopLeft, None, CSV_DEPLOY_BOUNDS, false).unwrap();
        let (_, outward) = build_make_vector(&mk(2), diamond, Side4::TopLeft, None, CSV_DEPLOY_BOUNDS, false).unwrap();
        let (_, inward) = build_make_vector(&mk(-12), diamond, Side4::TopLeft, None, CSV_DEPLOY_BOUNDS, false).unwrap();

        assert!(dist_center(outward[0]) > dist_center(on_edge[0]));
        assert!(dist_center(inward[0]) < dist_center(on_edge[0]));
        for pt in inward.iter().chain(outward.iter()) {
            assert!(pt.1 <= bounds.3);
            assert!(pt.1 >= bounds.2);
        }
    }

    #[test]
    fn parse_indices_and_split_qty() {
        assert_eq!(parse_indices("1-3", 5), vec![0, 1, 2]);
        assert_eq!(parse_indices("2,4", 5), vec![1, 3]);
        assert_eq!(parse_indices("0", 3), vec![0, 1, 2]);
        assert_eq!(split_qty_across_indices(8, 4), vec![2, 2, 2, 2]);
        assert_eq!(split_qty_across_indices(10, 4), vec![3, 3, 2, 2]);
    }

    #[test]
    fn parse_vector_keys_supports_ranges_and_lists() {
        assert_eq!(parse_vector_keys("M-N"), vec!["M", "N"]);
        assert_eq!(parse_vector_keys("A,C,E"), vec!["A", "C", "E"]);
        assert_eq!(parse_vector_keys("Q"), vec!["Q"]);
    }

    #[test]
    fn aliases_cover_common_csv_short_names() {
        assert_eq!(unit_aliases("SBarb"), &["SuperBarbarian"]);
        assert_eq!(unit_aliases("SkSpell"), &["SkeletonSpell"]);
        assert_eq!(unit_aliases("ESpell"), &["EarthquakeSpell"]);
        assert_eq!(unit_aliases("StoneS"), &["StoneSlammer"]);
        assert_eq!(unit_aliases("BattleB"), &["BattleBlimp"]);
        assert_eq!(unit_aliases("FlameF"), &["FlameFlinger"]);
        assert_eq!(unit_aliases("Duke"), &["DragonDuke"]);
        assert_eq!(unit_aliases("MinionP"), &["MinionPrince"]);
    }

    #[test]
    fn dry_run_skips_building_targets_honestly() {
        let csv = parse_attack_csv_str(
            "SIDE|0|0|0|0|0|0|0|TOP-LEFT|\n\
             MAKE|Q|FRONT-LEFT|10|1|EXT-INT|0|0||\n\
             MAKE|B|RIGHT-FRONT|1|0|IGNORE|0|0|EAGLE|\n",
        )
        .unwrap();
        let plan = plan_csv_dry_run(&csv, (99, 903, 59, 672), Side4::TopLeft, None, CSV_DEPLOY_BOUNDS);
        assert_eq!(plan.ok_count, 1);
        assert_eq!(plan.skipped_count, 1);
        assert_eq!(
            plan.vectors[1].skip_reason.as_deref(),
            Some("building_target_unsupported:EAGLE")
        );
    }

    #[test]
    fn drop_schedule_is_symmetrical_per_index() {
        let mut vectors = HashMap::new();
        vectors.insert("M".to_string(), vec![(10, 10), (20, 20), (30, 30)]);
        vectors.insert("N".to_string(), vec![(110, 10), (120, 20), (130, 30)]);
        let sched = build_drop_tap_schedule(&["M".to_string(), "N".to_string()], &vectors, "1-2", 4);
        assert_eq!(sched.len(), 8);
        let order: Vec<(&str, usize, bool)> = sched
            .iter()
            .map(|t| (t.vkey.as_str(), t.pt_idx, t.change_after))
            .collect();
        assert_eq!(
            order,
            vec![
                ("M", 0, false),
                ("M", 0, false),
                ("N", 0, false),
                ("N", 0, true),
                ("M", 1, false),
                ("M", 1, false),
                ("N", 1, false),
                ("N", 1, false),
            ]
        );
    }

    #[test]
    fn find_slot_pos_skips_empty_duplicate_slots() {
        let mk = |idx: usize, name: &str, kind: UnitKind, amt: u32| AttackSlot {
            slot_index: idx,
            name: name.to_string(),
            kind,
            amount: amt,
            tap_x: 0,
            tap_y: 0,
            ocr_x: 0,
            ocr_y: 0,
            header_pixel: None,
        };
        let bar = AttackBar {
            slots: vec![
                mk(2, "ClanCastle", UnitKind::ClanCastle, 0),
                mk(3, "ClanCastle", UnitKind::ClanCastle, 1),
                mk(8, "LightningSpell", UnitKind::Spell, 0),
                mk(11, "LightningSpell", UnitKind::Spell, 3),
            ],
        };
        assert_eq!(find_slot_pos(&bar, "Castle"), Some(1));
        assert_eq!(find_slot_pos(&bar, "LSpell"), Some(3));
    }
}