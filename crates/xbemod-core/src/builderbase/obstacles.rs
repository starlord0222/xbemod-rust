//! Builder Base obstacle scanner and remover (stage-aware `BL` / `BH`, shovel-safe).
//!
//! Template layout under `assets/templates/builderbase/obstacles/`:
//! - `BL/*.png` (stage 1 normal obstacles: trees, grove, trunk, stump)
//! - `BL/stone/*.png` (stage 1 stones, optional)
//! - `BH/*.png` (stage 2 normal obstacles: roots, smallroots)
//! - `BH/stone/*.png` (stage 2 stones, optional)
//! - `remove_button/{elix_remove_obstacles,gold_remove_obstacles,stash_button}.png`

use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::pixels::{draw_line, draw_rect};
use crate::screen::{capture_screen, check_main_screen, wait_main_screen_kind, MainKind};
use crate::village::gembox::{
    expand_diamond_xy, gembox_scan_roi, DEFAULT_GEMBOX_MARGIN_X, SAFE_X_MAX, SAFE_X_MIN,
};
use crate::village::obstacles::{
    dedupe_obstacle_hits, obstacle_resource_guard, ObstacleCategory, ObstacleHit,
    DEDUP_RADIUS_PX, ELIX_REMOVE_FILE, GOLD_REMOVE_FILE, MAX_OBSTACLES_PER_RUN,
    MIN_OBSTACLE_REMOVE_RESOURCE, OBSTACLE_DIAG_CONF, REMOVE_BTN_DIAG_CONF, REMOVE_BTN_MIN_CONF,
    REMOVE_BTN_ROI_XYWH, STASH_BTN_MIN_CONF, STASH_BUTTON_FILE,
};
use crate::village::scenery::is_inside_diamond;
use crate::village::size::get_village_size;
use crate::village::view::converge_view_keep_stage;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;
use xbemod_vision::{ColorAnalyzer, Image, Template, TemplateMatcher};

pub const BB_OBSTACLES_DIR: &str = "assets/templates/builderbase/obstacles";
pub const BB_OBSTACLES_BL_DIR: &str = "assets/templates/builderbase/obstacles/BL";
pub const BB_OBSTACLES_BL_STONE_DIR: &str = "assets/templates/builderbase/obstacles/BL/stone";
pub const BB_OBSTACLES_BH_DIR: &str = "assets/templates/builderbase/obstacles/BH";
pub const BB_OBSTACLES_BH_STONE_DIR: &str = "assets/templates/builderbase/obstacles/BH/stone";
pub const BB_REMOVE_BTN_DIR: &str = "assets/templates/builderbase/obstacles/remove_button";
pub const DEFAULT_BB_OBSTACLE_MARGIN_X: i32 = DEFAULT_GEMBOX_MARGIN_X;
pub const DEFAULT_BB_OBSTACLE_MARGIN_Y: i32 = 50;
pub const BB_OBSTACLE_MIN_CONF: f32 = 0.86;

const TAP_OBSTACLE_DELAY: Duration = Duration::from_millis(1000);
const TAP_REMOVE_DELAY: Duration = Duration::from_millis(500);
const CLICK_AWAY_DELAY: Duration = Duration::from_millis(350);

/// Dismiss selection using the top vertex of `outer_diamond` (`((l + r) / 2, t)`),
/// keeping taps centered near the top edge and away from the BB boat (`x >= 700`).
#[inline]
fn outer_diamond_top(outer_diamond: (i32, i32, i32, i32)) -> (i32, i32) {
    let mx = (outer_diamond.0 + outer_diamond.1) / 2;
    let top_y = outer_diamond.2.clamp(10, 120);
    (mx, top_y)
}

