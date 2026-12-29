//! Sell selected Magic Items directly from `MagicItemWindow` (opened from Normal MainScreen).
//!
//! Flow:
//! 1. Ensure `ScreenStep::MagicItemWindow` (if on MainScreen, tap `auto_upgrade/menu/magic_items_btn.png`
//!    in `(865, 690, 55, 55)` and wait up to 2.5s).
//! 2. Scan enabled templates from `assets/templates/collect/magic_items/*.png` inside `(95, 265, 900, 350)`
//!    using `prepare_region_cache` + `find_all_region_cached_nms`.
//! 3. Tap matched item -> delay 1s -> verify red `Sell` button in `(235, 565, 210, 45)` (`#F61E22`, tol=15).
//! 4. In live mode, tap `Sell` -> delay 1s -> verify green `Okay` confirm popup (`free_magic_items::SELL_OKAY_*`)
//!    -> tap -> delay 600ms -> re-scan (handles stacks) up to `MAGIC_ITEM_MAX_SELLS_PER_CYCLE`.
//! 5. Close `MagicItemWindow` cleanly.

use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::click::tap_rect_random;
use crate::helpers::pixels::draw_rect;
use crate::screen::{
    capture_screen, detect_screen, dismiss_screen_step, wait_for_screen_step, ScreenStep,
};
use crate::village::free_magic_items::{
    color_ratio_in_rect, SELL_OKAY_MIN_RATIO, SELL_OKAY_RGB, SELL_OKAY_ROI, SELL_OKAY_TOL,
};
use anyhow::Result;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Duration;
use xbemod_vision::{ColorAnalyzer, Image, Template, TemplateMatcher};

pub const MAGIC_ITEMS_DIR: &str = "assets/templates/collect/magic_items";
pub const MAIN_MAGIC_ITEMS_BTN_PATH: &str = "assets/templates/auto_upgrade/menu/magic_items_btn.png";
/// Magic Items button on Normal MainScreen bottom-right (`20x15` template probed `conf=1.000`).
pub const MAIN_MAGIC_ITEMS_BTN_ROI: (i32, i32, u32, u32) = (865, 690, 55, 55);
pub const MAIN_MAGIC_ITEMS_BTN_MIN_CONF: f32 = 0.85;

/// Full grid area inside `MagicItemWindow` (`21` templates `30x30` probed `conf=0.975..1.000`).
pub const MAGIC_ITEMS_WINDOW_ROI: (i32, i32, u32, u32) = (95, 265, 900, 350);
pub const MAGIC_ITEMS_MIN_CONF: f32 = 0.90;
pub const MAGIC_ITEMS_NEAR_MISS_FLOOR: f32 = 0.75;

/// Item detail modal red `Sell` button (`#F61E22`, probed `8513/9450 = 90.08%` at `tol=15`).
pub const MAGIC_ITEM_SELL_BTN_ROI: (i32, i32, i32, i32) = (235, 565, 210, 45);
pub const MAGIC_ITEM_SELL_BTN_RGB: [u8; 3] = [0xF6, 0x1E, 0x22];
pub const MAGIC_ITEM_SELL_BTN_TOL: u8 = 15;
pub const MAGIC_ITEM_SELL_BTN_MIN_RATIO: f32 = 0.60;

pub const MAGIC_ITEM_OPEN_DELAY_MS: u64 = 1000;
pub const MAGIC_ITEM_CONFIRM_DELAY_MS: u64 = 1000;
pub const MAGIC_ITEM_AFTER_SELL_DELAY_MS: u64 = 600;
pub const MAGIC_ITEM_MAX_SELLS_PER_CYCLE: usize = 25;

const SAFE_OUTSIDE_MODAL_RECT: (i32, i32, u32, u32) = (300, 20, 400, 60);

