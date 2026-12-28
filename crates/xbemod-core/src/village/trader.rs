//! Trader shop helpers: locate `trader.png`, open `TraderWindow`, collect free magic items,
//! and purchase configured items with Raid Medals.

use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::click::tap_rect_random;
use crate::helpers::image_search::rect_bounds;
use crate::helpers::pixels::{draw_rect, grab_screen};
use crate::screen::{
    check_main_screen, is_trader_window, wait_main_screen_kind, MainKind, ScreenStep, detect_screen,
};
use crate::village::super_troop::SUPER_TROOP_BARREL_ROI_XYWH;
use crate::village::view::converge_view;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;
use xbemod_vision::{ColorAnalyzer, Match, Template, TemplateMatcher};

/// Same top-left village ROI `(50, 100, 300, 200)` used by Super Troop barrel scan.
pub const TRADER_ICON_ROI_XYWH: (i32, i32, u32, u32) = SUPER_TROOP_BARREL_ROI_XYWH;
pub const TRADER_ICON_TEMPLATE: &str = "assets/templates/collect/trader/trader.png";
pub const TRADER_WINDOW_TEMPLATE: &str = "assets/templates/screens/trader_window.png";
pub const TRADER_WINDOW_TEMPLATE_ROI: (i32, i32, u32, u32) = (445, 60, 60, 60);
pub const TRADER_MIN_CONF: f32 = 0.78;

fn format_pixel_rgb(img: &xbemod_vision::Image, x: u32, y: u32) -> String {
    let (w, h) = img.dimensions();
    if x >= w || y >= h {
        return format!("({},{})=oob", x, y);
    }
    let px = img.get_pixel(x, y);
    format!("({},{})=#{:02X}{:02X}{:02X}", x, y, px[0], px[1], px[2])
}

/// Steps 1..3: ensure MainScreen Normal + converged (skips `converge_view` if `!bot.needs_converge`),
/// scan `trader.png` in `TRADER_ICON_ROI_XYWH`, tap in live mode, wait 1s, and verify `ScreenStep::TraderWindow`.
pub async fn test_open_trader_window(bot: &mut Bot, dry_run: bool) -> Result<String> {
    let analyzer = ColorAnalyzer::new();
    let dbg_dir = xbemod_common::logs_path("village_crops");
    let _ = std::fs::create_dir_all(&dbg_dir);

    let initial = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if is_trader_window(&analyzer, &initial, &bot.screen_cfg) {
        return Ok("TraderWindow already open (no tap needed)".to_string());
    }

    if check_main_screen(&analyzer, &initial, &bot.screen_cfg) != Some(MainKind::Normal) {
        let kind = wait_main_screen_kind(
            &*bot.emulator,
            &mut *bot.capture,
            &bot.screenshot_path,
            &bot.screen_cfg,
            Duration::from_secs(4),
        )
        .await?;
        if kind != MainKind::Normal {
            let step = detect_screen(&analyzer, &initial, &bot.screen_cfg);
            return Ok(format!(
                "trader: expected MainScreen(Normal), got {:?} (init={:?})",
                kind, step
            ));
        }
    }

    let mut conv_note = "skipped (already converged)".to_string();
    if bot.needs_converge {
        let cv = converge_view(bot, 6, 25, 0.9, 1.2, false).await?;
        bot.needs_converge = false;
        conv_note = format!("centered={} zoom={:.3} ({})", cv.centered, cv.zoom, cv.reason);
    }

    let screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let tmpl_path = Path::new(TRADER_ICON_TEMPLATE);
    let tmpl_exists = xbemod_vision::assets::exists(tmpl_path);
    let best: Option<Match> = if tmpl_exists {
        let tmpl = Template::load(tmpl_path)?;
        TemplateMatcher {
            min_confidence: 0.0,
            scales: vec![0.95, 1.0, 1.05],
            ..Default::default()
        }
        .find_best_region(&screen, &tmpl, rect_bounds(TRADER_ICON_ROI_XYWH))
    } else {
        None
    };

    let matched = best.as_ref().filter(|m| m.confidence >= TRADER_MIN_CONF);
    let mut ov = screen.clone();
    draw_rect(
        &mut ov,
        TRADER_ICON_ROI_XYWH.0,
        TRADER_ICON_ROI_XYWH.1,
        TRADER_ICON_ROI_XYWH.2,
        TRADER_ICON_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    if let Some(m) = best.as_ref() {
        let col = if m.confidence >= TRADER_MIN_CONF {
            (0, 255, 120, 255)
        } else {
            (255, 140, 0, 255)
        };
        draw_rect(&mut ov, m.x, m.y, m.w, m.h, col, 2);
    }
    let ov_saved = ov.save(dbg_dir.join("trader_icon_overlay.png")).is_ok();

    let mode = if dry_run { "DRY-RUN" } else { "LIVE" };
    let icon_desc = match best.as_ref() {
        Some(m) => {
            let (cx, cy) = m.center();
            let tag = if m.confidence >= TRADER_MIN_CONF {
                "MATCH"
            } else {
                "NEAR_MISS"
            };
            format!(
                "{} xy=({},{}) size={}x{} center=({},{}) conf={:.3} scale={:.2}",
                tag, m.x, m.y, m.w, m.h, cx, cy, m.confidence, m.scale
            )
        }
        None => "NONE".to_string(),
    };

    tracing::info!(
        "Trader [{}]: {} | tmpl_exists={} roi={:?} icon={} ov={}",
        mode,
        conv_note,
        tmpl_exists,
        TRADER_ICON_ROI_XYWH,
        icon_desc,
        ov_saved
    );

    if dry_run || matched.is_none() {
        return Ok(format!(
            "Trader [{}] | {} | tmpl={} | {} | ov={} (Logs/village_crops/trader_icon_overlay.png)",
            mode, conv_note, tmpl_exists, icon_desc, ov_saved
        ));
    }

    let m = matched.unwrap();
    tap_rect_random(&*bot.emulator, (m.x, m.y, m.w, m.h)).await?;
    check_control().await?;
    sleep_control(Duration::from_secs(1)).await?;

    let win_img = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let _ = win_img.save(dbg_dir.join("trader_window_raw.png"));
    let step = detect_screen(&analyzer, &win_img, &bot.screen_cfg);
    let verified = step == ScreenStep::TraderWindow;

    let px1 = format_pixel_rgb(&win_img, 1015, 110);
    let px2 = format_pixel_rgb(&win_img, 46, 561);
    let tw_tmpl_path = Path::new(TRADER_WINDOW_TEMPLATE);
    let tw_conf = if xbemod_vision::assets::exists(tw_tmpl_path) {
        Template::load(tw_tmpl_path).ok().and_then(|t| {
            TemplateMatcher {
                min_confidence: 0.0,
                ..Default::default()
            }
            .find_best_region(&win_img, &t, rect_bounds(TRADER_WINDOW_TEMPLATE_ROI))
            .map(|hit| hit.confidence)
        })
    } else {
        None
    };

    let mut win_ov = win_img.clone();
    draw_rect(
        &mut win_ov,
        TRADER_WINDOW_TEMPLATE_ROI.0,
        TRADER_WINDOW_TEMPLATE_ROI.1,
        TRADER_WINDOW_TEMPLATE_ROI.2,
        TRADER_WINDOW_TEMPLATE_ROI.3,
        if verified {
            (0, 255, 120, 255)
        } else {
            (255, 140, 0, 255)
        },
        2,
    );
    for (px, py) in [(1015, 110), (46, 561)] {
        draw_rect(
            &mut win_ov,
            px - 4,
            py - 4,
            9,
            9,
            if verified {
                (0, 255, 120, 255)
            } else {
                (255, 80, 80, 255)
            },
            2,
        );
    }
    let win_ov_saved = win_ov.save(dbg_dir.join("trader_window_overlay.png")).is_ok();

    tracing::info!(
        "Trader [LIVE]: verified={} step={:?} px=[{} {}] tw_conf={:?} win_ov={}",
        verified,
        step,
        px1,
        px2,
        tw_conf,
        win_ov_saved
    );

    Ok(format!(
        "Trader [LIVE] | {} | {} | verified={} step={:?} px=[{} {}] tw_conf={:?} | overlays: trader_icon_overlay.png, trader_window_overlay.png",
        conv_note, icon_desc, verified, step, px1, px2, tw_conf
    ))
}

/// Left-column tab ROI `(45, 160, 130, 250)` containing `gems_tab.png` and `raid_tab.png`.
pub const TRADER_TAB_ROI_XYWH: (i32, i32, u32, u32) = (45, 160, 130, 250);
pub const TRADER_GEMS_TAB_TEMPLATE: &str = "assets/templates/collect/trader/gems_tab.png";
pub const TRADER_RAID_TAB_TEMPLATE: &str = "assets/templates/collect/trader/raid_tab.png";
pub const TRADER_TAB_MIN_CONF: f32 = 0.80;
/// Active tab background probed on `trader_window_raw.png`: `#9CCF1B` tol=20 gave 2959 px (`bbox=(45,176)-(174,204)`), inactive is `#736863`/`#706663` (0 px).
pub const TRADER_ACTIVE_TAB_RGB: (u8, u8, u8) = (0x9C, 0xCF, 0x1B);
pub const TRADER_ACTIVE_TAB_TOL: i32 = 25;
pub const TRADER_ACTIVE_TAB_MIN_PIXELS: usize = 300;

/// Horizontal strip `(300, 350, 700, 60)` holding the `free_item.png` badges on the 3-column offer row.
pub const TRADER_FREE_ITEM_ROI_XYWH: (i32, i32, u32, u32) = (300, 350, 700, 60);
pub const TRADER_FREE_ITEM_TEMPLATE: &str = "assets/templates/collect/trader/free_item.png";
pub const TRADER_FREE_ITEM_MIN_CONF: f32 = 0.80;
/// Minimum horizontal separation (px) between distinct free item cards.
pub const TRADER_FREE_ITEM_DEDUP_DX: i32 = 80;

/// Sold-out brown stamp probed at `(cx, cy - 46)` on `free_item` matches:
/// BEFORE (`trader_window_raw.png`): `0/651` (even at tol=50); AFTER: `602/651` at tol=20 (`#AC5B0D`).
pub const TRADER_SOLD_OUT_DY: i32 = -46;
pub const TRADER_SOLD_OUT_HALF_W: i32 = 15;
pub const TRADER_SOLD_OUT_HALF_H: i32 = 10;
pub const TRADER_SOLD_OUT_RGB: (u8, u8, u8) = (0xAC, 0x5B, 0x0D);
pub const TRADER_SOLD_OUT_TOL: i32 = 25;
pub const TRADER_SOLD_OUT_MIN_PIXELS: usize = 200;

fn tab_active_band(tab_match: &Match) -> (i32, i32, u32, u32) {
    let roi_y0 = TRADER_TAB_ROI_XYWH.1;
    let roi_y1 = TRADER_TAB_ROI_XYWH.1 + TRADER_TAB_ROI_XYWH.3 as i32;
    let y0 = (tab_match.y - 16).max(roi_y0);
    let y1 = (tab_match.y + tab_match.h as i32 + 16).min(roi_y1);
    (
        TRADER_TAB_ROI_XYWH.0,
        y0,
        TRADER_TAB_ROI_XYWH.2,
        (y1 - y0).max(0) as u32,
    )
}

fn count_active_tab_green(img: &xbemod_vision::Image, band: (i32, i32, u32, u32)) -> (usize, usize) {
    let (iw, ih) = img.dimensions();
    let x0 = band.0.max(0) as u32;
    let y0 = band.1.max(0) as u32;
    let x1 = (band.0 + band.2 as i32).max(0).min(iw as i32) as u32;
    let y1 = (band.1 + band.3 as i32).max(0).min(ih as i32) as u32;
    let (tr, tg, tb) = (
        TRADER_ACTIVE_TAB_RGB.0 as i32,
        TRADER_ACTIVE_TAB_RGB.1 as i32,
        TRADER_ACTIVE_TAB_RGB.2 as i32,
    );
    let mut hits = 0usize;
    let mut total = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let px = img.get_pixel(x, y);
            total += 1;
            if (px[0] as i32 - tr).abs() <= TRADER_ACTIVE_TAB_TOL
                && (px[1] as i32 - tg).abs() <= TRADER_ACTIVE_TAB_TOL
                && (px[2] as i32 - tb).abs() <= TRADER_ACTIVE_TAB_TOL
            {
                hits += 1;
            }
        }
    }
    (hits, total)
}

