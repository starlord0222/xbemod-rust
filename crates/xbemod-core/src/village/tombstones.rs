//! Main Village tombstone detection and single-tap clearing.
//!
//! Tapping any single tombstone in Clash of Clans clears all tombstones, so this module
//! scans all `*.png` templates in `assets/templates/collect/tombstones/` inside the cached
//! (or freshly detected) `village_diamond`, logs raw candidate counts + near-misses,
//! saves an overlay in debug/dry-run mode, and taps only the highest-confidence match.

use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::pixels::draw_rect;
use crate::screen::capture_screen;
use crate::village::scenery::is_inside_diamond;
use crate::village::size::get_village_size;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;
use xbemod_vision::{Image, Template, TemplateMatcher};

pub const TOMBSTONES_TEMPLATES_DIR: &str = "assets/templates/collect/tombstones";
pub const TOMBSTONE_MIN_CONF: f32 = 0.85;
pub const TOMBSTONE_NEAR_MISS_FLOOR: f32 = 0.60;
pub const TOMBSTONE_AFTER_TAP_WAIT_MS: u64 = 400;

#[derive(Debug, Clone)]
pub struct TombstoneMatch {
    pub template_name: String,
    pub cx: i32,
    pub cy: i32,
    pub rect: (i32, i32, u32, u32),
    pub confidence: f32,
}

#[derive(Debug, Clone, Default)]
pub struct TombstoneScanResult {
    pub template_count: usize,
    pub best: Option<TombstoneMatch>,
    pub candidates: Vec<TombstoneMatch>,
    pub near_misses: Vec<TombstoneMatch>,
    pub outside_skip: usize,
}

/// Load all `*.png` templates inside `dir`, sorted by file name.
pub fn load_tombstone_templates(dir: &Path) -> Vec<(String, Template)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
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

    let mut out = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown.png")
            .to_string();
        match Template::load(&path) {
            Ok(tmpl) => out.push((name, tmpl)),
            Err(e) => tracing::warn!("tombstones: failed to load {}: {}", path.display(), e),
        }
    }
    out
}

