//! Main Village Loot Cart detection and collection.
//!
//! Flow (similar to Gembox removal, no window):
//! 1. Scan all `lootcart*.png` templates in `assets/templates/collect/loot_cart/` inside ROI `(20, 160, 210, 175)`.
//! 2. Tap the highest-confidence match and wait 1s.
//! 3. Search `collect_lootcart.png` in ROI `(400, 560, 300, 100)`.
//! 4. Tap the Collect button (random inside matched rect) and finish.

use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::click::{click_away, tap_rect_random};
use crate::helpers::pixels::draw_rect;
use crate::screen::capture_screen;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;
use xbemod_vision::{Image, Template, TemplateMatcher};

pub const LOOT_CART_TEMPLATES_DIR: &str = "assets/templates/collect/loot_cart";
pub const LOOT_CART_ICON_ROI_XYWH: (i32, i32, u32, u32) = (20, 160, 210, 175);
pub const LOOT_CART_COLLECT_BTN_PATH: &str = "assets/templates/collect/loot_cart/collect_lootcart.png";
pub const LOOT_CART_COLLECT_BTN_ROI_XYWH: (i32, i32, u32, u32) = (400, 560, 300, 100);
pub const LOOT_CART_ICON_MIN_CONF: f32 = 0.80;
pub const LOOT_CART_COLLECT_MIN_CONF: f32 = 0.80;
pub const LOOT_CART_NEAR_MISS_FLOOR: f32 = 0.55;
pub const LOOT_CART_AFTER_TAP_WAIT_MS: u64 = 1000;
pub const LOOT_CART_AFTER_COLLECT_WAIT_MS: u64 = 600;

#[derive(Debug, Clone)]
pub struct RoiTemplateMatch {
    pub template_name: String,
    pub cx: i32,
    pub cy: i32,
    pub rect: (i32, i32, u32, u32),
    pub confidence: f32,
}

#[derive(Debug, Clone, Default)]
pub struct RoiScanResult {
    pub template_count: usize,
    pub best: Option<RoiTemplateMatch>,
    pub candidates: Vec<RoiTemplateMatch>,
    pub near_misses: Vec<RoiTemplateMatch>,
}

/// Returns `true` when `file_name` matches `lootcart*.png` (case-insensitive) and is not a collect button.
pub fn is_loot_cart_icon_filename(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.starts_with("lootcart")
        && lower.ends_with(".png")
        && !lower.starts_with("lootcart_collect")
}

/// Load all `lootcart*.png` icon templates inside `dir`, sorted by file name.
pub fn load_loot_cart_icon_templates(dir: &Path) -> Vec<(String, Template)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .map(is_loot_cart_icon_filename)
                    .unwrap_or(false)
        })
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown.png")
            .to_string();
        match Template::load(&path) {
            Ok(tmpl) => out.push((name, tmpl)),
            Err(e) => tracing::warn!("loot_cart: failed to load {}: {}", path.display(), e),
        }
    }
    out
}

