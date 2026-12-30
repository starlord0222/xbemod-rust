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

/// Row 1 grid area inside `MagicItemWindow` (up to 7 items, sorted cheapest-first in CoC).
pub const MAGIC_ITEMS_WINDOW_ROI: (i32, i32, u32, u32) = (100, 260, 880, 90);
pub const MAGIC_ITEMS_MIN_CONF: f32 = 0.90;
pub const MAGIC_ITEMS_NEAR_MISS_FLOOR: f32 = 0.75;

/// Capacity OCR (`cur/max`, rendered with `#` as slash in `SymbolOcr`) for Row 1 cards.
pub const MAGIC_ITEMS_OCR_FONT: &str = "coc-magicitems";
pub const MAGIC_ITEM_SLOT_OCR_X0: i32 = 110;
pub const MAGIC_ITEM_SLOT_OCR_Y: i32 = 351;
pub const MAGIC_ITEM_SLOT_OCR_W: u32 = 55;
pub const MAGIC_ITEM_SLOT_OCR_H: u32 = 24;
pub const MAGIC_ITEM_SLOT_STRIDE_X: i32 = 135;
pub const MAGIC_ITEM_SLOT_COUNT: i32 = 7;
/// White-only digit mask thresholds to strip bright red card backgrounds (e.g. RGB 221,94,94).
pub const MAGIC_ITEM_WHITE_MIN: u8 = 230;
pub const MAGIC_ITEM_WHITE_MAX_SAT: u8 = 30;

/// Item detail modal red `Sell` button (`#F61E22`, probed `8513/9450 = 90.08%` at `tol=15`).
pub const MAGIC_ITEM_SELL_BTN_ROI: (i32, i32, i32, i32) = (235, 565, 210, 45);
pub const MAGIC_ITEM_SELL_BTN_RGB: [u8; 3] = [0xF6, 0x1E, 0x22];
pub const MAGIC_ITEM_SELL_BTN_TOL: u8 = 15;
pub const MAGIC_ITEM_SELL_BTN_MIN_RATIO: f32 = 0.60;

/// Item detail modal red close `X` button (`(831, 120, 34, 34)`, center `(848, 136)`).
/// Probed `#F61E22 tol=25`: `471/1156 (40.7%)` when open vs `0/1156 (0.0%)` on window background.
pub const MAGIC_ITEM_DETAIL_CLOSE_ROI: (i32, i32, i32, i32) = (831, 120, 34, 34);
pub const MAGIC_ITEM_DETAIL_CLOSE_TAP_RECT: (i32, i32, u32, u32) = (836, 125, 24, 24);
pub const MAGIC_ITEM_DETAIL_CLOSE_RGB: [u8; 3] = [0xF6, 0x1E, 0x22];
pub const MAGIC_ITEM_DETAIL_CLOSE_TOL: u8 = 25;
pub const MAGIC_ITEM_DETAIL_CLOSE_MIN_RATIO: f32 = 0.25;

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

/// Map a Row 1 template match center `cx` to its capacity OCR rectangle `(x, 351, 55, 24)`.
pub fn magic_item_capacity_roi_for_cx(cx: i32) -> (i32, i32, u32, u32) {
    let center_x0 = MAGIC_ITEM_SLOT_OCR_X0 + (MAGIC_ITEM_SLOT_OCR_W as i32 / 2);
    let half_stride = MAGIC_ITEM_SLOT_STRIDE_X / 2;
    let slot_idx = (((cx - center_x0).max(0) + half_stride) / MAGIC_ITEM_SLOT_STRIDE_X)
        .clamp(0, MAGIC_ITEM_SLOT_COUNT - 1);
    (
        MAGIC_ITEM_SLOT_OCR_X0 + slot_idx * MAGIC_ITEM_SLOT_STRIDE_X,
        MAGIC_ITEM_SLOT_OCR_Y,
        MAGIC_ITEM_SLOT_OCR_W,
        MAGIC_ITEM_SLOT_OCR_H,
    )
}