/// Pure-logic detection inside `diamond`, keeping raw counts for hits, outside skips, and near-misses.
pub fn detect_tombstones_in_diamond(
    screen: &Image,
    diamond: (i32, i32, i32, i32),
    templates: &[(String, Template)],
    min_conf: f32,
) -> TombstoneScanResult {
    let (left, right, top, bottom) = diamond;
    let rx0 = left.max(0);
    let ry0 = top.max(0);
    let rx1 = right.min(screen.width() as i32);
    let ry1 = bottom.min(screen.height() as i32);
    let mut res = TombstoneScanResult {
        template_count: templates.len(),
        ..Default::default()
    };
    if rx1 <= rx0 || ry1 <= ry0 || templates.is_empty() {
        return res;
    }

    let Some(cache) = TemplateMatcher::prepare_region_cache(screen, (rx0, ry0, rx1, ry1)) else {
        return res;
    };

    let scan_floor = min_conf.min(TOMBSTONE_NEAR_MISS_FLOOR);
    let matcher = TemplateMatcher {
        min_confidence: scan_floor,
        scales: vec![1.0],
        ..Default::default()
    };

    for (name, tmpl) in templates {
        for m in matcher.find_all_region_cached_nms(&cache, tmpl) {
            let (cx, cy) = m.center();
            if !is_inside_diamond(cx, cy, diamond) {
                res.outside_skip += 1;
                continue;
            }
            let item = TombstoneMatch {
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

fn format_top_list(items: &[TombstoneMatch], limit: usize) -> String {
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

fn save_tombstones_overlay(
    screen: &Image,
    roi: (i32, i32, i32, i32),
    scan: &TombstoneScanResult,
) -> bool {
    let dir = xbemod_common::logs_path("village_crops");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let mut ov = screen.clone();
    let (rx0, ry0, rx1, ry1) = roi;
    draw_rect(
        &mut ov,
        rx0,
        ry0,
        (rx1 - rx0).max(0) as u32,
        (ry1 - ry0).max(0) as u32,
        (0, 220, 255, 255),
        2,
    );
    for nm in scan.near_misses.iter().take(3) {
        draw_rect(&mut ov, nm.cx - 10, nm.cy - 10, 20, 20, (255, 140, 0, 255), 1);
    }
    for c in scan.candidates.iter().skip(1) {
        draw_rect(&mut ov, c.cx - 12, c.cy - 12, 24, 24, (255, 220, 0, 255), 2);
    }
    if let Some(best) = &scan.best {
        draw_rect(
            &mut ov,
            best.cx - 16,
            best.cy - 16,
            32,
            32,
            (0, 255, 0, 255),
            3,
        );
    }
    ov.save(dir.join("tombstones_overlay.png")).is_ok()
}

/// Clear tombstones in Main Village with optional dry-run mode (no tap, saves overlay).
pub async fn clear_tombstones_with_mode(bot: &mut Bot, dry_run: bool) -> Result<String> {
    let screen = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let diamond = match bot.village_diamond {
        Some(d) => d,
        None => {
            let vs = get_village_size(&screen);
            match vs.diamond {
                Some(d) => {
                    bot.village_diamond = Some(d);
                    d
                }
                None => {
                    let msg = "tombstones: diamond unknown, aborting scan".to_string();
                    tracing::warn!("{}", msg);
                    return Ok(msg);
                }
            }
        }
    };

    let (left, right, top, bottom) = diamond;
    let rx0 = left.max(0);
    let ry0 = top.max(0);
    let rx1 = right.min(screen.width() as i32);
    let ry1 = bottom.min(screen.height() as i32);
    if rx1 <= rx0 || ry1 <= ry0 {
        let msg = format!("tombstones: invalid diamond bounds {:?}", diamond);
        tracing::warn!("{}", msg);
        return Ok(msg);
    }

    let templates = load_tombstone_templates(Path::new(TOMBSTONES_TEMPLATES_DIR));
    if templates.is_empty() {
        let msg = format!(
            "tombstones: no *.png templates found in {}",
            TOMBSTONES_TEMPLATES_DIR
        );
        tracing::warn!("{}", msg);
        return Ok(msg);
    }

    let scan = detect_tombstones_in_diamond(&screen, diamond, &templates, TOMBSTONE_MIN_CONF);
    let save_ov = dry_run || xbemod_common::save_debug_images(bot.config.advanced.debug_images);
    let saved_ov = save_ov && save_tombstones_overlay(&screen, (rx0, ry0, rx1, ry1), &scan);

    tracing::info!(
        "tombstones: templates={} diamond={:?} min_conf={:.2} ok={} outside_skip={} near_miss={} best=[{}] top_near=[{}]",
        scan.template_count,
        diamond,
        TOMBSTONE_MIN_CONF,
        scan.candidates.len(),
        scan.outside_skip,
        scan.near_misses.len(),
        scan.best
            .as_ref()
            .map(|b| format!("{}@({},{})={:.3}", b.template_name, b.cx, b.cy, b.confidence))
            .unwrap_or_else(|| "none".to_string()),
        format_top_list(&scan.near_misses, 3)
    );

    let ov_suffix = if saved_ov {
        " | saved Logs/village_crops/tombstones_overlay.png"
    } else {
        ""
    };

    let Some(best) = scan.best else {
        let msg = format!(
            "tombstones ({}): none (ok=0, outside_skip={}, near=[{}]){}",
            if dry_run { "dry-run" } else { "live" },
            scan.outside_skip,
            format_top_list(&scan.near_misses, 3),
            ov_suffix
        );
        return Ok(msg);
    };

    if dry_run {
        let msg = format!(
            "tombstones (dry-run): best={}@({},{}) conf={:.3} (ok={}, outside_skip={}){}",
            best.template_name,
            best.cx,
            best.cy,
            best.confidence,
            scan.candidates.len(),
            scan.outside_skip,
            ov_suffix
        );
        return Ok(msg);
    }

    check_control().await?;
    tracing::info!(
        "tombstones: tapping best {} at ({},{}) conf={:.3}",
        best.template_name,
        best.cx,
        best.cy,
        best.confidence
    );
    bot.emulator.tap(best.cx, best.cy).await?;
    sleep_control(Duration::from_millis(TOMBSTONE_AFTER_TAP_WAIT_MS)).await?;

    Ok(format!(
        "tombstones: TAPPED {}@({},{}) conf={:.3} (ok={}, outside_skip={}){}",
        best.template_name,
        best.cx,
        best.cy,
        best.confidence,
        scan.candidates.len(),
        scan.outside_skip,
        ov_suffix
    ))
}

/// Production entrypoint: returns `true` if a tombstone was tapped.
pub async fn clear_tombstones(bot: &mut Bot) -> Result<bool> {
    let msg = clear_tombstones_with_mode(bot, false).await?;
    Ok(msg.contains("TAPPED"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    fn make_patch(w: u32, h: u32, seed: u8) -> ImageBuffer<Rgba<u8>, Vec<u8>> {
        ImageBuffer::from_fn(w, h, |x, y| {
            let r = seed.wrapping_add((x * 29) as u8).wrapping_add((y * 13) as u8);
            let g = seed.wrapping_add((x * 7) as u8).wrapping_add((y * 41) as u8);
            let b = seed.wrapping_add((x * 19) as u8).wrapping_add((y * 23) as u8);
            Rgba([r, g, b, 255])
        })
    }

    fn blit(
        dst: &mut ImageBuffer<Rgba<u8>, Vec<u8>>,
        src: &ImageBuffer<Rgba<u8>, Vec<u8>>,
        x0: u32,
        y0: u32,
    ) {
        for y in 0..src.height() {
            for x in 0..src.width() {
                dst.put_pixel(x0 + x, y0 + y, *src.get_pixel(x, y));
            }
        }
    }

    #[test]
    fn picks_inside_diamond_and_skips_outside() {
        let mut screen = ImageBuffer::from_pixel(240, 240, Rgba([40, 80, 30, 255]));
        let tmpl_img = make_patch(9, 9, 100);
        // Diamond spans x=[40,200], y=[40,200] -> center (120,120) is inside; (45,45) is outside diamond corner.
        let diamond = (40, 200, 40, 200);
        blit(&mut screen, &tmpl_img, 42, 42);
        blit(&mut screen, &tmpl_img, 116, 116);

        let tmp = std::env::temp_dir().join("xbemod_test_tombstone.png");
        tmpl_img.save(&tmp).unwrap();
        let tmpl = Template::load(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);

        let scan = detect_tombstones_in_diamond(
            &screen,
            diamond,
            &[("tombstone_1.png".to_string(), tmpl)],
            0.85,
        );
        assert!(scan.outside_skip >= 1);
        let best = scan.best.expect("should find inside-diamond tombstone");
        assert!((best.cx - 120).abs() <= 2 && (best.cy - 120).abs() <= 2);
    }
}