/// Resolve Builder Base stage template directory (`"BL"` or `"BH"`).
pub fn resolve_stage_dirs(stage: &str) -> Option<(&'static str, &'static str)> {
    match stage {
        "BL" => Some((BB_OBSTACLES_BL_DIR, BB_OBSTACLES_BL_STONE_DIR)),
        "BH" => Some((BB_OBSTACLES_BH_DIR, BB_OBSTACLES_BH_STONE_DIR)),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct BbObstacleClearOptions {
    pub clear_normal: bool,
    pub clear_stone: bool,
    pub dry_run: bool,
    pub min_conf: f32,
    pub margin_x: i32,
    pub margin_y: i32,
    pub max_per_run: usize,
    pub save_overlay: bool,
}

impl Default for BbObstacleClearOptions {
    fn default() -> Self {
        Self {
            clear_normal: true,
            clear_stone: false,
            dry_run: true,
            min_conf: BB_OBSTACLE_MIN_CONF,
            margin_x: DEFAULT_BB_OBSTACLE_MARGIN_X,
            margin_y: DEFAULT_BB_OBSTACLE_MARGIN_Y,
            max_per_run: MAX_OBSTACLES_PER_RUN,
            save_overlay: true,
        }
    }
}

struct LoadedBbTemplate {
    category: ObstacleCategory,
    name: String,
    template: Template,
}

#[derive(Debug, Clone)]
struct BbRemoveBtnHit {
    label: &'static str,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    cx: i32,
    cy: i32,
    conf: f32,
}

struct BbRemoveButtonSet {
    elix: Option<Template>,
    gold: Option<Template>,
    stash: Option<Template>,
}

impl BbRemoveButtonSet {
    fn load() -> Self {
        let dir = Path::new(BB_REMOVE_BTN_DIR);
        let load_one = |file: &str| -> Option<Template> {
            let p = dir.join(file);
            if !xbemod_vision::assets::exists(&p) {
                tracing::warn!("bb_obstacles: missing remove button template {}", p.display());
                return None;
            }
            match Template::load(&p) {
                Ok(t) => Some(t),
                Err(e) => {
                    tracing::warn!("bb_obstacles: failed loading {}: {}", p.display(), e);
                    None
                }
            }
        };
        Self {
            elix: load_one(ELIX_REMOVE_FILE),
            gold: load_one(GOLD_REMOVE_FILE),
            stash: load_one(STASH_BUTTON_FILE),
        }
    }
}

fn load_dir_templates(dir_str: &str, category: ObstacleCategory) -> Vec<LoadedBbTemplate> {
    let dir = Path::new(dir_str);
    let Ok(entries) = std::fs::read_dir(dir) else {
        tracing::warn!("bb_obstacles: template dir unreadable: {}", dir.display());
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
        })
        .collect();
    paths.sort();

    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        match Template::load(&p) {
            Ok(template) => out.push(LoadedBbTemplate {
                category,
                name,
                template,
            }),
            Err(e) => tracing::warn!("bb_obstacles: failed loading {}: {}", p.display(), e),
        }
    }
    out
}

fn load_bb_obstacle_templates(
    stage: &str,
    clear_normal: bool,
    clear_stone: bool,
) -> Option<(Vec<LoadedBbTemplate>, usize, usize)> {
    let (normal_dir, stone_dir) = resolve_stage_dirs(stage)?;
    let mut list = Vec::new();
    let mut normal_cnt = 0usize;
    let mut stone_cnt = 0usize;
    if clear_normal {
        let norm = load_dir_templates(normal_dir, ObstacleCategory::Normal);
        normal_cnt = norm.len();
        list.extend(norm);
    }
    if clear_stone {
        let st = load_dir_templates(stone_dir, ObstacleCategory::Stone);
        stone_cnt = st.len();
        list.extend(st);
    }
    Some((list, normal_cnt, stone_cnt))
}

/// Partition deduplicated obstacle hits into safe tappable hits (`SAFE_X_MIN..=SAFE_X_MAX`)
/// and HUD-edge skipped hits.
pub fn split_safe_and_edge_skips(hits: Vec<ObstacleHit>) -> (Vec<ObstacleHit>, Vec<ObstacleHit>) {
    let mut safe = Vec::new();
    let mut edge = Vec::new();
    for h in hits {
        if (SAFE_X_MIN..=SAFE_X_MAX).contains(&h.cx) {
            safe.push(h);
        } else {
            edge.push(h);
        }
    }
    (safe, edge)
}