/// Pure-logic scan inside `roi` (xywh), keeping hits and top near-misses for observability.
pub fn detect_best_in_roi(
    screen: &Image,
    roi: (i32, i32, u32, u32),
    templates: &[(String, Template)],
    min_conf: f32,
    near_floor: f32,
) -> RoiScanResult {
    let mut res = RoiScanResult {
        template_count: templates.len(),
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

    let scan_floor = min_conf.min(near_floor);
    let matcher = TemplateMatcher {
        min_confidence: scan_floor,
        scales: vec![1.0],
        ..Default::default()
    };

    for (name, tmpl) in templates {
        for m in matcher.find_all_region_cached_nms(&cache, tmpl) {
            let (cx, cy) = m.center();
            let item = RoiTemplateMatch {
                template_name: name.clone(),
                cx,
                cy,
                rect: (m.x, m.y, m.w, m.h),
                confidence: m.confidence,
            };
            if m.confidence >= min_conf {
                res.candidates.push(item);
            } else {
                res.near_misses.push(item);
            }
        }
    }

    res.candidates
        .sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    res.near_misses
        .sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    res.near_misses.truncate(5);
    res.best = res.candidates.first().cloned();
    res
}

fn format_top_list(items: &[RoiTemplateMatch], limit: usize) -> String {
    if items.is_empty() {
        return "none".to_string();
    }
    items
        .iter()
        .take(limit)
        .map(|m| format!("{}@({},{})={:.3}", m.template_name, m.cx, m.cy, m.confidence))
        .collect::<Vec<_>>()
        .join(", ")
}

fn save_roi_overlay(
    screen: &Image,
    roi: (i32, i32, u32, u32),
    scan: &RoiScanResult,
    file_name: &str,
) -> bool {
    let dir = xbemod_common::logs_path("village_crops");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut ov = screen.clone();
    draw_rect(&mut ov, roi.0, roi.1, roi.2, roi.3, (0, 220, 255, 255), 2);
    for nm in scan.near_misses.iter().take(3) {
        draw_rect(&mut ov, nm.rect.0, nm.rect.1, nm.rect.2, nm.rect.3, (255, 140, 0, 255), 1);
    }
    if let Some(best) = &scan.best {
        draw_rect(
            &mut ov,
            best.rect.0,
            best.rect.1,
            best.rect.2,
            best.rect.3,
            (0, 255, 0, 255),
            3,
        );
    }
    ov.save(dir.join(file_name)).is_ok()
}

/// Detect and collect the Main Village Loot Cart.
/// In `dry_run` mode, scans the icon ROI only, saves `loot_cart_icon_overlay.png`, and performs no tap.
pub async fn collect_loot_cart_with_mode(bot: &mut Bot, dry_run: bool) -> Result<String> {
    let save_ov = dry_run || xbemod_common::save_debug_images(bot.config.advanced.debug_images);
    let icon_templates = load_loot_cart_icon_templates(Path::new(LOOT_CART_TEMPLATES_DIR));
    if icon_templates.is_empty() {
        let msg = format!(
            "loot_cart: no lootcart*.png templates found in {}",
            LOOT_CART_TEMPLATES_DIR
        );
        tracing::warn!("{}", msg);
        return Ok(msg);
    }

    let screen = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let icon_scan = detect_best_in_roi(
        &screen,
        LOOT_CART_ICON_ROI_XYWH,
        &icon_templates,
        LOOT_CART_ICON_MIN_CONF,
        LOOT_CART_NEAR_MISS_FLOOR,
    );
    let saved_icon_ov =
        save_ov && save_roi_overlay(&screen, LOOT_CART_ICON_ROI_XYWH, &icon_scan, "loot_cart_icon_overlay.png");

    tracing::info!(
        "loot_cart [icon]: templates={} roi={:?} min_conf={:.2} ok={} near_miss={} best=[{}] top_near=[{}]",
        icon_scan.template_count,
        LOOT_CART_ICON_ROI_XYWH,
        LOOT_CART_ICON_MIN_CONF,
        icon_scan.candidates.len(),
        icon_scan.near_misses.len(),
        icon_scan
            .best
            .as_ref()
            .map(|b| format!("{}@({},{})={:.3}", b.template_name, b.cx, b.cy, b.confidence))
            .unwrap_or_else(|| "none".to_string()),
        format_top_list(&icon_scan.near_misses, 3)
    );

    let icon_ov_suffix = if saved_icon_ov {
        " | saved Logs/village_crops/loot_cart_icon_overlay.png"
    } else {
        ""
    };

    let Some(icon_hit) = icon_scan.best else {
        return Ok(format!(
            "loot_cart ({}): icon not found (near=[{}]){}",
            if dry_run { "dry-run" } else { "live" },
            format_top_list(&icon_scan.near_misses, 3),
            icon_ov_suffix
        ));
    };

    if dry_run {
        return Ok(format!(
            "loot_cart (dry-run): icon={}@({},{}) conf={:.3}{}",
            icon_hit.template_name, icon_hit.cx, icon_hit.cy, icon_hit.confidence, icon_ov_suffix
        ));
    }

    check_control().await?;
    tracing::info!(
        "loot_cart: tapping icon {} at ({},{}) conf={:.3}",
        icon_hit.template_name,
        icon_hit.cx,
        icon_hit.cy,
        icon_hit.confidence
    );
    bot.emulator.tap(icon_hit.cx, icon_hit.cy).await?;
    sleep_control(Duration::from_millis(LOOT_CART_AFTER_TAP_WAIT_MS)).await?;

    let btn_path = Path::new(LOOT_CART_COLLECT_BTN_PATH);
    if !xbemod_vision::assets::exists(btn_path) {
        let msg = format!(
            "loot_cart: missing collect button template {}",
            LOOT_CART_COLLECT_BTN_PATH
        );
        tracing::warn!("{}", msg);
        let _ = click_away(&*bot.emulator).await;
        return Ok(msg);
    }
    let btn_tmpl = Template::load(btn_path)?;

    let after_img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let btn_scan = detect_best_in_roi(
        &after_img,
        LOOT_CART_COLLECT_BTN_ROI_XYWH,
        &[("collect_lootcart.png".to_string(), btn_tmpl)],
        LOOT_CART_COLLECT_MIN_CONF,
        LOOT_CART_NEAR_MISS_FLOOR,
    );
    let saved_btn_ov = save_ov
        && save_roi_overlay(
            &after_img,
            LOOT_CART_COLLECT_BTN_ROI_XYWH,
            &btn_scan,
            "loot_cart_collect_overlay.png",
        );

    tracing::info!(
        "loot_cart [collect_btn]: roi={:?} min_conf={:.2} ok={} near_miss={} best=[{}] top_near=[{}]",
        LOOT_CART_COLLECT_BTN_ROI_XYWH,
        LOOT_CART_COLLECT_MIN_CONF,
        btn_scan.candidates.len(),
        btn_scan.near_misses.len(),
        btn_scan
            .best
            .as_ref()
            .map(|b| format!("{}@({},{})={:.3} rect={:?}", b.template_name, b.cx, b.cy, b.confidence, b.rect))
            .unwrap_or_else(|| "none".to_string()),
        format_top_list(&btn_scan.near_misses, 3)
    );

    let ov_suffix = if saved_btn_ov {
        " | saved loot_cart_icon_overlay.png, loot_cart_collect_overlay.png"
    } else {
        icon_ov_suffix
    };

    let Some(btn_hit) = btn_scan.best else {
        let _ = click_away(&*bot.emulator).await;
        return Ok(format!(
            "loot_cart: icon={}@({},{}) conf={:.3}, collect_btn NOT FOUND (near=[{}]){}",
            icon_hit.template_name,
            icon_hit.cx,
            icon_hit.cy,
            icon_hit.confidence,
            format_top_list(&btn_scan.near_misses, 3),
            ov_suffix
        ));
    };

    check_control().await?;
    tracing::info!(
        "loot_cart: tapping collect_btn rect={:?} conf={:.3}",
        btn_hit.rect,
        btn_hit.confidence
    );
    tap_rect_random(&*bot.emulator, btn_hit.rect).await?;
    sleep_control(Duration::from_millis(LOOT_CART_AFTER_COLLECT_WAIT_MS)).await?;

    Ok(format!(
        "loot_cart: COLLECTED icon={}@({},{})[{:.3}] btn@({},{})[{:.3}]{}",
        icon_hit.template_name,
        icon_hit.cx,
        icon_hit.cy,
        icon_hit.confidence,
        btn_hit.cx,
        btn_hit.cy,
        btn_hit.confidence,
        ov_suffix
    ))
}

/// Production entrypoint: returns `true` if Loot Cart was collected.
pub async fn collect_loot_cart(bot: &mut Bot) -> Result<bool> {
    let msg = collect_loot_cart_with_mode(bot, false).await?;
    Ok(msg.contains("COLLECTED"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn icon_filename_filter_matches_lootcart_only() {
        assert!(is_loot_cart_icon_filename("lootcart_1.png"));
        assert!(is_loot_cart_icon_filename("LootCart_Full.PNG"));
        assert!(!is_loot_cart_icon_filename("collect_lootcart.png"));
        assert!(!is_loot_cart_icon_filename("lootcart_collect.png"));
        assert!(!is_loot_cart_icon_filename("notes.txt"));
    }

    #[test]
    fn detects_patch_inside_roi_only() {
        let mut screen = ImageBuffer::from_pixel(300, 300, Rgba([20, 60, 20, 255]));
        let patch = ImageBuffer::from_fn(20, 10, |x, y| {
            Rgba([
                ((x * 11 + 50) % 255) as u8,
                ((y * 23 + 90) % 255) as u8,
                ((x * 7 + y * 13 + 30) % 255) as u8,
                255,
            ])
        });
        for y in 0..patch.height() {
            for x in 0..patch.width() {
                screen.put_pixel(100 + x, 200 + y, *patch.get_pixel(x, y));
            }
        }
        let tmp = std::env::temp_dir().join("xbemod_test_lootcart.png");
        patch.save(&tmp).unwrap();
        let tmpl = Template::load(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);

        let hit = detect_best_in_roi(
            &screen,
            (20, 160, 210, 130),
            &[("lootcart_1.png".to_string(), tmpl)],
            0.80,
            0.55,
        );
        let best = hit.best.expect("should match patch inside ROI");
        assert!((best.cx - 110).abs() <= 2 && (best.cy - 205).abs() <= 2);
    }
}