/// Ordered catalog of `(template_stem, display_label)` matching `assets/templates/collect/magic_items/*.png`.
pub const MAGIC_ITEM_CATALOG: &[(&str, &str)] = &[
    // Potions & Jar
    ("power_pot", "Power Potion"),
    ("resource_pot", "Resource Potion"),
    ("builder_pot", "Builder Potion"),
    ("clocktower_pot", "Clock Tower Potion"),
    ("hero_pot", "Hero Potion"),
    ("research_pot", "Research Potion"),
    ("super_pot", "Super Potion"),
    ("pet_pot", "Pet Potion"),
    ("builderstar_jar", "Builder Star Jar"),
    // Books
    ("book_of_fighting", "Book of Fighting"),
    ("book_of_building", "Book of Building"),
    ("book_of_spells", "Book of Spells"),
    ("book_of_heroes", "Book of Heroes"),
    ("book_of_everything", "Book of Everything"),
    // Runes
    ("rune_of_gold", "Rune of Gold"),
    ("rune_of_elixir", "Rune of Elixir"),
    ("rune_of_darkelixir", "Rune of Dark Elixir"),
    ("rune_of_buildergold", "Rune of Builder Gold"),
    ("rune_of_builderelixir", "Rune of Builder Elixir"),
    // Other
    ("shovel", "Shovel of Obstacles"),
    ("wall_ring", "Wall Ring"),
];

#[derive(Debug, Clone)]
pub struct MagicItemMatch {
    pub stem: String,
    pub cx: i32,
    pub cy: i32,
    pub rect: (i32, i32, u32, u32),
    pub confidence: f32,
}

#[derive(Debug, Clone, Default)]
pub struct MagicItemScanResult {
    pub loaded: usize,
    pub hits: Vec<MagicItemMatch>,
    pub near_misses: Vec<MagicItemMatch>,
}

/// Load only the requested item stems from `dir`.
pub fn load_selected_magic_item_templates(
    dir: &Path,
    enabled_stems: &[String],
    skip_stems: &HashSet<String>,
) -> Vec<(String, Template)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_stem in enabled_stems {
        let stem = raw_stem.trim();
        if stem.is_empty() || skip_stems.contains(stem) || !seen.insert(stem.to_string()) {
            continue;
        }
        let path = dir.join(format!("{stem}.png"));
        if !xbemod_vision::assets::exists(&path) {
            tracing::warn!("magic_items: missing template {}", path.display());
            continue;
        }
        match Template::load(&path) {
            Ok(tmpl) => out.push((stem.to_string(), tmpl)),
            Err(e) => tracing::warn!("magic_items: failed to load {}: {}", path.display(), e),
        }
    }
    out
}

/// Pure-logic scan inside `roi` (xywh) using shared `RegionCache` + exact 1x1 NMS.
pub fn scan_magic_items_in_roi(
    screen: &Image,
    roi: (i32, i32, u32, u32),
    templates: &[(String, Template)],
    min_conf: f32,
    near_floor: f32,
) -> MagicItemScanResult {
    let mut res = MagicItemScanResult {
        loaded: templates.len(),
        ..Default::default()
    };
    let rx0 = roi.0.max(0);
    let ry0 = roi.1.max(0);
    let rx1 = (roi.0 + roi.2 as i32).min(screen.width() as i32);
    let ry1 = (roi.1 + roi.3 as i32).min(screen.height() as i32);
    if rx1 <= rx0 || ry1 <= ry0 || templates.is_empty() {
        return res;
    }

    let Some(cache) = TemplateMatcher::prepare_region_cache(screen, (rx0, ry0, rx1, ry1)) else {
        return res;
    };
    let matcher = TemplateMatcher {
        min_confidence: min_conf.min(near_floor),
        scales: vec![1.0],
        ..Default::default()
    };

    for (stem, tmpl) in templates {
        for m in matcher.find_all_region_cached_nms(&cache, tmpl) {
            let (cx, cy) = m.center();
            let item = MagicItemMatch {
                stem: stem.clone(),
                cx,
                cy,
                rect: (m.x, m.y, m.w, m.h),
                confidence: m.confidence,
            };
            if m.confidence >= min_conf {
                res.hits.push(item);
            } else {
                res.near_misses.push(item);
            }
        }
    }

    res.hits.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    res.near_misses
        .sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    res.near_misses.truncate(5);
    res
}