#[derive(Debug, Clone)]
pub struct BbObstacleScanOutcome {
    pub stage: String,
    pub diamond: (i32, i32, i32, i32),
    pub outer_diamond: (i32, i32, i32, i32),
    pub roi: (i32, i32, i32, i32),
    pub normal_templates: usize,
    pub stone_templates: usize,
    pub safe_hits: Vec<ObstacleHit>,
    pub edge_skipped: Vec<ObstacleHit>,
    pub near_misses: Vec<ObstacleHit>,
}

fn draw_diamond(img: &mut Image, diamond: (i32, i32, i32, i32), color: (u8, u8, u8, u8)) {
    let (l, r, t, b) = diamond;
    let mx = (l + r) / 2;
    let my = (t + b) / 2;
    let pts = [(mx, t), (r, my), (mx, b), (l, my)];
    for i in 0..4 {
        draw_line(img, pts[i], pts[(i + 1) % 4], color, 2);
    }
}

fn save_bb_obstacles_overlay(screen: &Image, scan: &BbObstacleScanOutcome) -> bool {
    let mut ov = screen.clone();
    let (rx0, ry0, rx1, ry1) = scan.roi;
    if rx1 > rx0 && ry1 > ry0 {
        draw_rect(&mut ov, rx0, ry0, (rx1 - rx0) as u32, (ry1 - ry0) as u32, (255, 220, 40, 255), 1);
    }
    draw_diamond(&mut ov, scan.outer_diamond, (0, 220, 255, 255));
    draw_diamond(&mut ov, scan.diamond, (0, 255, 0, 255));

    for nm in &scan.near_misses {
        draw_rect(&mut ov, nm.x, nm.y, nm.w, nm.h, (255, 200, 0, 255), 1);
    }
    for sk in &scan.edge_skipped {
        draw_rect(&mut ov, sk.x, sk.y, sk.w, sk.h, (255, 80, 220, 255), 2);
    }
    for h in &scan.safe_hits {
        let col = match h.category {
            ObstacleCategory::Stone => (255, 140, 40, 255),
            ObstacleCategory::Normal | ObstacleCategory::Event => (46, 204, 113, 255),
        };
        draw_rect(&mut ov, h.x, h.y, h.w, h.h, col, 2);
    }

    let dir = xbemod_common::logs_path("builderbase_crops");
    let _ = std::fs::create_dir_all(&dir);
    ov.save(dir.join("bb_obstacles_overlay.png")).is_ok()
}

fn save_bb_remove_overlay(
    screen: &Image,
    roi_xywh: (i32, i32, u32, u32),
    stash_hit: Option<&BbRemoveBtnHit>,
    remove_hit: Option<&BbRemoveBtnHit>,
    near_miss: Option<&BbRemoveBtnHit>,
) -> bool {
    let mut ov = screen.clone();
    draw_rect(&mut ov, roi_xywh.0, roi_xywh.1, roi_xywh.2, roi_xywh.3, (255, 220, 40, 255), 1);
    if let Some(sh) = stash_hit {
        draw_rect(&mut ov, sh.x, sh.y, sh.w, sh.h, (255, 80, 220, 255), 2);
    }
    if let Some(rh) = remove_hit {
        draw_rect(&mut ov, rh.x, rh.y, rh.w, rh.h, (0, 255, 0, 255), 2);
    }
    if let Some(nm) = near_miss {
        draw_rect(&mut ov, nm.x, nm.y, nm.w, nm.h, (255, 140, 40, 255), 2);
    }
    let dir = xbemod_common::logs_path("builderbase_crops");
    let _ = std::fs::create_dir_all(&dir);
    ov.save(dir.join("bb_obstacles_remove_overlay.png")).is_ok()
}

fn match_remove_btn(
    cache: &xbemod_vision::template::RegionCache,
    tmpl: &Template,
    label: &'static str,
    min_conf: f32,
) -> Option<BbRemoveBtnHit> {
    let m = TemplateMatcher {
        min_confidence: min_conf,
        ..Default::default()
    }
    .find_best_cached(cache, tmpl)?;
    let (cx, cy) = m.center();
    Some(BbRemoveBtnHit {
        label,
        x: m.x,
        y: m.y,
        w: m.w,
        h: m.h,
        cx,
        cy,
        conf: m.confidence,
    })
}

