//! Main Village Siege Machine preference switching on the live `AttackBar`.
//!
//! Flow (runs once after initial `scan_attack_bar`, before deploying troops):
//! 1. If `preferred` is empty / `"Auto"` -> skip.
//! 2. If the active `UnitKind::Siege` slot already matches `preferred` -> skip.
//! 3. Locate `assets/templates/attack_bar/switch_siege.png` (`16x16`) in `(0, 695, 1080, 65)`.
//! 4. Tap `switch_siege`, wait 450ms, scan all 8 Siege templates inside `(100, 520, 880, 90)`.
//! 5. Save overlay `Logs/attack_crops/siege_picker_overlay.png` when debug images or `dry_run` is enabled.
//! 6. If `preferred` is found -> tap it (unless `dry_run`, which closes picker instead).
//!    If missing -> close picker (re-tap `switch_siege`) and continue with the default Siege.

use crate::attack::models::{AttackBar, AttackSlot, UnitKind};
use crate::bot::Bot;
use crate::control::sleep_control;
use crate::screen::capture_screen;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;
use xbemod_vision::{Image, Template, TemplateMatcher};

pub const SWITCH_SIEGE_TEMPLATE_PATH: &str = "assets/templates/attack_bar/switch_siege.png";
pub const SIEGE_TEMPLATES_DIR: &str = "assets/templates/attack_bar/normal/siege";

/// Bottom strip of `AttackBar` (`switch_siege.png` `16x16` probed `y=724`, `ncc=0.993..1.000`).
pub const SWITCH_SIEGE_ROI: (i32, i32, u32, u32) = (0, 695, 1080, 65);
pub const SWITCH_SIEGE_MIN_CONF: f32 = 0.85;

/// Horizontal Siege picker popup row above `AttackBar`.
pub const SIEGE_PICKER_ROI: (i32, i32, u32, u32) = (100, 520, 880, 90);
pub const SIEGE_PICKER_MIN_CONF: f32 = 0.85;
pub const SIEGE_PICKER_NEAR_FLOOR: f32 = 0.65;

pub const SIEGE_PICKER_OPEN_DELAY_MS: u64 = 450;
pub const SIEGE_AFTER_SELECT_DELAY_MS: u64 = 550;
pub const SIEGE_AFTER_CLOSE_DELAY_MS: u64 = 300;