fn save_scan_overlay(screen: &Image, roi: (i32, i32, u32, u32), scan: &MagicItemScanResult) -> bool {
    let dir = xbemod_common::logs_path("village_crops");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut ov = screen.clone();
    draw_rect(&mut ov, roi.0, roi.1, roi.2, roi.3, (0, 220, 255, 255), 2);
    for nm in scan.near_misses.iter().take(3) {
        draw_rect(&mut ov, nm.rect.0, nm.rect.1, nm.rect.2, nm.rect.3, (255, 140, 0, 255), 1);
    }
    for hit in &scan.hits {
        draw_rect(&mut ov, hit.rect.0, hit.rect.1, hit.rect.2, hit.rect.3, (0, 255, 0, 255), 2);
    }
    ov.save(dir.join("magic_items_scan_overlay.png")).is_ok()
}

fn save_color_box_overlay(
    screen: &Image,
    roi: (i32, i32, i32, i32),
    matched: bool,
    file_name: &str,
) -> bool {
    let dir = xbemod_common::logs_path("village_crops");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut ov = screen.clone();
    let col = if matched {
        (0, 255, 0, 255)
    } else {
        (255, 140, 0, 255)
    };
    draw_rect(&mut ov, roi.0, roi.1, roi.2.max(0) as u32, roi.3.max(0) as u32, col, 3);
    ov.save(dir.join(file_name)).is_ok()
}