/// Parse OCR text such as `"1#5"`, `"0#5"`, or `"2/5"` into `(current, max)`.
pub fn parse_magic_item_capacity(text: &str) -> Option<(u32, u32)> {
    let trimmed = text.trim();
    let mut parts = trimmed.split(|c| c == '#' || c == '/');
    let cur_s = parts.next()?.trim();
    let max_s = parts.next()?.trim();
    if parts.next().is_some() || cur_s.is_empty() || max_s.is_empty() {
        return None;
    }
    if !cur_s.chars().all(|c| c.is_ascii_digit()) || !max_s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let cur = cur_s.parse::<u32>().ok()?;
    let max = max_s.parse::<u32>().ok()?;
    if max == 0 {
        return None;
    }
    Some((cur, max))
}

fn crop_rgba_rect(img: &Image, rect: (i32, i32, u32, u32)) -> Option<image::RgbaImage> {
    let (iw, ih) = img.dimensions();
    let x = rect.0.max(0) as u32;
    let y = rect.1.max(0) as u32;
    if x >= iw || y >= ih || rect.2 == 0 || rect.3 == 0 {
        return None;
    }
    let w = rect.2.min(iw - x);
    let h = rect.3.min(ih - y);
    Some(image::imageops::crop_imm(img, x, y, w, h).to_image())
}

fn make_white_digit_mask(crop: &image::RgbaImage) -> (image::RgbaImage, u32) {
    let (cw, ch) = crop.dimensions();
    let mut white_crop = image::RgbaImage::from_pixel(cw, ch, image::Rgba([0, 0, 0, 255]));
    let mut white_px = 0u32;
    for (x, y, p) in crop.enumerate_pixels() {
        let mx = p[0].max(p[1]).max(p[2]);
        let mn = p[0].min(p[1]).min(p[2]);
        if p[0] >= MAGIC_ITEM_WHITE_MIN
            && p[1] >= MAGIC_ITEM_WHITE_MIN
            && p[2] >= MAGIC_ITEM_WHITE_MIN
            && mx - mn <= MAGIC_ITEM_WHITE_MAX_SAT
        {
            white_crop.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            white_px += 1;
        }
    }
    (white_crop, white_px)
}