/// Ordered catalog `(stem, display_label)` matching `assets/templates/attack_bar/normal/siege/*.png`.
pub const SIEGE_CATALOG: &[(&str, &str)] = &[
    ("BattleBlimp", "Battle Blimp"),
    ("BattleDrill", "Battle Drill"),
    ("FlameFlinger", "Flame Flinger"),
    ("LogLauncher", "Log Launcher"),
    ("SiegeBarracks", "Siege Barracks"),
    ("StoneSlammer", "Stone Slammer"),
    ("TroopLauncher", "Troop Launcher"),
    ("WallWrecker", "Wall Wrecker"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum SiegeSwitchOutcome {
    Disabled,
    AlreadyMatched(String),
    SwitchButtonNotFound,
    NotInPicker { preferred: String },
    Switched {
        from: Option<String>,
        to: String,
        conf: f32,
    },
    DryRunMatched { preferred: String, conf: f32 },
}

#[derive(Debug, Clone)]
struct PickerHit {
    stem: String,
    cx: i32,
    cy: i32,
    tw: u32,
    th: u32,
    conf: f32,
}

/// Normalize a template/slot name for comparison (lowercase, strips trailing `_2`, `_3` variant suffixes).
pub fn normalize_siege_stem(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    if let Some((base, suffix)) = lower.rsplit_once('_') {
        if !base.is_empty() && !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            return base.to_string();
        }
    }
    lower
}

/// Return true if a bar slot name matches the preferred Siege stem.
pub fn is_siege_match(slot_name: &str, preferred: &str) -> bool {
    let p = normalize_siege_stem(preferred);
    if p.is_empty() || p == "auto" {
        return false;
    }
    normalize_siege_stem(slot_name) == p
}

/// Return the active Siege Machine slot on `AttackBar`, if any.
pub fn current_siege_in_bar(bar: &AttackBar) -> Option<&AttackSlot> {
    bar.slots
        .iter()
        .find(|s| s.kind == UnitKind::Siege && s.amount > 0)
}

/// Patch only the Siege slot inside `bar` from a post-switch `fresh_bar` rescan,
/// preserving initial troop/spell OCR amounts (e.g. `ElectroDragon x9`) intact.
pub fn apply_switched_siege_to_bar(bar: &mut AttackBar, fresh_bar: &AttackBar, switched_to: &str) {
    let fresh_siege = fresh_bar
        .slots
        .iter()
        .find(|s| s.kind == UnitKind::Siege && is_siege_match(&s.name, switched_to))
        .or_else(|| fresh_bar.slots.iter().find(|s| s.kind == UnitKind::Siege));

    if let Some(old_slot) = bar.slots.iter_mut().find(|s| s.kind == UnitKind::Siege) {
        if let Some(fs) = fresh_siege {
            old_slot.name = fs.name.clone();
            old_slot.amount = fs.amount.max(1);
            old_slot.tap_x = fs.tap_x;
            old_slot.tap_y = fs.tap_y;
            old_slot.ocr_x = fs.ocr_x;
            old_slot.ocr_y = fs.ocr_y;
            old_slot.header_pixel = fs.header_pixel;
        } else {
            old_slot.name = switched_to.to_string();
        }
    } else if let Some(fs) = fresh_siege {
        let mut cloned = fs.clone();
        cloned.slot_index = bar.slots.len();
        bar.slots.push(cloned);
    }
}

fn draw_box_rgba(img: &mut Image, rect: (i32, i32, u32, u32), color: [u8; 4], thickness: u32) {
    let (iw, ih) = img.dimensions();
    let x0 = rect.0.max(0) as u32;
    let y0 = rect.1.max(0) as u32;
    let x1 = (rect.0.max(0) as u32).saturating_add(rect.2).min(iw);
    let y1 = (rect.1.max(0) as u32).saturating_add(rect.3).min(ih);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let px = image::Rgba(color);
    for t in 0..thickness {
        let ty = y0.saturating_add(t).min(y1 - 1);
        let by = y1.saturating_sub(1 + t).max(y0);
        for x in x0..x1 {
            img.put_pixel(x, ty, px);
            img.put_pixel(x, by, px);
        }
        let lx = x0.saturating_add(t).min(x1 - 1);
        let rx = x1.saturating_sub(1 + t).max(x0);
        for y in y0..y1 {
            img.put_pixel(lx, y, px);
            img.put_pixel(rx, y, px);
        }
    }
}

fn save_siege_picker_overlay(
    screen: &Image,
    switch_pos: (i32, i32),
    hits: &[PickerHit],
    preferred_norm: &str,
) -> bool {
    let mut ov = screen.clone();
    // Picker ROI in cyan.
    draw_box_rgba(&mut ov, SIEGE_PICKER_ROI, [0, 220, 255, 255], 2);
    // Switch button ROI & matched button center box.
    draw_box_rgba(&mut ov, SWITCH_SIEGE_ROI, [180, 180, 255, 255], 1);
    draw_box_rgba(
        &mut ov,
        (switch_pos.0 - 8, switch_pos.1 - 8, 16, 16),
        [0, 255, 120, 255],
        2,
    );
    for h in hits {
        let rect = (
            h.cx - (h.tw as i32 / 2),
            h.cy - (h.th as i32 / 2),
            h.tw,
            h.th,
        );
        let color = if normalize_siege_stem(&h.stem) == preferred_norm {
            [60, 255, 100, 255]
        } else {
            [255, 220, 0, 255]
        };
        draw_box_rgba(&mut ov, rect, color, 2);
    }
    let dir = xbemod_common::logs_path("attack_crops");
    let _ = std::fs::create_dir_all(&dir);
    ov.save(dir.join("siege_picker_overlay.png")).is_ok()
}

/// Ensure the preferred Siege Machine is selected on the live `AttackBar` before deploying.
pub async fn ensure_preferred_siege(
    bot: &mut Bot,
    current_bar: &AttackBar,
    preferred: &str,
    dry_run: bool,
) -> Result<SiegeSwitchOutcome> {
    let pref_trim = preferred.trim();
    let pref_norm = normalize_siege_stem(pref_trim);
    if pref_norm.is_empty() || pref_norm == "auto" {
        return Ok(SiegeSwitchOutcome::Disabled);
    }

    let current_name = current_siege_in_bar(current_bar).map(|s| s.name.clone());
    if let Some(ref cur) = current_name {
        if is_siege_match(cur, pref_trim) {
            tracing::info!(
                "siege: already matched preferred='{}' (active_slot='{}') -> skip switch",
                pref_trim,
                cur
            );
            return Ok(SiegeSwitchOutcome::AlreadyMatched(cur.clone()));
        }
    }

    let sw_path = Path::new(SWITCH_SIEGE_TEMPLATE_PATH);
    if !xbemod_vision::assets::exists(sw_path) {
        tracing::warn!("siege: missing switch template {}", SWITCH_SIEGE_TEMPLATE_PATH);
        return Ok(SiegeSwitchOutcome::SwitchButtonNotFound);
    }
    let sw_tmpl = Template::load(sw_path)?;

    let bar_screen = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let sw_bounds = (
        SWITCH_SIEGE_ROI.0.max(0),
        SWITCH_SIEGE_ROI.1.max(0),
        (SWITCH_SIEGE_ROI.0 + SWITCH_SIEGE_ROI.2 as i32).min(bar_screen.width() as i32),
        (SWITCH_SIEGE_ROI.1 + SWITCH_SIEGE_ROI.3 as i32).min(bar_screen.height() as i32),
    );
    let sw_matcher = TemplateMatcher {
        min_confidence: 0.50,
        scales: vec![1.0],
        ..Default::default()
    };
    let sw_best = TemplateMatcher::prepare_region_cache(&bar_screen, sw_bounds)
        .and_then(|cache| sw_matcher.find_best_cached(&cache, &sw_tmpl));
    let Some(sw_hit) = sw_best.as_ref().filter(|h| h.confidence >= SWITCH_SIEGE_MIN_CONF) else {
        let best_str = match sw_best {
            Some(h) => format!("({},{}) conf={:.3}", h.center().0, h.center().1, h.confidence),
            None => "none".to_string(),
        };
        tracing::info!(
            "siege: skip switch (reason=switch_btn_not_found, preferred='{}', active={:?}, roi={:?}, best={})",
            pref_trim,
            current_name,
            SWITCH_SIEGE_ROI,
            best_str
        );
        return Ok(SiegeSwitchOutcome::SwitchButtonNotFound);
    };

    let (sx, sy) = sw_hit.center();
    tracing::info!(
        "siege: switch_siege found @({},{}) conf={:.3} (active={:?} -> preferred='{}') -> opening picker",
        sx,
        sy,
        sw_hit.confidence,
        current_name,
        pref_trim
    );
    bot.emulator.tap(sx, sy).await?;
    sleep_control(Duration::from_millis(SIEGE_PICKER_OPEN_DELAY_MS)).await?;

    let picker_screen =
        capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let picker_bounds = (
        SIEGE_PICKER_ROI.0.max(0),
        SIEGE_PICKER_ROI.1.max(0),
        (SIEGE_PICKER_ROI.0 + SIEGE_PICKER_ROI.2 as i32).min(picker_screen.width() as i32),
        (SIEGE_PICKER_ROI.1 + SIEGE_PICKER_ROI.3 as i32).min(picker_screen.height() as i32),
    );
    let picker_cache = TemplateMatcher::prepare_region_cache(&picker_screen, picker_bounds);
    let picker_matcher = TemplateMatcher {
        min_confidence: SIEGE_PICKER_MIN_CONF.min(SIEGE_PICKER_NEAR_FLOOR),
        scales: vec![1.0],
        ..Default::default()
    };
    let mut ok_hits: Vec<PickerHit> = Vec::new();
    let mut near_hits: Vec<PickerHit> = Vec::new();
    let mut loaded = 0usize;

    if let Some(ref cache) = picker_cache {
        for &(stem, _label) in SIEGE_CATALOG {
            let p = Path::new(SIEGE_TEMPLATES_DIR).join(format!("{}.png", stem));
            if !xbemod_vision::assets::exists(&p) {
                continue;
            }
            let Ok(tmpl) = Template::load(&p) else {
                continue;
            };
            loaded += 1;
            let (tw, th) = tmpl.image.dimensions();
            if let Some(hit) = picker_matcher.find_best_cached(cache, &tmpl) {
                let (cx, cy) = hit.center();
                let entry = PickerHit {
                    stem: stem.to_string(),
                    cx,
                    cy,
                    tw,
                    th,
                    conf: hit.confidence,
                };
                if hit.confidence >= SIEGE_PICKER_MIN_CONF {
                    ok_hits.push(entry);
                } else if hit.confidence >= SIEGE_PICKER_NEAR_FLOOR {
                    near_hits.push(entry);
                }
            }
        }
    }

    ok_hits.sort_by(|a, b| b.conf.partial_cmp(&a.conf).unwrap_or(std::cmp::Ordering::Equal));
    near_hits.sort_by(|a, b| b.conf.partial_cmp(&a.conf).unwrap_or(std::cmp::Ordering::Equal));

    let save_ov = dry_run || xbemod_common::save_debug_images(bot.config.advanced.debug_images);
    let ov_saved = if save_ov {
        save_siege_picker_overlay(&picker_screen, (sx, sy), &ok_hits, &pref_norm)
    } else {
        false
    };

    let fmt_list = |list: &[PickerHit]| -> String {
        list.iter()
            .map(|h| format!("{}@({},{})={:.3}", h.stem, h.cx, h.cy, h.conf))
            .collect::<Vec<_>>()
            .join(", ")
    };
    tracing::info!(
        "siege [picker]: roi={:?} loaded={} ok={} near={} ok_list=[{}] near_list=[{}] overlay_saved={}",
        SIEGE_PICKER_ROI,
        loaded,
        ok_hits.len(),
        near_hits.len(),
        fmt_list(&ok_hits),
        fmt_list(&near_hits),
        ov_saved
    );

    let Some(target) = ok_hits
        .iter()
        .find(|h| normalize_siege_stem(&h.stem) == pref_norm)
        .cloned()
    else {
        tracing::info!(
            "siege: skip switch (reason=preferred_not_in_picker, preferred='{}') -> closing picker & keeping default {:?}",
            pref_trim,
            current_name
        );
        let _ = bot.emulator.tap(sx, sy).await;
        sleep_control(Duration::from_millis(SIEGE_AFTER_CLOSE_DELAY_MS)).await?;
        return Ok(SiegeSwitchOutcome::NotInPicker {
            preferred: pref_trim.to_string(),
        });
    };

    if dry_run {
        tracing::info!(
            "siege: dry-run matched '{}' @({},{}) conf={:.3} -> closing picker",
            target.stem,
            target.cx,
            target.cy,
            target.conf
        );
        let _ = bot.emulator.tap(sx, sy).await;
        sleep_control(Duration::from_millis(SIEGE_AFTER_CLOSE_DELAY_MS)).await?;
        return Ok(SiegeSwitchOutcome::DryRunMatched {
            preferred: target.stem,
            conf: target.conf,
        });
    }

    tracing::info!(
        "siege: selecting '{}' @({},{}) conf={:.3} (from {:?})",
        target.stem,
        target.cx,
        target.cy,
        target.conf,
        current_name
    );
    bot.emulator.tap(target.cx, target.cy).await?;
    sleep_control(Duration::from_millis(SIEGE_AFTER_SELECT_DELAY_MS)).await?;

    Ok(SiegeSwitchOutcome::Switched {
        from: current_name,
        to: target.stem,
        conf: target.conf,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_and_match_siege_stems() {
        assert_eq!(normalize_siege_stem("BattleBlimp_2"), "battleblimp");
        assert_eq!(normalize_siege_stem("StoneSlammer"), "stoneslammer");
        assert!(is_siege_match("StoneSlammer_2", "StoneSlammer"));
        assert!(!is_siege_match("LogLauncher", "StoneSlammer"));
        assert!(!is_siege_match("LogLauncher", "Auto"));
        assert!(!is_siege_match("LogLauncher", ""));
    }

    #[test]
    fn current_siege_in_bar_picks_active_siege_only() {
        let bar = AttackBar {
            slots: vec![
                AttackSlot {
                    slot_index: 0,
                    name: "ElectroDragon".to_string(),
                    kind: UnitKind::Troop,
                    amount: 8,
                    tap_x: 100,
                    tap_y: 700,
                    ocr_x: 100,
                    ocr_y: 660,
                    header_pixel: None,
                },
                AttackSlot {
                    slot_index: 1,
                    name: "StoneSlammer".to_string(),
                    kind: UnitKind::Siege,
                    amount: 1,
                    tap_x: 284,
                    tap_y: 700,
                    ocr_x: 284,
                    ocr_y: 660,
                    header_pixel: None,
                },
            ],
        };
        assert_eq!(
            current_siege_in_bar(&bar).map(|s| s.name.as_str()),
            Some("StoneSlammer")
        );
    }

    #[test]
    fn apply_switched_siege_preserves_other_slots_amounts() {
        let mut bar = AttackBar {
            slots: vec![
                AttackSlot {
                    slot_index: 0,
                    name: "ElectroDragon".to_string(),
                    kind: UnitKind::Troop,
                    amount: 9,
                    tap_x: 94,
                    tap_y: 697,
                    ocr_x: 114,
                    ocr_y: 653,
                    header_pixel: None,
                },
                AttackSlot {
                    slot_index: 1,
                    name: "WallWrecker".to_string(),
                    kind: UnitKind::Siege,
                    amount: 1,
                    tap_x: 274,
                    tap_y: 704,
                    ocr_x: 274,
                    ocr_y: 653,
                    header_pixel: None,
                },
            ],
        };
        let fresh_bar = AttackBar {
            slots: vec![
                AttackSlot {
                    slot_index: 0,
                    name: "ElectroDragon".to_string(),
                    kind: UnitKind::Troop,
                    amount: 1,
                    tap_x: 94,
                    tap_y: 695,
                    ocr_x: 115,
                    ocr_y: 653,
                    header_pixel: None,
                },
                AttackSlot {
                    slot_index: 1,
                    name: "StoneSlammer".to_string(),
                    kind: UnitKind::Siege,
                    amount: 1,
                    tap_x: 285,
                    tap_y: 699,
                    ocr_x: 285,
                    ocr_y: 653,
                    header_pixel: None,
                },
            ],
        };
        apply_switched_siege_to_bar(&mut bar, &fresh_bar, "StoneSlammer");
        assert_eq!(bar.slots[0].amount, 9);
        assert_eq!(bar.slots[1].name, "StoneSlammer");
        assert_eq!(bar.slots[1].tap_x, 285);
    }
}