fn format_top(items: &[MagicItemMatch], limit: usize) -> String {
    if items.is_empty() {
        return "none".to_string();
    }
    items
        .iter()
        .take(limit)
        .map(|m| format!("{}@({},{})={:.3}", m.stem, m.cx, m.cy, m.confidence))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn close_magic_items_cleanly(bot: &mut Bot) {
    let analyzer = ColorAnalyzer::new();
    let mut last_step = ScreenStep::Unknown;
    for attempt in 1..=4 {
        let Ok(s) = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await else {
            tracing::warn!("magic_items: close failed to capture screen (attempt {}/4)", attempt);
            return;
        };
        last_step = detect_screen(&analyzer, &s, &bot.screen_cfg);
        match last_step {
            ScreenStep::MainScreen | ScreenStep::BuilderMenu => return,
            ScreenStep::MagicItemWindow => {
                let _ = dismiss_screen_step(&*bot.emulator, ScreenStep::MagicItemWindow, &bot.screen_cfg).await;
                let _ = sleep_control(Duration::from_millis(450)).await;
            }
            other => {
                tracing::info!(
                    "magic_items: close attempt {}/4 on {:?} -> tap safe strip {:?}",
                    attempt,
                    other,
                    SAFE_OUTSIDE_MODAL_RECT
                );
                let _ = tap_rect_random(&*bot.emulator, SAFE_OUTSIDE_MODAL_RECT).await;
                let _ = sleep_control(Duration::from_millis(450)).await;
            }
        }
    }
    tracing::warn!(
        "magic_items: close gave up after 4 attempts (still on {:?})",
        last_step
    );
}

async fn open_magic_items_from_main(bot: &mut Bot) -> Result<bool> {
    let analyzer = ColorAnalyzer::new();
    let screen = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if detect_screen(&analyzer, &screen, &bot.screen_cfg) == ScreenStep::MagicItemWindow {
        return Ok(true);
    }

    let btn_path = Path::new(MAIN_MAGIC_ITEMS_BTN_PATH);
    if !xbemod_vision::assets::exists(btn_path) {
        tracing::warn!("magic_items: missing button template {}", MAIN_MAGIC_ITEMS_BTN_PATH);
        return Ok(false);
    }
    let btn_tmpl = Template::load(btn_path)?;
    let scan = scan_magic_items_in_roi(
        &screen,
        MAIN_MAGIC_ITEMS_BTN_ROI,
        &[("magic_items_btn".to_string(), btn_tmpl)],
        MAIN_MAGIC_ITEMS_BTN_MIN_CONF,
        0.60,
    );
    let Some(hit) = scan.hits.first() else {
        let cur_step = detect_screen(&analyzer, &screen, &bot.screen_cfg);
        tracing::info!(
            "magic_items: skip open -> magic_items_btn not found in {:?} on screen={:?} (min_conf={:.2}, near=[{}])",
            MAIN_MAGIC_ITEMS_BTN_ROI,
            cur_step,
            MAIN_MAGIC_ITEMS_BTN_MIN_CONF,
            format_top(&scan.near_misses, 2)
        );
        return Ok(false);
    };

    tracing::info!(
        "magic_items: tapping magic_items_btn @({},{}) conf={:.3} -> opening MagicItemWindow",
        hit.cx,
        hit.cy,
        hit.confidence
    );
    tap_rect_random(&*bot.emulator, hit.rect).await?;
    if wait_for_screen_step(
        &*bot.emulator,
        &mut *bot.capture,
        &bot.screenshot_path,
        &bot.screen_cfg,
        ScreenStep::MagicItemWindow,
        Duration::from_millis(2500),
    )
    .await
    .is_err()
    {
        tracing::warn!("magic_items: MagicItemWindow did not open within 2500ms");
        return Ok(false);
    }
    sleep_control(Duration::from_millis(300)).await?;
    Ok(true)
}

/// Sell selected Magic Items inside `MagicItemWindow`.
/// In `dry_run` mode, opens the window, verifies the first matching item and its red `Sell` button,
/// saves overlays, closes cleanly, and never clicks `Sell`.
pub async fn sell_magic_items_with_mode(bot: &mut Bot, dry_run: bool) -> Result<String> {
    let selected = bot.config.village.sell_magic_items_list.clone();
    if selected.is_empty() {
        let msg = "magic_items: no items selected in sell_magic_items_list -> skip".to_string();
        tracing::info!("{}", msg);
        return Ok(msg);
    }

    let save_ov = dry_run || xbemod_common::save_debug_images(bot.config.advanced.debug_images);
    if !open_magic_items_from_main(bot).await? {
        return Ok("magic_items: failed to open MagicItemWindow".to_string());
    }

    let mut failed_stems: HashSet<String> = HashSet::new();
    let mut sold_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut total_sold = 0u32;
    let mut saved_scan_ov = false;
    let mut stop_reason = "cap_reached";

    for iter in 0..MAGIC_ITEM_MAX_SELLS_PER_CYCLE {
        check_control().await?;
        let templates = load_selected_magic_item_templates(
            Path::new(MAGIC_ITEMS_DIR),
            &selected,
            &failed_stems,
        );
        if templates.is_empty() {
            stop_reason = "no_loadable_or_remaining_templates";
            tracing::info!(
                "magic_items: stop loop (reason={}, selected={}, failed_stems={:?})",
                stop_reason,
                selected.len(),
                failed_stems
            );
            break;
        }

        let screen = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        let scan = scan_magic_items_in_roi(
            &screen,
            MAGIC_ITEMS_WINDOW_ROI,
            &templates,
            MAGIC_ITEMS_MIN_CONF,
            MAGIC_ITEMS_NEAR_MISS_FLOOR,
        );
        if save_ov && !saved_scan_ov {
            saved_scan_ov = save_scan_overlay(&screen, MAGIC_ITEMS_WINDOW_ROI, &scan);
        }
        tracing::info!(
            "magic_items [scan {}]: selected={} loaded={} skip_failed={} ok={} near={} best=[{}] top_near=[{}]",
            iter + 1,
            selected.len(),
            scan.loaded,
            failed_stems.len(),
            scan.hits.len(),
            scan.near_misses.len(),
            format_top(&scan.hits, 1),
            format_top(&scan.near_misses, 3)
        );

        let Some(target) = scan.hits.first().cloned() else {
            stop_reason = "no_enabled_item_found";
            tracing::info!(
                "magic_items: stop loop (reason={}, min_conf={:.2}, near=[{}])",
                stop_reason,
                MAGIC_ITEMS_MIN_CONF,
                format_top(&scan.near_misses, 3)
            );
            break;
        };

        tracing::info!(
            "magic_items: tapping {} @({},{}) conf={:.3}",
            target.stem,
            target.cx,
            target.cy,
            target.confidence
        );
        bot.emulator.tap(target.cx, target.cy).await?;
        sleep_control(Duration::from_millis(MAGIC_ITEM_OPEN_DELAY_MS)).await?;

        let detail_img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        let (sell_m, sell_tot, sell_ratio) = color_ratio_in_rect(
            &detail_img,
            MAGIC_ITEM_SELL_BTN_ROI,
            MAGIC_ITEM_SELL_BTN_RGB,
            MAGIC_ITEM_SELL_BTN_TOL,
        );
        let sell_ok = sell_ratio >= MAGIC_ITEM_SELL_BTN_MIN_RATIO;
        if save_ov {
            let _ = save_color_box_overlay(
                &detail_img,
                MAGIC_ITEM_SELL_BTN_ROI,
                sell_ok,
                "magic_items_sell_overlay.png",
            );
        }
        tracing::info!(
            "magic_items [sell_btn {}]: roi={:?} #F61E22 tol={} matched={}/{} ({:.2}%) ok={}",
            target.stem,
            MAGIC_ITEM_SELL_BTN_ROI,
            MAGIC_ITEM_SELL_BTN_TOL,
            sell_m,
            sell_tot,
            sell_ratio * 100.0,
            sell_ok
        );

        if !sell_ok {
            tracing::info!(
                "magic_items: skip stem '{}' (reason=sell_btn_color_miss {:.2}% < {:.2}%) -> closing detail modal",
                target.stem,
                sell_ratio * 100.0,
                MAGIC_ITEM_SELL_BTN_MIN_RATIO * 100.0
            );
            failed_stems.insert(target.stem.clone());
            let _ = tap_rect_random(&*bot.emulator, SAFE_OUTSIDE_MODAL_RECT).await;
            sleep_control(Duration::from_millis(450)).await?;
            continue;
        }

        if dry_run {
            tracing::info!(
                "magic_items: dry-run verified '{}' sell_btn -> skip clicking Sell, closing window",
                target.stem
            );
            close_magic_items_cleanly(bot).await;
            let msg = format!(
                "magic_items (dry-run): matched {}@({},{}) conf={:.3}, sell_btn={}/{} ({:.2}%) -> SKIP tap Sell | saved overlays",
                target.stem,
                target.cx,
                target.cy,
                target.confidence,
                sell_m,
                sell_tot,
                sell_ratio * 100.0
            );
            return Ok(msg);
        }

        let sell_rect = (
            MAGIC_ITEM_SELL_BTN_ROI.0,
            MAGIC_ITEM_SELL_BTN_ROI.1,
            MAGIC_ITEM_SELL_BTN_ROI.2.max(0) as u32,
            MAGIC_ITEM_SELL_BTN_ROI.3.max(0) as u32,
        );
        tap_rect_random(&*bot.emulator, sell_rect).await?;
        sleep_control(Duration::from_millis(MAGIC_ITEM_CONFIRM_DELAY_MS)).await?;

        let confirm_img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        let (ok_m, ok_tot, ok_ratio) = color_ratio_in_rect(
            &confirm_img,
            SELL_OKAY_ROI,
            SELL_OKAY_RGB,
            SELL_OKAY_TOL,
        );
        let okay_ok = ok_ratio >= SELL_OKAY_MIN_RATIO;
        if save_ov {
            let _ = save_color_box_overlay(
                &confirm_img,
                SELL_OKAY_ROI,
                okay_ok,
                "magic_items_confirm_overlay.png",
            );
        }
        tracing::info!(
            "magic_items [confirm_okay {}]: roi={:?} #6DBC20 tol={} matched={}/{} ({:.2}%) ok={}",
            target.stem,
            SELL_OKAY_ROI,
            SELL_OKAY_TOL,
            ok_m,
            ok_tot,
            ok_ratio * 100.0,
            okay_ok
        );

        if !okay_ok {
            tracing::info!(
                "magic_items: skip stem '{}' (reason=confirm_okay_color_miss {:.2}% < {:.2}%) -> closing confirm modal",
                target.stem,
                ok_ratio * 100.0,
                SELL_OKAY_MIN_RATIO * 100.0
            );
            failed_stems.insert(target.stem.clone());
            let _ = tap_rect_random(&*bot.emulator, SAFE_OUTSIDE_MODAL_RECT).await;
            sleep_control(Duration::from_millis(450)).await?;
            continue;
        }

        let okay_rect = (
            SELL_OKAY_ROI.0,
            SELL_OKAY_ROI.1,
            SELL_OKAY_ROI.2.max(0) as u32,
            SELL_OKAY_ROI.3.max(0) as u32,
        );
        tap_rect_random(&*bot.emulator, okay_rect).await?;
        *sold_counts.entry(target.stem.clone()).or_insert(0) += 1;
        total_sold += 1;
        tracing::info!("magic_items: SOLD {} (total_sold={})", target.stem, total_sold);
        sleep_control(Duration::from_millis(MAGIC_ITEM_AFTER_SELL_DELAY_MS)).await?;
    }

    if stop_reason == "cap_reached" {
        tracing::info!(
            "magic_items: stop loop (reason=cap_reached max={})",
            MAGIC_ITEM_MAX_SELLS_PER_CYCLE
        );
    }

    close_magic_items_cleanly(bot).await;
    let detail = if sold_counts.is_empty() {
        "none".to_string()
    } else {
        sold_counts
            .iter()
            .map(|(k, v)| format!("{k}x{v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let msg = format!(
        "magic_items ({}): sold={} [{}] stop_reason={} skipped_failed={}",
        if dry_run { "dry-run" } else { "live" },
        total_sold,
        detail,
        stop_reason,
        failed_stems.len()
    );
    tracing::info!("{}", msg);
    Ok(msg)
}

/// Production entrypoint: returns number of sold magic items.
pub async fn sell_magic_items(bot: &mut Bot) -> Result<u32> {
    let msg = sell_magic_items_with_mode(bot, false).await?;
    if let Some(rest) = msg.split("sold=").nth(1) {
        if let Some(num) = rest.split_whitespace().next() {
            if let Ok(n) = num.parse::<u32>() {
                return Ok(n);
            }
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn sell_btn_color_probe_matches_red_box() {
        let mut img = ImageBuffer::from_pixel(1080, 760, Rgba([20, 20, 20, 255]));
        for y in 565..610 {
            for x in 235..445 {
                img.put_pixel(x, y, Rgba([0xF6, 0x1E, 0x22, 255]));
            }
        }
        let (m, tot, ratio) = color_ratio_in_rect(
            &img,
            MAGIC_ITEM_SELL_BTN_ROI,
            MAGIC_ITEM_SELL_BTN_RGB,
            MAGIC_ITEM_SELL_BTN_TOL,
        );
        assert_eq!(tot, 9450);
        assert_eq!(m, 9450);
        assert!(ratio >= MAGIC_ITEM_SELL_BTN_MIN_RATIO);
    }

    #[test]
    fn catalog_contains_all_21_unique_stems() {
        let mut set = HashSet::new();
        for (stem, _) in MAGIC_ITEM_CATALOG {
            assert!(set.insert(*stem), "duplicate stem: {stem}");
        }
        assert_eq!(MAGIC_ITEM_CATALOG.len(), 21);
    }
}