/// Check if a located tab button is currently selected (green `#9CCF1B` background).
pub fn is_tab_active(
    img: &xbemod_vision::Image,
    tab_match: &Match,
) -> (bool, usize, usize, (i32, i32, u32, u32)) {
    let band = tab_active_band(tab_match);
    let (hits, total) = count_active_tab_green(img, band);
    (hits >= TRADER_ACTIVE_TAB_MIN_PIXELS, hits, total, band)
}

/// Scan a trader tab template inside `TRADER_TAB_ROI_XYWH` with `min_confidence = 0.0` for honest logging.
pub fn find_trader_tab(screen: &xbemod_vision::Image, tmpl_path: &str) -> Result<(bool, Option<Match>)> {
    let path = Path::new(tmpl_path);
    if !xbemod_vision::assets::exists(path) {
        return Ok((false, None));
    }
    let tmpl = Template::load(path)?;
    let best = TemplateMatcher {
        min_confidence: 0.0,
        ..Default::default()
    }
    .find_best_region(screen, &tmpl, rect_bounds(TRADER_TAB_ROI_XYWH));
    Ok((true, best))
}

/// Scan all `free_item.png` badges inside `TRADER_FREE_ITEM_ROI_XYWH` and deduplicate by `x`.
/// Returns `(tmpl_exists, best_raw, all_hits_ge_min, deduped_sorted_x)`.
pub fn find_free_items(
    screen: &xbemod_vision::Image,
) -> Result<(bool, Option<Match>, Vec<Match>, Vec<Match>)> {
    let path = Path::new(TRADER_FREE_ITEM_TEMPLATE);
    if !xbemod_vision::assets::exists(path) {
        return Ok((false, None, Vec::new(), Vec::new()));
    }
    let tmpl = Template::load(path)?;
    let bounds = rect_bounds(TRADER_FREE_ITEM_ROI_XYWH);
    let mut hits = TemplateMatcher {
        min_confidence: TRADER_FREE_ITEM_MIN_CONF,
        ..Default::default()
    }
    .find_all_region(screen, &tmpl, bounds);

    let best_raw = if let Some(b) = hits
        .iter()
        .max_by(|a, b| a.confidence.partial_cmp(&b.confidence).unwrap_or(std::cmp::Ordering::Equal))
        .cloned()
    {
        Some(b)
    } else {
        TemplateMatcher {
            min_confidence: 0.0,
            ..Default::default()
        }
        .find_best_region(screen, &tmpl, bounds)
    };

    hits.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap_or(std::cmp::Ordering::Equal));
    let mut dedup: Vec<Match> = Vec::new();
    for m in hits.iter() {
        let cx = m.center().0;
        if dedup.iter().all(|k| (cx - k.center().0).abs() >= TRADER_FREE_ITEM_DEDUP_DX) {
            dedup.push(m.clone());
        }
    }
    dedup.sort_by_key(|m| m.center().0);
    Ok((true, best_raw, hits, dedup))
}

fn count_rgb_box(
    img: &xbemod_vision::Image,
    rect: (i32, i32, u32, u32),
    target: (u8, u8, u8),
    tol: i32,
) -> (usize, usize) {
    let (iw, ih) = img.dimensions();
    let x0 = rect.0.max(0) as u32;
    let y0 = rect.1.max(0) as u32;
    let x1 = (rect.0 + rect.2 as i32).max(0).min(iw as i32) as u32;
    let y1 = (rect.1 + rect.3 as i32).max(0).min(ih as i32) as u32;
    let (tr, tg, tb) = (target.0 as i32, target.1 as i32, target.2 as i32);
    let mut hits = 0usize;
    let mut total = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let px = img.get_pixel(x, y);
            total += 1;
            if (px[0] as i32 - tr).abs() <= tol
                && (px[1] as i32 - tg).abs() <= tol
                && (px[2] as i32 - tb).abs() <= tol
            {
                hits += 1;
            }
        }
    }
    (hits, total)
}

/// Check the brown `#AC5B0D` sold-out stamp above a matched `free_item.png` badge (`y - 46`).
/// Returns `(sold_out, hits, total, check_rect)`.
pub fn is_free_item_sold_out(
    img: &xbemod_vision::Image,
    free_match: &Match,
) -> (bool, usize, usize, (i32, i32, u32, u32)) {
    let (cx, cy) = free_match.center();
    let rect = (
        cx - TRADER_SOLD_OUT_HALF_W,
        cy + TRADER_SOLD_OUT_DY - TRADER_SOLD_OUT_HALF_H,
        (TRADER_SOLD_OUT_HALF_W * 2 + 1) as u32,
        (TRADER_SOLD_OUT_HALF_H * 2 + 1) as u32,
    );
    let (hits, total) = count_rgb_box(img, rect, TRADER_SOLD_OUT_RGB, TRADER_SOLD_OUT_TOL);
    (hits >= TRADER_SOLD_OUT_MIN_PIXELS, hits, total, rect)
}