/// Scan current Builder Base frame for obstacles matching `stage` (`"BL"` / `"BH"`).
pub fn scan_bb_obstacles(
    screen: &Image,
    stage: &str,
    diamond: (i32, i32, i32, i32),
    opts: &BbObstacleClearOptions,
) -> Option<BbObstacleScanOutcome> {
    let (templates, normal_templates, stone_templates) =
        load_bb_obstacle_templates(stage, opts.clear_normal, opts.clear_stone)?;
    let outer_diamond = expand_diamond_xy(diamond, opts.margin_x, opts.margin_y);
    let roi = gembox_scan_roi(
        diamond,
        opts.margin_x,
        opts.margin_y,
        screen.width(),
        screen.height(),
    );
    if roi.2 <= roi.0 || roi.3 <= roi.1 {
        return None;
    }
    let cache = TemplateMatcher::prepare_region_cache(screen, roi)?;
    let min_conf = opts.min_conf.clamp(0.50, 0.99);
    let hit_matcher = TemplateMatcher {
        min_confidence: min_conf,
        ..Default::default()
    };
    let diag_matcher = TemplateMatcher {
        min_confidence: OBSTACLE_DIAG_CONF,
        ..Default::default()
    };

    let mut raw_hits = Vec::new();
    let mut raw_near = Vec::new();
    for entry in &templates {
        let matches = hit_matcher.find_all_cached(&cache, &entry.template);
        let mut kept_any = false;
        for m in matches {
            let (cx, cy) = m.center();
            if !is_inside_diamond(cx, cy, outer_diamond) {
                continue;
            }
            kept_any = true;
            raw_hits.push(ObstacleHit {
                category: entry.category,
                template: entry.name.clone(),
                x: m.x,
                y: m.y,
                w: m.w,
                h: m.h,
                cx,
                cy,
                conf: m.confidence,
            });
        }
        if !kept_any {
            if let Some(m) = diag_matcher.find_best_cached(&cache, &entry.template) {
                let (cx, cy) = m.center();
                if is_inside_diamond(cx, cy, outer_diamond) {
                    raw_near.push(ObstacleHit {
                        category: entry.category,
                        template: entry.name.clone(),
                        x: m.x,
                        y: m.y,
                        w: m.w,
                        h: m.h,
                        cx,
                        cy,
                        conf: m.confidence,
                    });
                }
            }
        }
    }

    let deduped = dedupe_obstacle_hits(raw_hits, DEDUP_RADIUS_PX);
    let (safe_hits, edge_skipped) = split_safe_and_edge_skips(deduped);
    let near_misses = dedupe_obstacle_hits(raw_near, DEDUP_RADIUS_PX);

    Some(BbObstacleScanOutcome {
        stage: stage.to_string(),
        diamond,
        outer_diamond,
        roi,
        normal_templates,
        stone_templates,
        safe_hits,
        edge_skipped,
        near_misses,
    })
}

/// Production entrypoint: clear Builder Base obstacles based on profile config
/// (`bb_clear_obstacles` / `bb_clear_obstacles_stone`), with Shovel & 500k resource guards.
pub async fn clear_bb_obstacles(bot: &mut Bot) -> Result<u32> {
    let opts = BbObstacleClearOptions {
        clear_normal: bot.config.village.bb_clear_obstacles,
        clear_stone: bot.config.village.bb_clear_obstacles_stone,
        dry_run: false,
        ..Default::default()
    };
    let (removed, _msg) = clear_bb_obstacles_with_options(bot, opts).await?;
    Ok(removed)
}