fn draw_box_rgba(
    img: &mut Image,
    rect: (i32, i32, u32, u32),
    color: [u8; 4],
    thickness: u32,
) {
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

struct MagicItemCapacityRead {
    roi: (i32, i32, u32, u32),
    white_px: u32,
    white_text: String,
    white_parsed: Option<(u32, u32)>,
}

impl MagicItemCapacityRead {
    fn effective(&self) -> Option<(u32, u32)> {
        self.white_parsed
    }
}

fn read_magic_item_capacity(
    bot: &Bot,
    screen: &Image,
    roi: (i32, i32, u32, u32),
    save_crop_tag: Option<&str>,
) -> MagicItemCapacityRead {
    let Some(raw_crop) = crop_rgba_rect(screen, roi) else {
        return MagicItemCapacityRead {
            roi,
            white_px: 0,
            white_text: String::new(),
            white_parsed: None,
        };
    };
    let (white_crop, white_px) = make_white_digit_mask(&raw_crop);

    if let Some(tag) = save_crop_tag {
        let dbg_dir = xbemod_common::logs_path("magic_items");
        let _ = std::fs::create_dir_all(&dbg_dir);
        let _ = raw_crop.save(dbg_dir.join(format!("{}_raw.png", tag)));
        let _ = white_crop.save(dbg_dir.join(format!("{}_white.png", tag)));
    }

    let mut ocr = bot.auto_upgrade_ocr.borrow_mut();
    if !ocr.fonts.contains_key(MAGIC_ITEMS_OCR_FONT) {
        let dir = Path::new("assets").join("ocr_symbols").join(MAGIC_ITEMS_OCR_FONT);
        if xbemod_vision::assets::is_dir(&dir) {
            if let Err(e) = ocr.load_font(MAGIC_ITEMS_OCR_FONT, &dir) {
                tracing::warn!(
                    "magic_items: failed to load OCR font '{}' from {}: {}",
                    MAGIC_ITEMS_OCR_FONT,
                    dir.display(),
                    e
                );
            }
        } else {
            tracing::warn!(
                "magic_items: OCR font dir missing: {}",
                dir.display()
            );
        }
    }

    let white_text = ocr
        .recognize(&white_crop, MAGIC_ITEMS_OCR_FONT)
        .map(|r| r.text)
        .unwrap_or_default();
    let white_parsed = parse_magic_item_capacity(&white_text);

    MagicItemCapacityRead {
        roi,
        white_px,
        white_text,
        white_parsed,
    }
}

fn save_row1_ocr_overlay(
    screen: &Image,
    entries: &[(MagicItemMatch, MagicItemCapacityRead)],
) -> bool {
    let mut ov = screen.clone();
    // Draw Row 1 scan ROI in cyan.
    draw_box_rgba(&mut ov, MAGIC_ITEMS_WINDOW_ROI, [0, 220, 255, 255], 2);
    for (m, cap) in entries {
        draw_box_rgba(&mut ov, m.rect, [255, 220, 0, 255], 2);
        let color = match cap.effective() {
            Some((0, _)) => [255, 60, 60, 255],
            Some((_, _)) => [60, 255, 100, 255],
            None => [255, 165, 0, 255],
        };
        draw_box_rgba(&mut ov, cap.roi, color, 2);
    }
    let dbg_dir = xbemod_common::logs_path("magic_items");
    let _ = std::fs::create_dir_all(&dbg_dir);
    ov.save(dbg_dir.join("magic_items_row1_ocr_overlay.png")).is_ok()
}

async fn close_detail_modal(bot: &mut Bot, screen: &Image, save_ov: bool, reason: &str) -> bool {
    let (m, tot, ratio) = color_ratio_in_rect(
        screen,
        MAGIC_ITEM_DETAIL_CLOSE_ROI,
        MAGIC_ITEM_DETAIL_CLOSE_RGB,
        MAGIC_ITEM_DETAIL_CLOSE_TOL,
    );
    let ok = ratio >= MAGIC_ITEM_DETAIL_CLOSE_MIN_RATIO;
    if save_ov {
        let _ = save_color_box_overlay(
            screen,
            MAGIC_ITEM_DETAIL_CLOSE_ROI,
            ok,
            "magic_items_detail_close_overlay.png",
        );
    }
    tracing::info!(
        "magic_items [detail_close {}]: roi={:?} #F61E22 tol={} matched={}/{} ({:.2}%) min={:.2}% ok={}",
        reason,
        MAGIC_ITEM_DETAIL_CLOSE_ROI,
        MAGIC_ITEM_DETAIL_CLOSE_TOL,
        m,
        tot,
        ratio * 100.0,
        MAGIC_ITEM_DETAIL_CLOSE_MIN_RATIO * 100.0,
        ok
    );
    if ok {
        let _ = tap_rect_random(&*bot.emulator, MAGIC_ITEM_DETAIL_CLOSE_TAP_RECT).await;
        let _ = sleep_control(Duration::from_millis(450)).await;
        true
    } else {
        let _ = tap_rect_random(&*bot.emulator, SAFE_OUTSIDE_MODAL_RECT).await;
        let _ = sleep_control(Duration::from_millis(450)).await;
        false
    }
}

async fn close_magic_items_cleanly(bot: &mut Bot) {
    let analyzer = ColorAnalyzer::new();
    let save_ov = xbemod_common::save_debug_images(bot.config.advanced.debug_images);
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
                let tapped_x = close_detail_modal(
                    bot,
                    &s,
                    save_ov,
                    &format!("close_attempt_{}_{:?}", attempt, other),
                )
                .await;
                if !tapped_x {
                    tracing::info!(
                        "magic_items: close attempt {}/4 on {:?} -> detail X not found, fell back to safe strip {:?}",
                        attempt,
                        other,
                        SAFE_OUTSIDE_MODAL_RECT
                    );
                }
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

        if scan.hits.is_empty() {
            stop_reason = "no_enabled_item_found";
            tracing::info!(
                "magic_items: stop loop (reason={}, min_conf={:.2}, near=[{}])",
                stop_reason,
                MAGIC_ITEMS_MIN_CONF,
                format_top(&scan.near_misses, 3)
            );
            break;
        }

        let mut ocr_entries: Vec<(MagicItemMatch, MagicItemCapacityRead)> = Vec::new();
        let mut ocr_summary_parts: Vec<String> = Vec::new();
        let mut picked: Option<(MagicItemMatch, MagicItemCapacityRead)> = None;
        let mut skipped_zero = 0usize;
        let mut unreadable_cnt = 0usize;

        for hit in &scan.hits {
            let cap_roi = magic_item_capacity_roi_for_cx(hit.cx);
            let save_tag = if save_ov && iter == 0 {
                Some(format!("cap_{}_{}", hit.stem, cap_roi.0))
            } else {
                None
            };
            let cap = read_magic_item_capacity(bot, &screen, cap_roi, save_tag.as_deref());
            let eff = cap.effective();
            let status = match eff {
                Some((0, _)) => {
                    skipped_zero += 1;
                    failed_stems.insert(hit.stem.clone());
                    "skip_zero"
                }
                Some((_, _)) => "ok",
                None => {
                    unreadable_cnt += 1;
                    "ocr_unreadable"
                }
            };
            tracing::info!(
                "magic_items [ocr {}]: pos=({},{}) conf={:.3} cap_roi={:?} font={} mask=({}/{}) white_px={} white={:?}->{:?} status={}",
                hit.stem,
                hit.cx,
                hit.cy,
                hit.confidence,
                cap.roi,
                MAGIC_ITEMS_OCR_FONT,
                MAGIC_ITEM_WHITE_MIN,
                MAGIC_ITEM_WHITE_MAX_SAT,
                cap.white_px,
                cap.white_text,
                cap.white_parsed,
                status
            );
            let eff_label = match eff {
                Some((c, m)) => format!("{}/{}", c, m),
                None => format!("?({})", cap.white_text),
            };
            ocr_summary_parts.push(format!("{}={}[{}]", hit.stem, eff_label, status));

            if picked.is_none() && status != "skip_zero" {
                picked = Some((hit.clone(), MagicItemCapacityRead {
                    roi: cap.roi,
                    white_px: cap.white_px,
                    white_text: cap.white_text.clone(),
                    white_parsed: cap.white_parsed,
                }));
            }
            ocr_entries.push((hit.clone(), cap));
        }

        if save_ov && iter == 0 {
            let saved_ocr_ov = save_row1_ocr_overlay(&screen, &ocr_entries);
            tracing::info!(
                "magic_items [ocr summary {}]: hits={} ok={} skip_zero={} unreadable={} overlay_saved={}",
                iter + 1,
                ocr_entries.len(),
                ocr_entries.len().saturating_sub(skipped_zero + unreadable_cnt),
                skipped_zero,
                unreadable_cnt,
                saved_ocr_ov
            );
        }

        let Some((target, target_cap)) = picked else {
            stop_reason = "no_stocked_item_found";
            tracing::info!(
                "magic_items: stop loop (reason={}, skip_zero={}, unreadable={})",
                stop_reason,
                skipped_zero,
                unreadable_cnt
            );
            if dry_run {
                close_magic_items_cleanly(bot).await;
                return Ok(format!(
                    "magic_items (dry-run): all Row 1 hits empty/skipped | {}",
                    ocr_summary_parts.join(", ")
                ));
            }
            break;
        };

        tracing::info!(
            "magic_items: tapping {} @({},{}) conf={:.3} cap={:?}",
            target.stem,
            target.cx,
            target.cy,
            target.confidence,
            target_cap.effective()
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
            let _ = close_detail_modal(bot, &detail_img, save_ov, &format!("skip_{}", target.stem)).await;
            continue;
        }

        if dry_run {
            tracing::info!(
                "magic_items: dry-run verified '{}' sell_btn -> closing detail modal & window",
                target.stem
            );
            let _ = close_detail_modal(bot, &detail_img, save_ov, "dry_run_done").await;
            close_magic_items_cleanly(bot).await;
            let msg = format!(
                "magic_items (dry-run): matched {}@({},{}) conf={:.3} cap={:?}, sell_btn={}/{} ({:.2}%) -> SKIP tap Sell | OCR=[{}] | saved overlays",
                target.stem,
                target.cx,
                target.cy,
                target.confidence,
                target_cap.effective(),
                sell_m,
                sell_tot,
                sell_ratio * 100.0,
                ocr_summary_parts.join(", ")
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
    fn row1_capacity_roi_maps_columns_cleanly() {
        assert_eq!(magic_item_capacity_roi_for_cx(135), (110, 351, 55, 24));
        assert_eq!(magic_item_capacity_roi_for_cx(272), (245, 351, 55, 24));
        assert_eq!(magic_item_capacity_roi_for_cx(410), (380, 351, 55, 24));
        assert_eq!(magic_item_capacity_roi_for_cx(945), (920, 351, 55, 24));
        assert_eq!(magic_item_capacity_roi_for_cx(1200), (920, 351, 55, 24));
    }

    #[test]
    fn parse_magic_item_capacity_handles_hash_and_slash() {
        assert_eq!(parse_magic_item_capacity("1#5"), Some((1, 5)));
        assert_eq!(parse_magic_item_capacity("0#5"), Some((0, 5)));
        assert_eq!(parse_magic_item_capacity("6#5"), Some((6, 5)));
        assert_eq!(parse_magic_item_capacity(" 12/15 "), Some((12, 15)));
        assert_eq!(parse_magic_item_capacity("0#0"), None);
        assert_eq!(parse_magic_item_capacity("1?5"), None);
        assert_eq!(parse_magic_item_capacity("1#5#2"), None);
    }

    #[test]
    fn detail_close_x_probe_matches_red_box() {
        let mut img = image::RgbaImage::from_pixel(1080, 760, image::Rgba([40, 40, 40, 255]));
        // Fill ~40% of (831,120,34,34) with #F61E22 to simulate probed red X button.
        for y in 120..134 {
            for x in 831..865 {
                img.put_pixel(x, y, image::Rgba([0xF6, 0x1E, 0x22, 255]));
            }
        }
        let (_, _, ratio_open) = color_ratio_in_rect(
            &img,
            MAGIC_ITEM_DETAIL_CLOSE_ROI,
            MAGIC_ITEM_DETAIL_CLOSE_RGB,
            MAGIC_ITEM_DETAIL_CLOSE_TOL,
        );
        assert!(ratio_open >= MAGIC_ITEM_DETAIL_CLOSE_MIN_RATIO);

        let bg = image::RgbaImage::from_pixel(1080, 760, image::Rgba([40, 40, 40, 255]));
        let (_, _, ratio_bg) = color_ratio_in_rect(
            &bg,
            MAGIC_ITEM_DETAIL_CLOSE_ROI,
            MAGIC_ITEM_DETAIL_CLOSE_RGB,
            MAGIC_ITEM_DETAIL_CLOSE_TOL,
        );
        assert!(ratio_bg < MAGIC_ITEM_DETAIL_CLOSE_MIN_RATIO);
    }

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