fn draw_free_overlay(
    screen: &xbemod_vision::Image,
    gems: &Option<Match>,
    gems_active: bool,
    gems_band: Option<(i32, i32, u32, u32)>,
    raid: &Option<Match>,
    raid_active: bool,
    raid_band: Option<(i32, i32, u32, u32)>,
    best_raw: &Option<Match>,
    dedup: &[(Match, bool, usize, usize, (i32, i32, u32, u32))],
    out_path: &Path,
) -> bool {
    let mut ov = screen.clone();
    draw_rect(
        &mut ov,
        TRADER_TAB_ROI_XYWH.0,
        TRADER_TAB_ROI_XYWH.1,
        TRADER_TAB_ROI_XYWH.2,
        TRADER_TAB_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    if let Some(b) = gems_band {
        let col = if gems_active { (0, 255, 120, 255) } else { (255, 140, 0, 255) };
        draw_rect(&mut ov, b.0, b.1, b.2, b.3, col, 2);
    }
    if let Some(m) = gems {
        let col = if m.confidence >= TRADER_TAB_MIN_CONF {
            if gems_active { (0, 255, 120, 255) } else { (255, 180, 0, 255) }
        } else {
            (255, 80, 80, 255)
        };
        draw_rect(&mut ov, m.x, m.y, m.w, m.h, col, 2);
    }
    if let Some(b) = raid_band {
        let col = if raid_active { (0, 255, 120, 255) } else { (100, 180, 255, 255) };
        draw_rect(&mut ov, b.0, b.1, b.2, b.3, col, 2);
    }
    if let Some(m) = raid {
        let col = if m.confidence >= TRADER_TAB_MIN_CONF {
            if raid_active { (0, 255, 120, 255) } else { (100, 180, 255, 255) }
        } else {
            (255, 80, 80, 255)
        };
        draw_rect(&mut ov, m.x, m.y, m.w, m.h, col, 2);
    }
    draw_rect(
        &mut ov,
        TRADER_FREE_ITEM_ROI_XYWH.0,
        TRADER_FREE_ITEM_ROI_XYWH.1,
        TRADER_FREE_ITEM_ROI_XYWH.2,
        TRADER_FREE_ITEM_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    if dedup.is_empty() {
        if let Some(b) = best_raw {
            draw_rect(&mut ov, b.x, b.y, b.w, b.h, (255, 140, 0, 255), 2);
        }
    } else {
        for (m, sold_out, _, _, srect) in dedup {
            let col = if *sold_out {
                (255, 140, 0, 255)
            } else {
                (0, 255, 120, 255)
            };
            draw_rect(&mut ov, m.x, m.y, m.w, m.h, col, 3);
            let scol = if *sold_out {
                (255, 80, 80, 255)
            } else {
                (0, 255, 120, 255)
            };
            draw_rect(&mut ov, srect.0, srect.1, srect.2, srect.3, scol, 2);
        }
    }
    ov.save(out_path).is_ok()
}

fn fmt_tab_status(label: &str, exists: bool, m: &Option<Match>, active_info: Option<(bool, usize, usize)>) -> String {
    if !exists {
        return format!("{}=MISSING_TMPL", label);
    }
    match m {
        Some(hit) => {
            let (cx, cy) = hit.center();
            let conf_ok = hit.confidence >= TRADER_TAB_MIN_CONF;
            let act_str = match active_info {
                Some((act, g, tot)) => format!(" active={} green={}/{}", act, g, tot),
                None => String::new(),
            };
            format!(
                "{}={}@({},{}) conf={:.3}{}",
                label,
                if conf_ok { "OK" } else { "NEAR_MISS" },
                cx,
                cy,
                hit.confidence,
                act_str
            )
        }
        None => format!("{}=NONE", label),
    }
}

type FreeCandidate = (Match, bool, usize, usize, (i32, i32, u32, u32));

fn classify_free_items(screen: &xbemod_vision::Image, dedup: Vec<Match>) -> Vec<FreeCandidate> {
    dedup
        .into_iter()
        .map(|m| {
            let (sold, hits, total, rect) = is_free_item_sold_out(screen, &m);
            (m, sold, hits, total, rect)
        })
        .collect()
}

fn fmt_free_list(items: &[FreeCandidate]) -> String {
    if items.is_empty() {
        return "[]".to_string();
    }
    let parts: Vec<String> = items
        .iter()
        .map(|(m, sold, hits, total, _)| {
            let (cx, cy) = m.center();
            format!(
                "({},{})@{:.3}[sold={}:{}/{}]",
                cx, cy, m.confidence, sold, hits, total
            )
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

/// Ensure a specific Trader tab is active (`#9CCF1B`). If inactive and `!dry_run`, tap it and re-verify.
pub async fn ensure_trader_tab_active(
    bot: &mut Bot,
    tmpl_path: &str,
    label: &str,
    dry_run: bool,
) -> Result<(bool, String)> {
    let screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let (exists, best) = find_trader_tab(&screen, tmpl_path)?;
    let Some(hit) = best.filter(|m| m.confidence >= TRADER_TAB_MIN_CONF) else {
        let info = fmt_tab_status(label, exists, &None, None);
        return Ok((false, format!("{} (not matched)", info)));
    };
    let (active, green, total, _) = is_tab_active(&screen, &hit);
    if active {
        return Ok((true, format!("{} already_active green={}/{} conf={:.3}", label, green, total, hit.confidence)));
    }
    if dry_run {
        return Ok((false, format!("{} inactive green={}/{} conf={:.3} (dry-run, no tap)", label, green, total, hit.confidence)));
    }
    tap_rect_random(&*bot.emulator, (hit.x, hit.y, hit.w, hit.h)).await?;
    check_control().await?;
    sleep_control(Duration::from_millis(600)).await?;

    let after = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let (_, best_after) = find_trader_tab(&after, tmpl_path)?;
    let Some(hit_after) = best_after.filter(|m| m.confidence >= TRADER_TAB_MIN_CONF) else {
        return Ok((false, format!("{} post_tap=NOT_MATCHED", label)));
    };
    let (active_after, green_after, total_after, _) = is_tab_active(&after, &hit_after);
    Ok((
        active_after,
        format!(
            "{} tapped active_after={} green={}/{} (was {}/{})",
            label, active_after, green_after, total_after, green, total
        ),
    ))
}

/// Vision Tester: verify TraderWindow -> verify/switch `gems_tab` (`#9CCF1B`) -> scan & dedup `free_item.png` -> tap in live mode.
pub async fn test_trader_free_items(bot: &mut Bot, dry_run: bool) -> Result<String> {
    let analyzer = ColorAnalyzer::new();
    let dbg_dir = xbemod_common::logs_path("village_crops");
    let _ = std::fs::create_dir_all(&dbg_dir);
    let mode = if dry_run { "DRY-RUN" } else { "LIVE" };

    let mut screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if !is_trader_window(&analyzer, &screen, &bot.screen_cfg) {
        if dry_run {
            let step = detect_screen(&analyzer, &screen, &bot.screen_cfg);
            return Ok(format!(
                "TraderFree [DRY-RUN]: TraderWindow not open (step={:?}). Open Trader first or run LIVE.",
                step
            ));
        }
        let open_msg = test_open_trader_window(bot, false).await?;
        screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        if !is_trader_window(&analyzer, &screen, &bot.screen_cfg) {
            return Ok(format!(
                "TraderFree [LIVE]: failed to open TraderWindow ({})",
                open_msg
            ));
        }
    }

    let (gems_exists, mut gems_hit) = find_trader_tab(&screen, TRADER_GEMS_TAB_TEMPLATE)?;
    let (raid_exists, mut raid_hit) = find_trader_tab(&screen, TRADER_RAID_TAB_TEMPLATE)?;

    let mut gems_info = gems_hit.as_ref().map(|m| is_tab_active(&screen, m));
    let mut raid_info = raid_hit.as_ref().map(|m| is_tab_active(&screen, m));
    let mut switch_note = "no_switch".to_string();

    if !dry_run {
        let need_switch = match (&gems_hit, gems_info) {
            (Some(m), Some((act, _, _, _))) if m.confidence >= TRADER_TAB_MIN_CONF && !act => true,
            _ => false,
        };
        if need_switch {
            let (ok, note) = ensure_trader_tab_active(bot, TRADER_GEMS_TAB_TEMPLATE, "gems_tab", false).await?;
            switch_note = note;
            screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
            gems_hit = find_trader_tab(&screen, TRADER_GEMS_TAB_TEMPLATE)?.1;
            raid_hit = find_trader_tab(&screen, TRADER_RAID_TAB_TEMPLATE)?.1;
            gems_info = gems_hit.as_ref().map(|m| is_tab_active(&screen, m));
            raid_info = raid_hit.as_ref().map(|m| is_tab_active(&screen, m));
            if !ok {
                let ov_saved = draw_free_overlay(
                    &screen,
                    &gems_hit,
                    gems_info.map(|x| x.0).unwrap_or(false),
                    gems_info.map(|x| x.3),
                    &raid_hit,
                    raid_info.map(|x| x.0).unwrap_or(false),
                    raid_info.map(|x| x.3),
                    &None,
                    &[],
                    &dbg_dir.join("trader_free_overlay.png"),
                );
                let msg = format!(
                    "TraderFree [LIVE]: failed to activate gems_tab ({}) | {} | {} | ov={}",
                    switch_note,
                    fmt_tab_status("gems", gems_exists, &gems_hit, gems_info.map(|x| (x.0, x.1, x.2))),
                    fmt_tab_status("raid", raid_exists, &raid_hit, raid_info.map(|x| (x.0, x.1, x.2))),
                    ov_saved
                );
                tracing::info!("{}", msg);
                return Ok(msg);
            }
        }
    }

    let gems_active = gems_info.map(|x| x.0).unwrap_or(false);
    let raid_active = raid_info.map(|x| x.0).unwrap_or(false);
    let (free_exists, best_raw, raw_hits, dedup_raw) = find_free_items(&screen)?;
    let candidates = classify_free_items(&screen, dedup_raw);
    let actionable: Vec<FreeCandidate> = candidates.iter().filter(|c| !c.1).cloned().collect();
    let skip_sold_out = candidates.len() - actionable.len();
    let ov_saved = draw_free_overlay(
        &screen,
        &gems_hit,
        gems_active,
        gems_info.map(|x| x.3),
        &raid_hit,
        raid_active,
        raid_info.map(|x| x.3),
        &best_raw,
        &candidates,
        &dbg_dir.join("trader_free_overlay.png"),
    );

    let gems_str = fmt_tab_status("gems", gems_exists, &gems_hit, gems_info.map(|x| (x.0, x.1, x.2)));
    let raid_str = fmt_tab_status("raid", raid_exists, &raid_hit, raid_info.map(|x| (x.0, x.1, x.2)));
    let best_str = match best_raw.as_ref() {
        Some(b) => {
            let (cx, cy) = b.center();
            format!("best=({},{})@{:.3}", cx, cy, b.confidence)
        }
        None => "best=NONE".to_string(),
    };

    tracing::info!(
        "TraderFree [{}]: {} | {} | switch={} | free_tmpl={} raw_hits={} dedup={} ok={} skip_sold_out={} {} items={} ov={}",
        mode,
        gems_str,
        raid_str,
        switch_note,
        free_exists,
        raw_hits.len(),
        candidates.len(),
        actionable.len(),
        skip_sold_out,
        best_str,
        fmt_free_list(&candidates),
        ov_saved
    );

    if dry_run || !gems_active || actionable.is_empty() {
        let skip_reason = if dry_run {
            "dry_run"
        } else if !gems_active {
            "gems_tab_not_active"
        } else if candidates.is_empty() {
            "no_free_item"
        } else {
            "all_sold_out"
        };
        return Ok(format!(
            "TraderFree [{}] ({}): {} | {} | raw={} dedup={} ok={} skip_sold_out={} {} {} | ov={} (Logs/village_crops/trader_free_overlay.png)",
            mode,
            skip_reason,
            gems_str,
            raid_str,
            raw_hits.len(),
            candidates.len(),
            actionable.len(),
            skip_sold_out,
            best_str,
            fmt_free_list(&candidates),
            ov_saved
        ));
    }

    let mut tapped = 0usize;
    for (m, _, _, _, _) in &actionable {
        tap_rect_random(&*bot.emulator, (m.x, m.y, m.w, m.h)).await?;
        tapped += 1;
        check_control().await?;
        sleep_control(Duration::from_millis(700)).await?;
    }

    let after = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let still_open = is_trader_window(&analyzer, &after, &bot.screen_cfg);
    let (_, best_after, raw_after, dedup_after_raw) = find_free_items(&after)?;
    let cand_after = classify_free_items(&after, dedup_after_raw);
    let rem_actionable = cand_after.iter().filter(|c| !c.1).count();
    let rem_sold_out = cand_after.len() - rem_actionable;
    let (_, g_after) = find_trader_tab(&after, TRADER_GEMS_TAB_TEMPLATE)?;
    let (_, r_after) = find_trader_tab(&after, TRADER_RAID_TAB_TEMPLATE)?;
    let g_after_info = g_after.as_ref().map(|m| is_tab_active(&after, m));
    let r_after_info = r_after.as_ref().map(|m| is_tab_active(&after, m));
    let after_ov_saved = draw_free_overlay(
        &after,
        &g_after,
        g_after_info.map(|x| x.0).unwrap_or(false),
        g_after_info.map(|x| x.3),
        &r_after,
        r_after_info.map(|x| x.0).unwrap_or(false),
        r_after_info.map(|x| x.3),
        &best_after,
        &cand_after,
        &dbg_dir.join("trader_free_after_overlay.png"),
    );

    tracing::info!(
        "TraderFree [LIVE] AFTER: tapped={} still_trader_win={} rem_raw={} rem_ok={} rem_sold_out={} rem_items={} after_ov={}",
        tapped,
        still_open,
        raw_after.len(),
        rem_actionable,
        rem_sold_out,
        fmt_free_list(&cand_after),
        after_ov_saved
    );

    Ok(format!(
        "TraderFree [LIVE]: {} | switch={} | tapped={} {} | after: trader_win={} rem_ok={} rem_sold_out={} {} | overlays: trader_free_overlay.png, trader_free_after_overlay.png",
        gems_str,
        switch_note,
        tapped,
        fmt_free_list(&actionable),
        still_open,
        rem_actionable,
        rem_sold_out,
        fmt_free_list(&cand_after)
    ))
}

/// Raid Medals shop item card ROI `(280, 200, 730, 200)`.
pub const TRADER_RAID_ITEM_ROI_XYWH: (i32, i32, u32, u32) = (280, 200, 730, 200);
pub const TRADER_STARRY_ORE_TEMPLATE: &str = "assets/templates/collect/trader/starry_ore.png";
pub const TRADER_GLOWY_ORE_TEMPLATE: &str = "assets/templates/collect/trader/glowy_ore.png";
pub const TRADER_SHINY_ORE_TEMPLATE: &str = "assets/templates/collect/trader/shiny_ore.png";
pub const TRADER_RESEARCH_POT_TEMPLATE: &str = "assets/templates/collect/trader/research_pot.png";
pub const TRADER_BUILDER_GOLD_TEMPLATE: &str = "assets/templates/collect/trader/builder_gold.png";
pub const TRADER_BUILDER_ELIXIR_TEMPLATE: &str = "assets/templates/collect/trader/builder_elixir.png";
pub const TRADER_CLOCK_TOWER_POT_TEMPLATE: &str = "assets/templates/collect/trader/clock_tower_potion.png";
pub const TRADER_HERO_POT_TEMPLATE: &str = "assets/templates/collect/trader/hero_pot.png";
pub const TRADER_POWER_POT_TEMPLATE: &str = "assets/templates/collect/trader/power_pot.png";
pub const TRADER_RAID_ITEM_MIN_CONF: f32 = 0.95;
pub const TRADER_RAID_P2_SCROLL_COUNT: usize = 2;
pub const TRADER_RAID_P3_SCROLL_COUNT: usize = 3;
pub const TRADER_RAID_SCROLL_DRAG: (i32, i32, i32, i32) = (513, 655, 513, 400);
pub const TRADER_RAID_SCROLL_MS: u32 = 1000;
pub const TRADER_RAID_SCROLL_COUNT: usize = 4;

pub const TRADER_RAID_ITEMS: &[(&str, &str)] = &[
    ("starry_ore", TRADER_STARRY_ORE_TEMPLATE),
    ("glowy_ore", TRADER_GLOWY_ORE_TEMPLATE),
    ("shiny_ore", TRADER_SHINY_ORE_TEMPLATE),
    ("research_pot", TRADER_RESEARCH_POT_TEMPLATE),
    ("builder_gold", TRADER_BUILDER_GOLD_TEMPLATE),
    ("builder_elixir", TRADER_BUILDER_ELIXIR_TEMPLATE),
    ("clock_tower_pot", TRADER_CLOCK_TOWER_POT_TEMPLATE),
    ("hero_pot", TRADER_HERO_POT_TEMPLATE),
    ("power_pot", TRADER_POWER_POT_TEMPLATE),
];

/// Scan each Raid Medal item template in `TRADER_RAID_ITEM_ROI_XYWH` with `min_confidence = 0.0`.
pub fn scan_raid_items(screen: &xbemod_vision::Image) -> Result<Vec<(&'static str, bool, Option<Match>)>> {
    let bounds = rect_bounds(TRADER_RAID_ITEM_ROI_XYWH);
    let mut results = Vec::with_capacity(TRADER_RAID_ITEMS.len());
    for &(label, tmpl_path) in TRADER_RAID_ITEMS {
        let path = Path::new(tmpl_path);
        if !xbemod_vision::assets::exists(path) {
            results.push((label, false, None));
            continue;
        }
        let tmpl = Template::load(path)?;
        let best = TemplateMatcher {
            min_confidence: 0.0,
            ..Default::default()
        }
        .find_best_region(screen, &tmpl, bounds);
        results.push((label, true, best));
    }
    Ok(results)
}

fn fmt_raid_items(items: &[(&'static str, bool, Option<Match>)]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|(label, exists, m)| {
            if !exists {
                return format!("{}=MISSING_TMPL", label);
            }
            match m {
                Some(hit) => {
                    let (cx, cy) = hit.center();
                    let tag = if hit.confidence >= TRADER_RAID_ITEM_MIN_CONF {
                        "OK"
                    } else {
                        "NEAR_MISS"
                    };
                    format!("{}={}@({},{})@{:.3}", label, tag, cx, cy, hit.confidence)
                }
                None => format!("{}=NONE", label),
            }
        })
        .collect();
    parts.join(" ")
}

fn draw_raid_overlay(
    screen: &xbemod_vision::Image,
    raid: &Option<Match>,
    raid_active: bool,
    raid_band: Option<(i32, i32, u32, u32)>,
    items: &[(&'static str, bool, Option<Match>)],
    out_path: &Path,
) -> bool {
    let mut ov = screen.clone();
    draw_rect(
        &mut ov,
        TRADER_TAB_ROI_XYWH.0,
        TRADER_TAB_ROI_XYWH.1,
        TRADER_TAB_ROI_XYWH.2,
        TRADER_TAB_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    if let Some(b) = raid_band {
        let col = if raid_active {
            (0, 255, 120, 255)
        } else {
            (255, 140, 0, 255)
        };
        draw_rect(&mut ov, b.0, b.1, b.2, b.3, col, 2);
    }
    if let Some(m) = raid {
        let col = if raid_active {
            (0, 255, 120, 255)
        } else {
            (100, 180, 255, 255)
        };
        draw_rect(&mut ov, m.x, m.y, m.w, m.h, col, 2);
    }
    draw_rect(
        &mut ov,
        TRADER_RAID_ITEM_ROI_XYWH.0,
        TRADER_RAID_ITEM_ROI_XYWH.1,
        TRADER_RAID_ITEM_ROI_XYWH.2,
        TRADER_RAID_ITEM_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    for (_, _, m) in items {
        if let Some(hit) = m {
            let col = if hit.confidence >= TRADER_RAID_ITEM_MIN_CONF {
                (0, 255, 120, 255)
            } else {
                (255, 140, 0, 255)
            };
            draw_rect(&mut ov, hit.x, hit.y, hit.w, hit.h, col, 2);
        }
    }
    ov.save(out_path).is_ok()
}

/// Vision Tester: switch to `raid_tab` (`#9CCF1B`), save raw + overlay for page 0,
/// and in LIVE mode scroll down 4x (`513,663 -> 513,400`) to capture page 4 (Research Potion).
/// Does NOT purchase items yet; captures ground truth for probing prices, balance, and sold-out markers.
pub async fn test_trader_raid_scan(bot: &mut Bot, dry_run: bool) -> Result<String> {
    let analyzer = ColorAnalyzer::new();
    let dbg_dir = xbemod_common::logs_path("village_crops");
    let _ = std::fs::create_dir_all(&dbg_dir);
    let mode = if dry_run { "DRY-RUN" } else { "LIVE" };

    let mut screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if !is_trader_window(&analyzer, &screen, &bot.screen_cfg) {
        if dry_run {
            let step = detect_screen(&analyzer, &screen, &bot.screen_cfg);
            return Ok(format!(
                "TraderRaid [DRY-RUN]: TraderWindow not open (step={:?}). Open Trader first or run LIVE.",
                step
            ));
        }
        let open_msg = test_open_trader_window(bot, false).await?;
        screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        if !is_trader_window(&analyzer, &screen, &bot.screen_cfg) {
            return Ok(format!(
                "TraderRaid [LIVE]: failed to open TraderWindow ({})",
                open_msg
            ));
        }
    }

    let (raid_exists, mut raid_hit) = find_trader_tab(&screen, TRADER_RAID_TAB_TEMPLATE)?;
    let mut raid_info = raid_hit.as_ref().map(|m| is_tab_active(&screen, m));
    let mut switch_note = "no_switch".to_string();

    if !dry_run {
        let need_switch = match (&raid_hit, raid_info) {
            (Some(m), Some((act, _, _, _))) if m.confidence >= TRADER_TAB_MIN_CONF && !act => true,
            _ => false,
        };
        if need_switch {
            let (ok, note) = ensure_trader_tab_active(bot, TRADER_RAID_TAB_TEMPLATE, "raid_tab", false).await?;
            switch_note = note;
            sleep_control(Duration::from_millis(500)).await?;
            screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
            raid_hit = find_trader_tab(&screen, TRADER_RAID_TAB_TEMPLATE)?.1;
            raid_info = raid_hit.as_ref().map(|m| is_tab_active(&screen, m));
            if !ok {
                let p0_items = scan_raid_items(&screen)?;
                let ov_saved = draw_raid_overlay(
                    &screen,
                    &raid_hit,
                    raid_info.map(|x| x.0).unwrap_or(false),
                    raid_info.map(|x| x.3),
                    &p0_items,
                    &dbg_dir.join("trader_raid_p0_overlay.png"),
                );
                let msg = format!(
                    "TraderRaid [LIVE]: failed to activate raid_tab ({}) | {} | ov={}",
                    switch_note,
                    fmt_tab_status("raid", raid_exists, &raid_hit, raid_info.map(|x| (x.0, x.1, x.2))),
                    ov_saved
                );
                tracing::info!("{}", msg);
                return Ok(msg);
            }
        }
    }

    let raid_active = raid_info.map(|x| x.0).unwrap_or(false);
    let _ = screen.save(dbg_dir.join("trader_raid_p0_raw.png"));
    let p0_items = scan_raid_items(&screen)?;
    let p0_ov = draw_raid_overlay(
        &screen,
        &raid_hit,
        raid_active,
        raid_info.map(|x| x.3),
        &p0_items,
        &dbg_dir.join("trader_raid_p0_overlay.png"),
    );
    let raid_str = fmt_tab_status("raid", raid_exists, &raid_hit, raid_info.map(|x| (x.0, x.1, x.2)));
    let p0_str = fmt_raid_items(&p0_items);

    tracing::info!(
        "TraderRaid [{}] P0: {} | switch={} | {} | ov={}",
        mode,
        raid_str,
        switch_note,
        p0_str,
        p0_ov
    );

    if dry_run || !raid_active {
        let reason = if dry_run { "dry_run" } else { "raid_tab_not_active" };
        return Ok(format!(
            "TraderRaid [{}] ({}): {} | P0: {} | files: trader_raid_p0_raw.png, trader_raid_p0_overlay.png",
            mode, reason, raid_str, p0_str
        ));
    }

    let (sx, sy, ex, ey) = TRADER_RAID_SCROLL_DRAG;
    let mut last_str = String::new();
    let mut found_pages: Vec<String> = Vec::new();
    for (lbl, exists, best) in &p0_items {
        if *exists {
            if let Some(m) = best {
                if m.confidence >= TRADER_RAID_ITEM_MIN_CONF {
                    let (cx, cy) = m.center();
                    found_pages.push(format!("{}@P0({},{})={:.3}", lbl, cx, cy, m.confidence));
                }
            }
        }
    }
    for i in 1..=TRADER_RAID_SCROLL_COUNT {
        check_control().await?;
        let _ = bot.emulator.swipe(sx, sy, ex, ey, TRADER_RAID_SCROLL_MS).await;
        sleep_control(Duration::from_millis(1000)).await?;

        let pi = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        let raw_name = format!("trader_raid_p{}_raw.png", i);
        let ov_name = format!("trader_raid_p{}_overlay.png", i);
        let _ = pi.save(dbg_dir.join(&raw_name));
        let (_, ri_hit) = find_trader_tab(&pi, TRADER_RAID_TAB_TEMPLATE)?;
        let ri_info = ri_hit.as_ref().map(|m| is_tab_active(&pi, m));
        let pi_items = scan_raid_items(&pi)?;
        let pi_ov = draw_raid_overlay(
            &pi,
            &ri_hit,
            ri_info.map(|x| x.0).unwrap_or(false),
            ri_info.map(|x| x.3),
            &pi_items,
            &dbg_dir.join(&ov_name),
        );
        let pi_str = fmt_raid_items(&pi_items);
        for (lbl, exists, best) in &pi_items {
            if *exists {
                if let Some(m) = best {
                    if m.confidence >= TRADER_RAID_ITEM_MIN_CONF {
                        let (cx, cy) = m.center();
                        found_pages.push(format!("{}@P{}({},{})={:.3}", lbl, i, cx, cy, m.confidence));
                    }
                }
            }
        }
        tracing::info!(
            "TraderRaid [LIVE] P{}/{}: swipe({},{})->({},{}) {}ms+1000ms | {} | ov={}",
            i,
            TRADER_RAID_SCROLL_COUNT,
            sx,
            sy,
            ex,
            ey,
            TRADER_RAID_SCROLL_MS,
            pi_str,
            pi_ov
        );
        last_str = pi_str;
    }

    let found_note = if found_pages.is_empty() {
        "NONE".to_string()
    } else {
        found_pages.join(", ")
    };
    Ok(format!(
        "TraderRaid [LIVE]: {} | switch={} | found=[{}] | P{}: {} | files: trader_raid_p0..p{}_*.png",
        raid_str, switch_note, found_note, TRADER_RAID_SCROLL_COUNT, last_str, TRADER_RAID_SCROLL_COUNT
    ))
}

/// Raid Medals OCR ROI `(75, 669, 90, 20)` using dedicated font `assets/ocr_symbols/coc-trader`.
pub const TRADER_MEDAL_OCR_ROI_XYWH: (i32, i32, u32, u32) = (75, 669, 90, 20);
pub const TRADER_MEDAL_OCR_FONT: &str = "coc-trader";
/// Confirm buy button green check at `(510, 490)` (`#85CD2B`, closed state probed as `#E7E8E1`).
pub const TRADER_CONFIRM_PX: (u32, u32) = (510, 490);
pub const TRADER_CONFIRM_RGB: (u8, u8, u8) = (0x85, 0xCD, 0x2B);
pub const TRADER_CONFIRM_TOL: i32 = 25;
/// Confirm buy button tap ROI `(445, 425, 185, 75)`.
pub const TRADER_CONFIRM_TAP_ROI_XYWH: (i32, i32, u32, u32) = (445, 425, 185, 75);
/// Conservative upper-bound item price used to protect `min_save_medals`.
pub const TRADER_MAX_ITEM_COST: u64 = 350;
/// Sold-out `#AC5B0D` offset below the `30x30` item icon center (matches `free_item` row `381-46=335` vs `ore` `286+49=335`).
pub const TRADER_CARD_SOLD_OUT_DY: i32 = 49;
/// Safety cap on repeated buys for a single item card.
pub const TRADER_MAX_BUYS_PER_ITEM: usize = 12;

#[derive(Debug, Clone)]
pub struct TraderRaidBuyOptions {
    pub buy_starry_ore: bool,
    pub buy_glowy_ore: bool,
    pub buy_shiny_ore: bool,
    pub buy_builder_gold: bool,
    pub buy_builder_elixir: bool,
    pub buy_clock_tower_pot: bool,
    pub buy_hero_pot: bool,
    pub buy_power_pot: bool,
    pub buy_research_pot: bool,
    pub min_save_medals: u64,
}

impl Default for TraderRaidBuyOptions {
    fn default() -> Self {
        Self {
            buy_starry_ore: true,
            buy_glowy_ore: true,
            buy_shiny_ore: true,
            buy_builder_gold: false,
            buy_builder_elixir: false,
            buy_clock_tower_pot: false,
            buy_hero_pot: false,
            buy_power_pot: false,
            buy_research_pot: true,
            min_save_medals: 1000,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TraderRaidBuyReport {
    pub medal_start: Option<u64>,
    pub medal_end: Option<u64>,
    pub bought: Vec<(String, u32)>,
    pub skipped: Vec<String>,
    pub stop_reason: String,
}

fn ensure_medal_ocr_font(bot: &Bot) {
    let mut ocr = bot.auto_upgrade_ocr.borrow_mut();
    if !ocr.fonts.contains_key(TRADER_MEDAL_OCR_FONT) {
        let dir = Path::new("assets").join("ocr_symbols").join(TRADER_MEDAL_OCR_FONT);
        if xbemod_vision::assets::is_dir(&dir) {
            if let Err(e) = ocr.load_font(TRADER_MEDAL_OCR_FONT, &dir) {
                tracing::warn!("Trader: failed to load OCR font {}: {}", TRADER_MEDAL_OCR_FONT, e);
            }
        }
    }
}

/// Read Raid Medal balance inside `TRADER_MEDAL_OCR_ROI_XYWH` using `coc-trader` white-text filtering.
/// Rejects any partial read containing `'?'` so `"1???"` returns `None` instead of `Some(1)`.
pub fn read_trader_raid_medals(bot: &Bot, screen: &xbemod_vision::Image) -> (Option<u64>, String) {
    ensure_medal_ocr_font(bot);
    let (x, y, w, h) = TRADER_MEDAL_OCR_ROI_XYWH;
    let (iw, ih) = screen.dimensions();
    if x < 0 || y < 0 || (x as u32) + w > iw || (y as u32) + h > ih {
        return (None, "oob".to_string());
    }
    let ocr = bot.auto_upgrade_ocr.borrow();
    if !ocr.fonts.contains_key(TRADER_MEDAL_OCR_FONT) {
        return (None, "missing_font".to_string());
    }
    let crop = image::imageops::crop_imm(screen, x as u32, y as u32, w, h).to_image();
    let mut white = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
    for (px, py, p) in crop.enumerate_pixels() {
        if p[0] >= 210 && p[1] >= 210 && p[2] >= 200 {
            white.put_pixel(px, py, *p);
        }
    }
    match ocr.recognize(&white, TRADER_MEDAL_OCR_FONT) {
        Ok(res) => {
            if res.text.contains('?') {
                return (None, res.text);
            }
            let digits: String = res.text.chars().filter(|c| c.is_ascii_digit()).collect();
            let parsed = if digits.is_empty() {
                None
            } else {
                digits.parse::<u64>().ok()
            };
            (parsed, res.text)
        }
        Err(e) => (None, format!("err:{}", e)),
    }
}

/// Check the brown `#AC5B0D` sold-out stamp below a Raid Medals item match (`cy + 49`).
pub fn is_raid_card_sold_out(
    img: &xbemod_vision::Image,
    item_match: &Match,
) -> (bool, usize, usize, (i32, i32, u32, u32)) {
    let (cx, cy) = item_match.center();
    let rect = (
        cx - TRADER_SOLD_OUT_HALF_W,
        cy + TRADER_CARD_SOLD_OUT_DY - TRADER_SOLD_OUT_HALF_H,
        (TRADER_SOLD_OUT_HALF_W * 2 + 1) as u32,
        (TRADER_SOLD_OUT_HALF_H * 2 + 1) as u32,
    );
    let (hits, total) = count_rgb_box(img, rect, TRADER_SOLD_OUT_RGB, TRADER_SOLD_OUT_TOL);
    (hits >= TRADER_SOLD_OUT_MIN_PIXELS, hits, total, rect)
}

/// Verify confirm buy window is open via `#85CD2B` pixel at `(510, 490)`.
pub fn is_confirm_window_open(img: &xbemod_vision::Image) -> (bool, String) {
    let (iw, ih) = img.dimensions();
    let (px_x, px_y) = TRADER_CONFIRM_PX;
    let desc = format_pixel_rgb(img, px_x, px_y);
    if px_x >= iw || px_y >= ih {
        return (false, desc);
    }
    let p = img.get_pixel(px_x, px_y);
    let ok = (p[0] as i32 - TRADER_CONFIRM_RGB.0 as i32).abs() <= TRADER_CONFIRM_TOL
        && (p[1] as i32 - TRADER_CONFIRM_RGB.1 as i32).abs() <= TRADER_CONFIRM_TOL
        && (p[2] as i32 - TRADER_CONFIRM_RGB.2 as i32).abs() <= TRADER_CONFIRM_TOL;
    (ok, desc)
}

fn find_single_raid_item(screen: &xbemod_vision::Image, tmpl_path: &str) -> Result<(bool, Option<Match>)> {
    let path = Path::new(tmpl_path);
    if !xbemod_vision::assets::exists(path) {
        return Ok((false, None));
    }
    let tmpl = Template::load(path)?;
    let best = TemplateMatcher {
        min_confidence: 0.0,
        ..Default::default()
    }
    .find_best_region(screen, &tmpl, rect_bounds(TRADER_RAID_ITEM_ROI_XYWH));
    Ok((true, best))
}

fn draw_raid_buy_overlay(
    screen: &xbemod_vision::Image,
    items: &[(&'static str, Option<Match>, bool, (i32, i32, u32, u32))],
    out_path: &Path,
) -> bool {
    let mut ov = screen.clone();
    draw_rect(
        &mut ov,
        TRADER_MEDAL_OCR_ROI_XYWH.0,
        TRADER_MEDAL_OCR_ROI_XYWH.1,
        TRADER_MEDAL_OCR_ROI_XYWH.2,
        TRADER_MEDAL_OCR_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    draw_rect(
        &mut ov,
        TRADER_RAID_ITEM_ROI_XYWH.0,
        TRADER_RAID_ITEM_ROI_XYWH.1,
        TRADER_RAID_ITEM_ROI_XYWH.2,
        TRADER_RAID_ITEM_ROI_XYWH.3,
        (0, 220, 255, 255),
        2,
    );
    for (_, m, sold, srect) in items {
        if let Some(hit) = m {
            let ok_conf = hit.confidence >= TRADER_RAID_ITEM_MIN_CONF;
            let col = if !ok_conf {
                (255, 140, 0, 255)
            } else if *sold {
                (255, 80, 80, 255)
            } else {
                (0, 255, 120, 255)
            };
            draw_rect(&mut ov, hit.x, hit.y, hit.w, hit.h, col, 2);
            if ok_conf {
                draw_rect(&mut ov, srect.0, srect.1, srect.2, srect.3, col, 2);
            }
        }
    }
    ov.save(out_path).is_ok()
}

fn add_buy_count(bought: &mut Vec<(String, u32)>, label: &str) {
    if let Some((_, cnt)) = bought.iter_mut().find(|(l, _)| l == label) {
        *cnt += 1;
    } else {
        bought.push((label.to_string(), 1));
    }
}

async fn buy_items_on_current_page(
    bot: &mut Bot,
    targets: &[(&'static str, &'static str)],
    page_tag: &str,
    min_save: u64,
    dry_run: bool,
    report: &mut TraderRaidBuyReport,
    overlay_path: &Path,
) -> Result<(Option<u64>, bool)> {
    let min_required = min_save.saturating_add(TRADER_MAX_ITEM_COST);
    let mut screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let (mut medal, raw_ocr) = read_trader_raid_medals(bot, &screen);

    let mut found: Vec<(&'static str, &'static str, Match, bool, usize, usize, (i32, i32, u32, u32))> = Vec::new();
    let mut ov_items: Vec<(&'static str, Option<Match>, bool, (i32, i32, u32, u32))> = Vec::new();
    for &(label, tmpl_path) in targets {
        let (exists, best) = find_single_raid_item(&screen, tmpl_path)?;
        if !exists {
            report.skipped.push(format!("{}:missing_tmpl", label));
            continue;
        }
        if let Some(m) = best {
            let (sold, hits, tot, srect) = is_raid_card_sold_out(&screen, &m);
            let matched = m.confidence >= TRADER_RAID_ITEM_MIN_CONF;
            ov_items.push((label, Some(m.clone()), sold, srect));
            if matched {
                found.push((label, tmpl_path, m, sold, hits, tot, srect));
            } else {
                let (cx, cy) = m.center();
                report.skipped.push(format!("{}:near_miss({},{})@{:.3}", label, cx, cy, m.confidence));
            }
        } else {
            report.skipped.push(format!("{}:not_found", label));
        }
    }
    let ov_saved = draw_raid_buy_overlay(&screen, &ov_items, overlay_path);
    // Buy in on-screen left-to-right order.
    found.sort_by_key(|entry| entry.2.center().0);

    let summary: Vec<String> = found
        .iter()
        .map(|(lbl, _, m, sold, hits, tot, _)| {
            let (cx, cy) = m.center();
            format!("{}@({},{})@{:.3}[sold={}:{}/{}]", lbl, cx, cy, m.confidence, sold, hits, tot)
        })
        .collect();
    tracing::info!(
        "TraderRaidBuy [{}] {}: medal={:?} raw_ocr={:?} min_req={} (save={}+{}) found=[{}] ov={}",
        if dry_run { "DRY-RUN" } else { "LIVE" },
        page_tag,
        medal,
        raw_ocr,
        min_required,
        min_save,
        TRADER_MAX_ITEM_COST,
        summary.join(", "),
        ov_saved
    );

    if dry_run {
        for (lbl, _, _, sold, hits, tot, _) in &found {
            if *sold {
                report.skipped.push(format!("{}:sold_out({}/{})", lbl, hits, tot));
            } else {
                report.skipped.push(format!("{}:would_buy(dry_run)", lbl));
            }
        }
        return Ok((medal, false));
    }

    let Some(cur_m) = medal else {
        report.stop_reason = format!("{}:medal_ocr_none(raw={:?})", page_tag, raw_ocr);
        return Ok((None, true));
    };
    if cur_m < min_required {
        report.stop_reason = format!("insufficient_medals({}<{})", cur_m, min_required);
        return Ok((medal, true));
    }

    let dbg_dir = xbemod_common::logs_path("village_crops");
    for (label, tmpl_path, _, _, _, _, _) in &found {
        for attempt in 1..=TRADER_MAX_BUYS_PER_ITEM {
            check_control().await?;
            screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
            let (m_now, raw_now) = read_trader_raid_medals(bot, &screen);
            medal = m_now;
            let Some(bal) = m_now else {
                report.stop_reason = format!("{}:medal_ocr_none_mid(raw={:?})", label, raw_now);
                return Ok((None, true));
            };
            if bal < min_required {
                report.stop_reason = format!("insufficient_medals({}<{})", bal, min_required);
                return Ok((medal, true));
            }

            let (_, best_now) = find_single_raid_item(&screen, tmpl_path)?;
            let Some(hit) = best_now.filter(|m| m.confidence >= TRADER_RAID_ITEM_MIN_CONF) else {
                report.skipped.push(format!("{}:disappeared_after_{}", label, attempt - 1));
                break;
            };
            let (sold, hits, tot, _) = is_raid_card_sold_out(&screen, &hit);
            if sold {
                tracing::info!(
                    "TraderRaidBuy [LIVE]: {} sold_out ({}/{}) -> next item",
                    label, hits, tot
                );
                if attempt == 1 {
                    report.skipped.push(format!("{}:sold_out({}/{})", label, hits, tot));
                }
                break;
            }

            let (cx, cy) = hit.center();
            tracing::info!(
                "TraderRaidBuy [LIVE]: tap {} #{} at ({},{}) conf={:.3} medal_before={}",
                label, attempt, cx, cy, hit.confidence, bal
            );
            tap_rect_random(&*bot.emulator, (hit.x, hit.y, hit.w, hit.h)).await?;
            check_control().await?;
            sleep_control(Duration::from_secs(1)).await?;

            let confirm_img = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
            let (confirm_ok, confirm_px) = is_confirm_window_open(&confirm_img);
            if !confirm_ok {
                let _ = confirm_img.save(dbg_dir.join("trader_raid_confirm_miss.png"));
                tracing::warn!(
                    "TraderRaidBuy [LIVE]: confirm NOT detected for {} (px(510,490)={}, expected #85CD2B) -> saved trader_raid_confirm_miss.png",
                    label, confirm_px
                );
                report.skipped.push(format!("{}:confirm_miss({})", label, confirm_px));
                break;
            }

            tap_rect_random(&*bot.emulator, TRADER_CONFIRM_TAP_ROI_XYWH).await?;
            check_control().await?;
            sleep_control(Duration::from_millis(700)).await?;

            let after_img = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
            let (medal_after, raw_after) = read_trader_raid_medals(bot, &after_img);
            add_buy_count(&mut report.bought, label);
            tracing::info!(
                "TraderRaidBuy [LIVE]: BOUGHT {} #{} | confirm_px={} | medal {:?} -> {:?} (raw={:?})",
                label, attempt, confirm_px, Some(bal), medal_after, raw_after
            );
            medal = medal_after;
        }
    }

    Ok((medal, false))
}

/// Purchase enabled Trader Raid Medal items in on-screen page order:
/// P0 (`starry_ore`, `glowy_ore`, `shiny_ore`) -> scroll 4x `(513,655)->(513,400)` -> P4 (`research_pot`).
/// Stops before any buy when `medal < min_save_medals + TRADER_MAX_ITEM_COST` (350) or OCR returns `None`.
pub async fn buy_trader_raid_items(
    bot: &mut Bot,
    opts: &TraderRaidBuyOptions,
    dry_run: bool,
) -> Result<TraderRaidBuyReport> {
    let analyzer = ColorAnalyzer::new();
    let dbg_dir = xbemod_common::logs_path("village_crops");
    let _ = std::fs::create_dir_all(&dbg_dir);
    let mut report = TraderRaidBuyReport::default();

    let mut screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if !is_trader_window(&analyzer, &screen, &bot.screen_cfg) {
        if dry_run {
            let step = detect_screen(&analyzer, &screen, &bot.screen_cfg);
            report.stop_reason = format!("trader_window_not_open({:?})", step);
            return Ok(report);
        }
        let open_msg = test_open_trader_window(bot, false).await?;
        screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        if !is_trader_window(&analyzer, &screen, &bot.screen_cfg) {
            report.stop_reason = format!("failed_open_trader_window({})", open_msg);
            return Ok(report);
        }
    }

    let (_, raid_hit) = find_trader_tab(&screen, TRADER_RAID_TAB_TEMPLATE)?;
    let raid_active = raid_hit
        .as_ref()
        .map(|m| is_tab_active(&screen, m).0)
        .unwrap_or(false);
    if !raid_active {
        if dry_run {
            report.stop_reason = "raid_tab_not_active(dry_run)".to_string();
            return Ok(report);
        }
        let (ok, note) = ensure_trader_tab_active(bot, TRADER_RAID_TAB_TEMPLATE, "raid_tab", false).await?;
        if !ok {
            report.stop_reason = format!("failed_activate_raid_tab({})", note);
            return Ok(report);
        }
        sleep_control(Duration::from_millis(500)).await?;
        screen = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    }

    let (medal_start, raw_start) = read_trader_raid_medals(bot, &screen);
    report.medal_start = medal_start;
    report.medal_end = medal_start;
    tracing::info!(
        "TraderRaidBuy [{}] START: medal={:?} raw_ocr={:?} min_save={} min_req={}",
        if dry_run { "DRY-RUN" } else { "LIVE" },
        medal_start,
        raw_start,
        opts.min_save_medals,
        opts.min_save_medals.saturating_add(TRADER_MAX_ITEM_COST)
    );

    let mut p0_targets: Vec<(&'static str, &'static str)> = Vec::new();
    if opts.buy_starry_ore {
        p0_targets.push(("starry_ore", TRADER_STARRY_ORE_TEMPLATE));
    }
    if opts.buy_glowy_ore {
        p0_targets.push(("glowy_ore", TRADER_GLOWY_ORE_TEMPLATE));
    }
    if opts.buy_shiny_ore {
        p0_targets.push(("shiny_ore", TRADER_SHINY_ORE_TEMPLATE));
    }

    let mut p2_targets: Vec<(&'static str, &'static str)> = Vec::new();
    if opts.buy_builder_gold {
        p2_targets.push(("builder_gold", TRADER_BUILDER_GOLD_TEMPLATE));
    }
    if opts.buy_builder_elixir {
        p2_targets.push(("builder_elixir", TRADER_BUILDER_ELIXIR_TEMPLATE));
    }
    if opts.buy_clock_tower_pot {
        p2_targets.push(("clock_tower_pot", TRADER_CLOCK_TOWER_POT_TEMPLATE));
    }

    let mut p3_targets: Vec<(&'static str, &'static str)> = Vec::new();
    if opts.buy_hero_pot {
        p3_targets.push(("hero_pot", TRADER_HERO_POT_TEMPLATE));
    }
    if opts.buy_power_pot {
        p3_targets.push(("power_pot", TRADER_POWER_POT_TEMPLATE));
    }

    let mut should_stop = false;
    let mut current_page: usize = 0;
    if !p0_targets.is_empty() {
        let (m_after, stop) = buy_items_on_current_page(
            bot,
            &p0_targets,
            "P0",
            opts.min_save_medals,
            dry_run,
            &mut report,
            &dbg_dir.join("trader_raid_buy_p0_overlay.png"),
        )
        .await?;
        report.medal_end = m_after;
        should_stop = stop;
    }

    let (sx, sy, ex, ey) = TRADER_RAID_SCROLL_DRAG;
    if !dry_run && !should_stop && !p2_targets.is_empty() {
        let steps = TRADER_RAID_P2_SCROLL_COUNT.saturating_sub(current_page);
        for _ in 0..steps {
            check_control().await?;
            let _ = bot.emulator.swipe(sx, sy, ex, ey, TRADER_RAID_SCROLL_MS).await;
            sleep_control(Duration::from_millis(1000)).await?;
        }
        current_page = TRADER_RAID_P2_SCROLL_COUNT;
        let (m_after, stop) = buy_items_on_current_page(
            bot,
            &p2_targets,
            "P2",
            opts.min_save_medals,
            false,
            &mut report,
            &dbg_dir.join("trader_raid_buy_p2_overlay.png"),
        )
        .await?;
        report.medal_end = m_after;
        should_stop = stop;
    }

    if !dry_run && !should_stop && !p3_targets.is_empty() {
        let steps = TRADER_RAID_P3_SCROLL_COUNT.saturating_sub(current_page);
        for _ in 0..steps {
            check_control().await?;
            let _ = bot.emulator.swipe(sx, sy, ex, ey, TRADER_RAID_SCROLL_MS).await;
            sleep_control(Duration::from_millis(1000)).await?;
        }
        current_page = TRADER_RAID_P3_SCROLL_COUNT;
        let (m_after, stop) = buy_items_on_current_page(
            bot,
            &p3_targets,
            "P3",
            opts.min_save_medals,
            false,
            &mut report,
            &dbg_dir.join("trader_raid_buy_p3_overlay.png"),
        )
        .await?;
        report.medal_end = m_after;
        should_stop = stop;
    }

    if !dry_run && !should_stop && opts.buy_research_pot {
        let steps = TRADER_RAID_SCROLL_COUNT.saturating_sub(current_page);
        for _ in 0..steps {
            check_control().await?;
            let _ = bot.emulator.swipe(sx, sy, ex, ey, TRADER_RAID_SCROLL_MS).await;
            sleep_control(Duration::from_millis(1000)).await?;
        }
        let p4_targets = [("research_pot", TRADER_RESEARCH_POT_TEMPLATE)];
        let (m_after, _) = buy_items_on_current_page(
            bot,
            &p4_targets,
            "P4",
            opts.min_save_medals,
            false,
            &mut report,
            &dbg_dir.join("trader_raid_buy_p4_overlay.png"),
        )
        .await?;
        report.medal_end = m_after;
    }

    if report.stop_reason.is_empty() {
        report.stop_reason = if dry_run {
            "dry_run_complete".to_string()
        } else {
            "done".to_string()
        };
    }

    tracing::info!(
        "TraderRaidBuy [{}] END: medal {:?} -> {:?} | bought={:?} | skipped={:?} | stop={}",
        if dry_run { "DRY-RUN" } else { "LIVE" },
        report.medal_start,
        report.medal_end,
        report.bought,
        report.skipped,
        report.stop_reason
    );

    Ok(report)
}

/// Vision Tester wrapper for `buy_trader_raid_items` following the profile's Trader item toggles.
pub async fn test_trader_raid_buy(bot: &mut Bot, dry_run: bool, min_save_medals: u64) -> Result<String> {
    let v = &bot.config.village;
    let opts = TraderRaidBuyOptions {
        buy_starry_ore: v.trader_buy_starry_ore,
        buy_glowy_ore: v.trader_buy_glowy_ore,
        buy_shiny_ore: v.trader_buy_shiny_ore,
        buy_builder_gold: v.trader_buy_builder_gold,
        buy_builder_elixir: v.trader_buy_builder_elixir,
        buy_clock_tower_pot: v.trader_buy_clock_tower_pot,
        buy_hero_pot: v.trader_buy_hero_pot,
        buy_power_pot: v.trader_buy_power_pot,
        buy_research_pot: v.trader_buy_research_pot,
        min_save_medals,
    };
    let r = buy_trader_raid_items(bot, &opts, dry_run).await?;
    Ok(format!(
        "TraderRaidBuy [{}]: medal={:?}->{:?} min_save={} bought={:?} skipped=[{}] stop={}",
        if dry_run { "DRY-RUN" } else { "LIVE" },
        r.medal_start,
        r.medal_end,
        min_save_medals,
        r.bought,
        r.skipped.join(", "),
        r.stop_reason
    ))
}

/// Close `TraderWindow` by tapping its X button at `(1015, 110)`.
pub async fn close_trader_window(bot: &mut Bot) -> Result<bool> {
    let analyzer = ColorAnalyzer::new();
    let img = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if !is_trader_window(&analyzer, &img, &bot.screen_cfg) {
        return Ok(true);
    }
    tap_rect_random(&*bot.emulator, (1005, 100, 20, 20)).await?;
    check_control().await?;
    sleep_control(Duration::from_millis(500)).await?;
    let after = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    let closed = !is_trader_window(&analyzer, &after, &bot.screen_cfg);
    tracing::info!("Trader close: closed={}", closed);
    Ok(closed)
}

/// Full Trader routine for main loop: open `TraderWindow` -> optional free item -> optional Raid Medal buys -> close.
pub async fn run_trader_routine(bot: &mut Bot) -> Result<String> {
    let v = &bot.config.village;
    let do_free = v.trader_enabled;
    let opts = TraderRaidBuyOptions {
        buy_starry_ore: v.trader_buy_starry_ore,
        buy_glowy_ore: v.trader_buy_glowy_ore,
        buy_shiny_ore: v.trader_buy_shiny_ore,
        buy_builder_gold: v.trader_buy_builder_gold,
        buy_builder_elixir: v.trader_buy_builder_elixir,
        buy_clock_tower_pot: v.trader_buy_clock_tower_pot,
        buy_hero_pot: v.trader_buy_hero_pot,
        buy_power_pot: v.trader_buy_power_pot,
        buy_research_pot: v.trader_buy_research_pot,
        min_save_medals: v.trader_min_save_medals,
    };
    let do_raid = v.trader_buy_raid
        && (opts.buy_starry_ore
            || opts.buy_glowy_ore
            || opts.buy_shiny_ore
            || opts.buy_builder_gold
            || opts.buy_builder_elixir
            || opts.buy_clock_tower_pot
            || opts.buy_hero_pot
            || opts.buy_power_pot
            || opts.buy_research_pot);
    if !do_free && !do_raid {
        return Ok("nothing_enabled".to_string());
    }

    let open_msg = test_open_trader_window(bot, false).await?;
    let analyzer = ColorAnalyzer::new();
    let chk = grab_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    if !is_trader_window(&analyzer, &chk, &bot.screen_cfg) {
        return Ok(format!("open_failed: {}", open_msg));
    }

    let mut free_note = "skip".to_string();
    if do_free {
        free_note = test_trader_free_items(bot, false).await?;
    }

    let mut raid_note = "skip".to_string();
    if do_raid {
        let r = buy_trader_raid_items(bot, &opts, false).await?;
        raid_note = format!(
            "medal={:?}->{:?} bought={:?} stop={}",
            r.medal_start, r.medal_end, r.bought, r.stop_reason
        );
    }

    let closed = close_trader_window(bot).await.unwrap_or(false);
    let summary = format!("free=[{}] | raid=[{}] | closed={}", free_note, raid_note, closed);
    tracing::info!("Trader routine done: {}", summary);
    Ok(summary)
}