/// Scan (and optionally remove) Builder Base obstacles across BOTH stages (`BL` <-> `BH`)
/// when live, with Shovel (`stash_button`) & OCR name guards. Dry-run scans current stage only.
pub async fn clear_bb_obstacles_with_options(
    bot: &mut Bot,
    opts: BbObstacleClearOptions,
) -> Result<(u32, String)> {
    if !opts.clear_normal && !opts.clear_stone {
        return Ok((0, "bb_obstacles: both normal and stone disabled".to_string()));
    }

    if opts.dry_run {
        let (removed, _stage, msg) = clear_bb_obstacles_single_stage(bot, &opts, opts.max_per_run).await?;
        return Ok((removed, msg));
    }

    let (r1, stage1, msg1) = clear_bb_obstacles_single_stage(bot, &opts, opts.max_per_run).await?;
    let Some(s1) = stage1 else {
        return Ok((r1, msg1));
    };

    let mut total_removed = r1;
    let mut parts = vec![msg1];
    let rem_budget = opts.max_per_run.saturating_sub(r1 as usize);
    let other_stage = if s1 == "BL" { "BH" } else { "BL" };

    if rem_budget > 0 {
        tracing::info!(
            "bb_obstacles: finished stage {} (removed={}, rem_budget={}) -> switching to {}",
            s1, r1, rem_budget, other_stage
        );
        if crate::builderbase::switch_bb_stage(bot, other_stage, Duration::from_secs(12)).await? {
            let (r2, _stage2, msg2) = clear_bb_obstacles_single_stage(bot, &opts, rem_budget).await?;
            total_removed += r2;
            parts.push(msg2);
            if other_stage == "BH" {
                let _ = crate::builderbase::switch_bb_stage(bot, "BL", Duration::from_secs(12)).await?;
            }
        } else {
            parts.push(format!("switch_to_{}=failed", other_stage));
        }
    }

    Ok((total_removed, parts.join(" | ")))
}

async fn clear_bb_obstacles_single_stage(
    bot: &mut Bot,
    opts: &BbObstacleClearOptions,
    max_per_run: usize,
) -> Result<(u32, Option<String>, String)> {

    let analyzer = ColorAnalyzer::new();
    let initial_screen = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let on_bb = check_main_screen(&analyzer, &initial_screen, &bot.screen_cfg) == Some(MainKind::Builder);
    if !on_bb {
        let kind = wait_main_screen_kind(
            &*bot.emulator,
            &mut *bot.capture,
            &bot.screenshot_path,
            &bot.screen_cfg,
            Duration::from_secs(5),
        )
        .await?;
        if kind != MainKind::Builder {
            let msg = format!("bb_obstacles: not on Builder Base MainScreen (got {:?})", kind);
            tracing::warn!("{}", msg);
            return Ok((0, None, msg));
        }
    }

    let screen = if !opts.dry_run {
        let conv = converge_view_keep_stage(bot, 6, 25, 0.9, 1.2, false).await?;
        if !conv.scenery.is_empty() {
            tracing::info!("bb_obstacles: converge_view scenery={}", conv.scenery);
        }
        capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?
    } else if on_bb {
        initial_screen
    } else {
        capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?
    };
    crate::village::obstacles::ensure_obstacle_ocr_fonts(bot);
    let (bb_gold, bb_elixir) = {
        let ocr = bot.auto_upgrade_ocr.borrow();
        let roi = crate::builderbase::roi::BuilderBaseRoiConfig::default();
        let rep = crate::builderbase::upgrade::read_bb_report_from_image(
            &screen,
            &ocr,
            &roi,
            &bot.screen_cfg,
        );
        (if rep.gold > 0 || rep.ok { Some(rep.gold) } else { None },
         if rep.elixir > 0 || rep.ok { Some(rep.elixir) } else { None })
    };
    let res_guard = obstacle_resource_guard(bb_gold, bb_elixir, MIN_OBSTACLE_REMOVE_RESOURCE);
    tracing::info!(
        "bb_obstacles: resource guard gold={:?} elixir={:?} min={} -> allow_gold={} allow_elixir={}",
        bb_gold,
        bb_elixir,
        MIN_OBSTACLE_REMOVE_RESOURCE,
        res_guard.allow_gold,
        res_guard.allow_elixir
    );
    if !opts.dry_run && !res_guard.allow_any() {
        let msg = format!(
            "bb_obstacles: skip (gold/elixir below min or unreadable) gold={:?} elixir={:?} min={}",
            bb_gold, bb_elixir, MIN_OBSTACLE_REMOVE_RESOURCE
        );
        tracing::info!("{}", msg);
        return Ok((0, None, msg));
    }

    let vs = get_village_size(&screen);
    let Some(diamond) = vs.diamond else {
        let msg = format!(
            "bb_obstacles: Builder Base diamond not detected (scenery={:?}) — zoom out or run converge first",
            vs.scenery
        );
        tracing::warn!("{}", msg);
        return Ok((0, None, msg));
    };
    if resolve_stage_dirs(&vs.scenery).is_none() {
        let msg = format!(
            "bb_obstacles: unsupported scenery {:?} (expected BL or BH)",
            vs.scenery
        );
        tracing::warn!("{}", msg);
        return Ok((0, None, msg));
    }

    let Some(scan) = scan_bb_obstacles(&screen, &vs.scenery, diamond, opts) else {
        let msg = format!(
            "bb_obstacles: invalid scan ROI (stage={} diamond={:?} margin={}x{})",
            vs.scenery, diamond, opts.margin_x, opts.margin_y
        );
        tracing::warn!("{}", msg);
        return Ok((0, None, msg));
    };

    let ov_saved = if opts.save_overlay {
        save_bb_obstacles_overlay(&screen, &scan)
    } else {
        false
    };

    let hit_summary: Vec<String> = scan
        .safe_hits
        .iter()
        .take(12)
        .map(|h| format!("[{}]{}@({},{},{:.3})", h.category.label(), h.template, h.cx, h.cy, h.conf))
        .collect();
    let near_summary: Vec<String> = scan
        .near_misses
        .iter()
        .take(8)
        .map(|h| format!("{}@({},{},{:.3})", h.template, h.cx, h.cy, h.conf))
        .collect();

    tracing::info!(
        "bb_obstacles scan: stage={} diamond={:?} outer={:?} roi={:?} tmpl=(normal={},stone={}) safe={} edge_skip={} near_miss={} hits={:?} near={:?}",
        scan.stage,
        scan.diamond,
        scan.outer_diamond,
        scan.roi,
        scan.normal_templates,
        scan.stone_templates,
        scan.safe_hits.len(),
        scan.edge_skipped.len(),
        scan.near_misses.len(),
        hit_summary,
        near_summary
    );

    if opts.dry_run {
        let ov_note = if ov_saved {
            " | saved Logs/builderbase_crops/bb_obstacles_overlay.png"
        } else {
            ""
        };
        let msg = format!(
            "bb_obstacles [DRY]: stage={} tmpl=({}/{}) safe={} edge_skip={} near_miss={} hits={:?} near={:?}{}",
            scan.stage,
            scan.normal_templates,
            scan.stone_templates,
            scan.safe_hits.len(),
            scan.edge_skipped.len(),
            scan.near_misses.len(),
            hit_summary,
            near_summary,
            ov_note
        );
        return Ok((0, Some(scan.stage.clone()), msg));
    }

    let remove_btns = BbRemoveButtonSet::load();
    let remove_roi_xyxy = (
        REMOVE_BTN_ROI_XYWH.0,
        REMOVE_BTN_ROI_XYWH.1,
        REMOVE_BTN_ROI_XYWH.0 + REMOVE_BTN_ROI_XYWH.2 as i32,
        REMOVE_BTN_ROI_XYWH.1 + REMOVE_BTN_ROI_XYWH.3 as i32,
    );

    let mut removed = 0u32;
    let mut stash_cancel = 0u32;
    let mut name_mismatch = 0u32;
    let mut low_res_skipped = 0u32;
    let mut missed_remove = 0u32;
    let mut saved_rem_ov = false;

    for (idx, hit) in scan.safe_hits.iter().take(max_per_run).enumerate() {
        check_control().await?;
        tracing::info!(
            "bb_obstacles: tap #{}/{} [{}]{} at ({},{}) conf={:.2}",
            idx + 1,
            scan.safe_hits.len().min(opts.max_per_run),
            hit.category.label(),
            hit.template,
            hit.cx,
            hit.cy,
            hit.conf
        );
        bot.emulator.tap(hit.cx, hit.cy).await?;
        sleep_control(TAP_OBSTACLE_DELAY).await?;

        let after = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        let Some(cache) = TemplateMatcher::prepare_region_cache(&after, remove_roi_xyxy) else {
            let (dx, dy) = outer_diamond_top(scan.outer_diamond); tracing::info!("bb_obstacles: dismiss at outer_diamond top ({},{})", dx, dy); bot.emulator.tap(dx, dy).await?;
            sleep_control(CLICK_AWAY_DELAY).await?;
            missed_remove += 1;
            continue;
        };

        // Always check stash_button.png FIRST so shoveled obstacles are never removed.
        let stash_hit = remove_btns
            .stash
            .as_ref()
            .and_then(|t| match_remove_btn(&cache, t, "stash_button", STASH_BTN_MIN_CONF));
        if let Some(ref sh) = stash_hit {
            tracing::info!(
                "bb_obstacles: STASH detected for {}@({},{}) conf={:.2} -> CANCEL remove!",
                hit.template, hit.cx, hit.cy, sh.conf
            );
            if opts.save_overlay {
                saved_rem_ov |=
                    save_bb_remove_overlay(&after, REMOVE_BTN_ROI_XYWH, Some(sh), None, None);
            }
            stash_cancel += 1;
            let (dx, dy) = outer_diamond_top(scan.outer_diamond); tracing::info!("bb_obstacles: dismiss at outer_diamond top ({},{})", dx, dy); bot.emulator.tap(dx, dy).await?;
            sleep_control(CLICK_AWAY_DELAY).await?;
            continue;
        }

        let (obj_name, obj_conf, obj_filtered) = {
            let mut ocr = bot.auto_upgrade_ocr.borrow_mut();
            crate::village::obstacles::read_selected_object_name(&after, &mut ocr)
        };
        if !crate::village::obstacles::is_valid_selected_obstacle_name(&obj_name) {
            tracing::warn!(
                "bb_obstacles: NAME_REJECTED for {} at ({},{}) | ocr={:?} (norm={}, conf={:.2}) -> CANCEL remove!",
                hit.template,
                hit.cx,
                hit.cy,
                obj_name,
                crate::village::obstacles::normalize_ocr_name(&obj_name),
                obj_conf
            );
            if opts.save_overlay {
                crate::village::obstacles::save_name_mismatch_debug(
                    "builderbase_crops",
                    "bb_obstacle_name_mismatch",
                    &after,
                    &obj_filtered,
                );
            }
            name_mismatch += 1;
            let (dx, dy) = outer_diamond_top(scan.outer_diamond);
            tracing::info!("bb_obstacles: dismiss at outer_diamond top ({},{})", dx, dy);
            bot.emulator.tap(dx, dy).await?;
            sleep_control(CLICK_AWAY_DELAY).await?;
            continue;
        }
        tracing::info!(
            "bb_obstacles: name verified {} -> {:?} (conf={:.2})",
            hit.template, obj_name, obj_conf
        );

        // BB obstacles can cost either Builder Elixir or Builder Gold depending on obstacle type.
        let remove_hit = match hit.category {
            ObstacleCategory::Stone => remove_btns
                .gold
                .as_ref()
                .and_then(|t| match_remove_btn(&cache, t, "gold_remove", REMOVE_BTN_MIN_CONF))
                .or_else(|| {
                    remove_btns
                        .elix
                        .as_ref()
                        .and_then(|t| match_remove_btn(&cache, t, "elix_remove", REMOVE_BTN_MIN_CONF))
                }),
            ObstacleCategory::Normal | ObstacleCategory::Event => remove_btns
                .elix
                .as_ref()
                .and_then(|t| match_remove_btn(&cache, t, "elix_remove", REMOVE_BTN_MIN_CONF))
                .or_else(|| {
                    remove_btns
                        .gold
                        .as_ref()
                        .and_then(|t| match_remove_btn(&cache, t, "gold_remove", REMOVE_BTN_MIN_CONF))
                }),
        };

        let diag_near = if remove_hit.is_none() {
            remove_btns
                .elix
                .as_ref()
                .and_then(|t| match_remove_btn(&cache, t, "elix_near", REMOVE_BTN_DIAG_CONF))
                .or_else(|| {
                    remove_btns
                        .gold
                        .as_ref()
                        .and_then(|t| match_remove_btn(&cache, t, "gold_near", REMOVE_BTN_DIAG_CONF))
                })
        } else {
            None
        };

        if opts.save_overlay {
            saved_rem_ov |= save_bb_remove_overlay(
                &after,
                REMOVE_BTN_ROI_XYWH,
                None,
                remove_hit.as_ref(),
                diag_near.as_ref(),
            );
        }

        if let Some(rh) = remove_hit {
            if res_guard.allow_button(rh.label) {
                tracing::info!(
                    "bb_obstacles: tap {} at ({},{}) conf={:.2}",
                    rh.label, rh.cx, rh.cy, rh.conf
                );
                bot.emulator.tap(rh.cx, rh.cy).await?;
                sleep_control(TAP_REMOVE_DELAY).await?;
                removed += 1;
            } else {
                tracing::info!(
                    "bb_obstacles: skip {} for {}@({},{}) (resource < {} or unreadable: gold={:?} elixir={:?})",
                    rh.label, hit.template, hit.cx, hit.cy, MIN_OBSTACLE_REMOVE_RESOURCE, bb_gold, bb_elixir
                );
                low_res_skipped += 1;
            }
        } else {
            let near_txt = match &diag_near {
                Some(d) => format!("{}@({},{})[{:.2}]", d.label, d.cx, d.cy, d.conf),
                None => "none".to_string(),
            };
            tracing::info!(
                "bb_obstacles: remove button not found in {:?} for {}@({},{}) (near_miss={})",
                REMOVE_BTN_ROI_XYWH, hit.template, hit.cx, hit.cy, near_txt
            );
            missed_remove += 1;
        }

        let (dx, dy) = outer_diamond_top(scan.outer_diamond); tracing::info!("bb_obstacles: dismiss at outer_diamond top ({},{})", dx, dy); bot.emulator.tap(dx, dy).await?;
        sleep_control(CLICK_AWAY_DELAY).await?;
    }

    let ov_note = if ov_saved {
        " | saved Logs/builderbase_crops/bb_obstacles_overlay.png"
    } else {
        ""
    };
    let rem_note = if saved_rem_ov {
        " | saved Logs/builderbase_crops/bb_obstacles_remove_overlay.png"
    } else {
        ""
    };
    let msg = format!(
        "bb_obstacles [LIVE]: stage={} removed={} stash_cancel={} name_skip={} res_skip={} no_btn={} edge_skip={} (safe={}){}{}",
        scan.stage,
        removed,
        stash_cancel,
        name_mismatch,
        low_res_skipped,
        missed_remove,
        scan.edge_skipped.len(),
        scan.safe_hits.len(),
        ov_note,
        rem_note
    );
    tracing::info!("{}", msg);
    Ok((removed, Some(scan.stage.clone()), msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bb_stage_dirs_resolve_bl_and_bh() {
        assert_eq!(
            resolve_stage_dirs("BL"),
            Some((BB_OBSTACLES_BL_DIR, BB_OBSTACLES_BL_STONE_DIR))
        );
        assert_eq!(
            resolve_stage_dirs("BH"),
            Some((BB_OBSTACLES_BH_DIR, BB_OBSTACLES_BH_STONE_DIR))
        );
        assert_eq!(resolve_stage_dirs("DS"), None);
        assert_eq!(resolve_stage_dirs(""), None);
    }

    #[test]
    fn bb_split_safe_and_edge_skips_respects_safe_x() {
        let mk = |cx: i32| ObstacleHit {
            category: ObstacleCategory::Normal,
            template: "tree_1".to_string(),
            x: cx - 9,
            y: 100,
            w: 18,
            h: 18,
            cx,
            cy: 109,
            conf: 0.96,
        };
        let (safe, edge) = split_safe_and_edge_skips(vec![mk(50), mk(540), mk(1010)]);
        assert_eq!(safe.len(), 1);
        assert_eq!(safe[0].cx, 540);
        assert_eq!(edge.len(), 2);
    }
}
