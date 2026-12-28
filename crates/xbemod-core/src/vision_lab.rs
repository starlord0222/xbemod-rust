//! General Vision Lab backend helpers for the Vision Tester GUI.
//!
//! Provides interactive probes without hardcoded feature assumptions:
//! OCR Probe (single font or ALL FONTS), Template Probe, Pixel/Color Probe,
//! Screenshot/Crop saver, and Tap/Swipe/ClickAway/Back input tester.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use xbemod_vision::{ColorAnalyzer, Image, Match, Template, TemplateMatcher};

/// Special selector value to probe every font inside `assets/ocr_symbols/`.
pub const ALL_FONTS_LABEL: &str = "ALL FONTS";
/// Subdirectory under `Logs/` where Vision Lab saves crops & overlays.
pub const LAB_DEBUG_SUBDIR: &str = "vision_debug";

const COLOR_YELLOW: (u8, u8, u8, u8) = (255, 220, 40, 255);
const COLOR_GREEN: (u8, u8, u8, u8) = (40, 240, 90, 255);
const COLOR_CYAN: (u8, u8, u8, u8) = (40, 230, 255, 255);
const COLOR_RED: (u8, u8, u8, u8) = (255, 70, 70, 255);
const COLOR_MAGENTA: (u8, u8, u8, u8) = (255, 60, 220, 255);

#[derive(Debug, Clone)]
pub struct LabOcrRequest {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub font: String,
    pub invert: bool,
}

/// A live ROI preset sourced directly from core `RoiConfig` defaults and `pub const` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoiPreset {
    pub label: &'static str,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

fn preset_u(label: &'static str, r: (i32, i32, u32, u32)) -> RoiPreset {
    RoiPreset { label, x: r.0, y: r.1, w: r.2 as i32, h: r.3 as i32 }
}

fn preset_xywh_i(label: &'static str, r: (i32, i32, i32, i32)) -> RoiPreset {
    RoiPreset { label, x: r.0, y: r.1, w: r.2, h: r.3 }
}

fn preset_bounds(label: &'static str, b: (i32, i32, i32, i32)) -> RoiPreset {
    RoiPreset { label, x: b.0, y: b.1, w: b.2 - b.0, h: b.3 - b.1 }
}

/// Build the single-source-of-truth ROI preset list directly from codebase constants & defaults.
pub fn list_roi_presets() -> Vec<RoiPreset> {
    let atk = crate::attack::AttackRoiConfig::default();
    let bb = crate::builderbase::roi::BuilderBaseRoiConfig::default();
    let upg = crate::auto_upgrade::roi::AutoUpgradeRoiConfig::default();
    let don = crate::donate::roi::DonateRoiConfig::default();
    let cap = crate::capital::roi::CapitalRoiConfig::default();
    let cg = crate::clan_games::ClanGamesRoiConfig::default();

    vec![
        RoiPreset { label: "full_screen", x: 0, y: 0, w: 1080, h: 760 },
        // Attack (Main Village)
        preset_bounds("attack.bar_region", atk.bar_region),
        preset_u("attack.enemy_gold", atk.enemy_gold),
        preset_u("attack.enemy_elixir", atk.enemy_elixir),
        preset_u("attack.enemy_dark", atk.enemy_dark),
        preset_u("attack.damage_pct", atk.damage_pct),
        preset_bounds("attack.army_req_btn", atk.army_overview_request_btn_search_rect),
        preset_u("attack.gain_gold", atk.gain_gold),
        preset_u("attack.gain_elixir", atk.gain_elixir),
        preset_u("attack.gain_dark", atk.gain_dark),
        preset_u("attack.win_bonus_gold", atk.win_bonus_gold),
        preset_u("attack.win_bonus_elixir", atk.win_bonus_elixir),
        preset_u("attack.win_bonus_dark", atk.win_bonus_dark),
        // Builder Base
        preset_bounds("bb.bar_region", bb.bb_bar_region),
        preset_u("bb.boat_main", bb.main_boat_search_rect),
        preset_u("bb.boat_builder", bb.builder_boat_search_rect),
        preset_u("bb.elixir_cart", bb.elixir_cart_search_rect),
        preset_u("bb.elixir_cart_collect", bb.elixir_cart_collect_rect),
        preset_u("bb.clock_tower", bb.clock_tower_search_rect),
        preset_u("bb.clock_tower_free", bb.clock_tower_free_rect),
        preset_u("bb.clock_tower_boost", bb.clock_tower_boost_rect),
        preset_u("bb.upgrade_btn", bb.upgrade_button_search_rect),
        preset_u("bb.gold_hud", bb.bb_gold_hud),
        preset_u("bb.elixir_hud", bb.bb_elixir_hud),
        preset_u("bb.gems_hud", bb.bb_gems_hud),
        preset_u("bb.builders_hud", bb.bb_builders_hud),
        preset_u("bb.star_bonus", bb.bb_star_bonus_rect),
        // Auto-Upgrade
        preset_bounds("upg.corner_search", upg.corner_search),
        preset_bounds("upg.drawer_list_bounds", upg.drawer_list_bounds),
        preset_u("upg.drawer_header_title", upg.drawer_header_title),
        preset_u("upg.drawer_gold_hud", upg.drawer_gold_hud),
        preset_u("upg.drawer_elixir_hud", upg.drawer_elixir_hud),
        preset_u("upg.drawer_dark_hud", upg.drawer_dark_hud),
        preset_u("upg.drawer_shiny_hud", upg.drawer_shiny_hud),
        preset_u("upg.drawer_glowy_hud", upg.drawer_glowy_hud),
        preset_u("upg.drawer_starry_hud", upg.drawer_starry_hud),
        preset_u("upg.wall_action_bar", upg.wall_action_bar_roi),
        preset_u("upg.wall_confirm", upg.wall_confirm_roi),
        preset_u("upg.wall_okay", upg.wall_okay_roi),
        preset_u("upg.research_potion_used", crate::auto_upgrade::actions::RESEARCH_POTION_USED_ROI),
        preset_u("upg.magic_items_potion", upg.magic_items_potion_region),
        // Trader & Village
        preset_u("trader.icon", crate::village::trader::TRADER_ICON_ROI_XYWH),
        preset_u("trader.window", crate::village::trader::TRADER_WINDOW_TEMPLATE_ROI),
        preset_u("trader.tabs", crate::village::trader::TRADER_TAB_ROI_XYWH),
        preset_u("trader.free_item", crate::village::trader::TRADER_FREE_ITEM_ROI_XYWH),
        preset_u("trader.raid_items", crate::village::trader::TRADER_RAID_ITEM_ROI_XYWH),
        preset_u("trader.medal_ocr", crate::village::trader::TRADER_MEDAL_OCR_ROI_XYWH),
        preset_u("trader.confirm_tap", crate::village::trader::TRADER_CONFIRM_TAP_ROI_XYWH),
        preset_u("village.treasury_btn", crate::village::treasury::TREASURY_BTN_ROI),
        preset_u("village.treasury_collect", crate::village::treasury::COLLECT_BTN_ROI),
        preset_u("village.obstacles_remove_btn", crate::village::obstacles::REMOVE_BTN_ROI_XYWH),
        preset_xywh_i("village.free_magic_box", crate::village::free_magic_items::FREE_MAGIC_BOX_ROI),
        preset_xywh_i("village.free_magic_confirm", crate::village::free_magic_items::CONFIRM_SCAN_ROI),
        preset_xywh_i("village.free_magic_sell", crate::village::free_magic_items::SELL_BTN_ROI),
        preset_xywh_i("village.free_magic_sell_okay", crate::village::free_magic_items::SELL_OKAY_ROI),
        preset_xywh_i("village.cc_gold_scan", crate::village::clan_capital::CC_GOLD_SCAN_ROI_XYWH),
        preset_u("village.forge_ocr", crate::village::clan_capital::FORGE_OCR_ROI_XYWH),
        preset_u("village.super_troop_barrel", crate::village::super_troop::SUPER_TROOP_BARREL_ROI_XYWH),
        preset_u("village.super_troop_list", crate::village::super_troop::SUPER_TROOP_LIST_ROI_XYWH),
        preset_u("village.army_overview_activate", crate::village::super_troop::ARMY_OVERVIEW_ACTIVATE_ROI_XYWH),
        preset_u("village.army_overview_pay", crate::village::super_troop::ARMY_OVERVIEW_PAY_SEARCH_ROI_XYWH),
        preset_xywh_i("village.daily_badge", crate::village::daily_bonus::DAILY_BADGE_ROI_XYWH),
        preset_xywh_i("village.daily_storage_full", crate::village::daily_bonus::DAILY_STORAGE_FULL_ROI_XYWH),
        preset_xywh_i("village.daily_sell", crate::village::daily_bonus::DAILY_SELL_ROI_XYWH),
        // Donate
        preset_bounds("donate.btn_search", don.donate_btn_search_rect),
        preset_bounds("donate.request_btn", don.request_btn_search_rect),
        preset_bounds("donate.send_request_btn", don.send_request_btn_rect),
        preset_bounds("donate.window_anchor", don.donate_window_anchor_rect),
        preset_bounds("donate.chat_scroll_up", don.chat_scroll_up_rect),
        preset_bounds("donate.chat_scroll_down", don.chat_scroll_down_rect),
        // Clan Capital
        preset_u("capital.airship", cap.airship_search_rect),
        preset_u("capital.cc_medal", cap.cc_medal_rect),
        preset_u("capital.raid_percent", cap.raid_percent_roi),
        preset_u("capital.remain_attack_ocr", cap.remain_attack_ocr_rect),
        preset_u("capital.report_gold", cap.report_gold_rect),
        preset_u("capital.report_medal", cap.report_medal_rect),
        preset_u("capital.report_trophy", cap.report_trophy_rect),
        preset_u("capital.start_raid", cap.start_raid_rect),
        preset_u("capital.builder_btn", cap.builder_btn_rect),
        preset_u("capital.builder_menu_gold", cap.builder_menu_gold_rect),
        preset_u("capital.upgrade_btn", cap.upgrade_btn_rect),
        preset_u("capital.contribute_btn", cap.upgrade_window_contribute_rect),
        // Clan Games
        preset_u("cg.caravan", cg.caravan_rect),
        preset_u("cg.score", cg.score_rect),
        preset_u("cg.time_remain", cg.time_remain_rect),
        preset_u("cg.board", cg.board_rect),
        preset_u("cg.row3", cg.row3_rect),
        preset_u("cg.active_slot1", cg.active_slot1_rect),
        preset_u("cg.trash_btn", cg.trash_btn_rect),
        preset_u("cg.challenge_progress", cg.challenge_progress_rect),
        preset_u("cg.start_btn", cg.start_btn_rect),
    ]
}
/// Named template group alias matching one or more relative prefixes under ssets/templates/.
#[derive(Debug, Clone, Copy)]
pub struct TemplateAlias {
    pub key: &'static str,
    pub prefixes: &'static [&'static str],
}

/// Curated aliases matching the actual `assets/templates/` directory layout.
pub const TEMPLATE_ALIASES: &[TemplateAlias] = &[
    TemplateAlias { key: "attackbar_main", prefixes: &["attack_bar/"] },
    TemplateAlias { key: "attackbar_main_normal", prefixes: &["attack_bar/normal/"] },
    TemplateAlias { key: "attackbar_main_event", prefixes: &["attack_bar/event/"] },
    TemplateAlias { key: "attackbar_bb", prefixes: &["attack_bar_bb/"] },
    TemplateAlias { key: "attackbar_capital", prefixes: &["capital/attack_bar/"] },
    TemplateAlias { key: "donate_all", prefixes: &["donate/"] },
    TemplateAlias {
        key: "donate_troops",
        prefixes: &["donate/troops/", "donate/sieges/", "donate/spells/", "donate/events/"],
    },
    TemplateAlias { key: "donate_requested", prefixes: &["donate/requested/"] },
    TemplateAlias { key: "donate_buttons", prefixes: &["donate/buttons/"] },
    TemplateAlias { key: "trader", prefixes: &["collect/trader/"] },
    TemplateAlias { key: "collect_all", prefixes: &["collect/"] },
    TemplateAlias { key: "treasury_cc", prefixes: &["collect/treasury/"] },
    TemplateAlias { key: "obstacles", prefixes: &["collect/obstacles/"] },
    TemplateAlias { key: "auto_upgrade", prefixes: &["auto_upgrade/"] },
    TemplateAlias { key: "builderbase", prefixes: &["builderbase/"] },
    TemplateAlias { key: "capital", prefixes: &["capital/"] },
    TemplateAlias { key: "clan_games_challenges", prefixes: &["clan_games/challenges/"] },
    TemplateAlias { key: "clan_games_ui", prefixes: &["clan_games/ui/"] },
    TemplateAlias { key: "daily_challenge", prefixes: &["daily_challenge/"] },
    TemplateAlias { key: "super_troop", prefixes: &["super_troop/"] },
    TemplateAlias { key: "smartfarm", prefixes: &["smartfarm/"] },
    TemplateAlias { key: "spells", prefixes: &["spells/"] },
    TemplateAlias { key: "screens", prefixes: &["screens/"] },
    TemplateAlias { key: "problem", prefixes: &["problem/"] },
    TemplateAlias { key: "townhall", prefixes: &["townhall/"] },
    TemplateAlias { key: "villagesize_stone", prefixes: &["villagesize/stone/"] },
    TemplateAlias { key: "villagesize_tree", prefixes: &["villagesize/tree/"] },
    TemplateAlias { key: "all_templates", prefixes: &[""] },
];

/// Filter a template list by alias key (empty/`all_templates` matches all) and optional substring filter.
pub fn filter_templates_by_alias(all: &[String], alias_key: &str, filter: &str) -> Vec<String> {
    let prefixes: &[&str] = TEMPLATE_ALIASES
        .iter()
        .find(|a| a.key == alias_key)
        .map(|a| a.prefixes)
        .unwrap_or(&[""]);
    let flt = filter.trim().to_ascii_lowercase();
    all.iter()
        .filter(|rel| {
            let in_group = prefixes
                .iter()
                .any(|p| p.is_empty() || rel.starts_with(p));
            in_group && (flt.is_empty() || rel.to_ascii_lowercase().contains(&flt))
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone)]
pub struct LabTemplateBatchRequest {
    pub group_key: String,
    pub filter: String,
    pub use_full_screen: bool,
    pub dynamic_roi: Option<LabDynamicRoi>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub min_conf: f32,
    pub find_all: bool,
    pub multi_scale: bool,
}
/// Dynamic ROI computed at capture time relative to a detected anchor template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabDynamicRoi {
    DonateTroops,
    DonateSpells,
}

impl LabDynamicRoi {
    pub fn key(self) -> &'static str {
        match self {
            Self::DonateTroops => "donate_donate_troops",
            Self::DonateSpells => "donate_donate_spells",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LabTemplateRequest {
    pub template_rel: String,
    pub use_full_screen: bool,
    pub dynamic_roi: Option<LabDynamicRoi>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub min_conf: f32,
    pub find_all: bool,
    pub multi_scale: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabColorMode {
    Point { x: i32, y: i32 },
    Box { x: i32, y: i32, w: i32, h: i32 },
}

#[derive(Debug, Clone)]
pub struct LabColorRequest {
    pub mode: LabColorMode,
    pub target_hex: String,
    pub tolerance: u8,
}

/// List all font subdirectories in `assets/ocr_symbols` (disk override + embedded).
pub fn list_ocr_fonts() -> Vec<String> {
    let dir = Path::new("assets").join("ocr_symbols");
    let mut fonts: Vec<String> = xbemod_vision::assets::list_subdirs(&dir)
        .unwrap_or_default()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    fonts.sort();
    fonts
}

/// List all template PNG files relative to `assets/templates` (forward slashes, sorted).
pub fn list_template_pngs() -> Vec<String> {
    let root = Path::new("assets").join("templates");
    let files = match xbemod_vision::assets::list_files_recursive(&root) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for path in files {
        let is_png = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("png"))
            .unwrap_or(false);
        if !is_png {
            continue;
        }
        if let Ok(rel) = path.strip_prefix(&root) {
            let s = rel.to_string_lossy().replace('\\', "/");
            if !s.is_empty() {
                out.push(s);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn debug_dir() -> PathBuf {
    let dir = xbemod_common::logs_path(LAB_DEBUG_SUBDIR);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn unique_ts() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|_| Duration::from_secs(0));
    format!("{}_{:03}", dur.as_secs(), dur.subsec_millis())
}

async fn grab_screen(bot: &mut crate::Bot) -> Result<Image> {
    if !bot.screenshot_path.as_os_str().is_empty() {
        bot.emulator.take_screenshot(&bot.screenshot_path).await?;
    }
    Ok(bot.capture.capture(None).await?)
}

fn clamp_roi(img_w: u32, img_h: u32, x: i32, y: i32, w: i32, h: i32) -> Result<(u32, u32, u32, u32)> {
    if w <= 0 || h <= 0 {
        anyhow::bail!("ROI width and height must be > 0 (got {}x{})", w, h);
    }
    if x >= img_w as i32 || y >= img_h as i32 {
        anyhow::bail!("ROI origin ({},{}) outside screen {}x{}", x, y, img_w, img_h);
    }
    let x0 = x.max(0) as u32;
    let y0 = y.max(0) as u32;
    let x1 = (x.saturating_add(w)).min(img_w as i32);
    let y1 = (y.saturating_add(h)).min(img_h as i32);
    if x1 <= x0 as i32 || y1 <= y0 as i32 {
        anyhow::bail!("ROI ({},{},{}x{}) collapses outside {}x{}", x, y, w, h, img_w, img_h);
    }
    Ok((x0, y0, (x1 - x0 as i32) as u32, (y1 - y0 as i32) as u32))
}

fn draw_crosshair(img: &mut Image, cx: i32, cy: i32, radius: i32, color: (u8, u8, u8, u8)) {
    crate::helpers::pixels::draw_line(img, (cx - radius, cy), (cx + radius, cy), color, 1);
    crate::helpers::pixels::draw_line(img, (cx, cy - radius), (cx, cy + radius), color, 1);
}

fn draw_label_bg(img: &mut Image, x: i32, y: i32, text: &str, fg: (u8, u8, u8, u8)) {
    let (tw, th) = crate::helpers::pixels::measure_text_5x7(text, 1);
    let ly = if y - th - 4 >= 0 { y - th - 4 } else { y + 2 };
    let lx = x.clamp(0, (img.width() as i32 - tw - 4).max(0));
    crate::helpers::pixels::draw_filled_rect_alpha(
        img,
        lx,
        ly,
        (tw + 4).max(1) as u32,
        (th + 4).max(1) as u32,
        (0, 0, 0, 190),
    );
    crate::helpers::pixels::draw_text_5x7(img, lx + 2, ly + 2, text, 1, fg);
}

/// Parse `#RRGGBB` or `RRGGBB` into `[R, G, B]`.
pub fn parse_hex_color(raw: &str) -> Result<[u8; 3]> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        anyhow::bail!("invalid hex color {:?} (expected #RRGGBB)", raw.trim());
    }
    let r = u8::from_str_radix(&s[0..2], 16)?;
    let g = u8::from_str_radix(&s[2..4], 16)?;
    let b = u8::from_str_radix(&s[4..6], 16)?;
    Ok([r, g, b])
}

/// HSV saturation percentage in `0.0..=100.0`.
pub fn rgb_saturation_pct(r: u8, g: u8, b: u8) -> f32 {
    let max_c = r.max(g).max(b) as f32;
    let min_c = r.min(g).min(b) as f32;
    if max_c <= 0.0 {
        0.0
    } else {
        ((max_c - min_c) / max_c) * 100.0
    }
}

/// Euclidean distance in RGB space.
pub fn rgb_distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    ((dr * dr + dg * dg + db * db) as f32).sqrt()
}

/// Top-N exact RGB colors in an image sorted by frequency descending.
pub fn top_dominant_colors(img: &Image, top_n: usize) -> Vec<([u8; 3], usize)> {
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for px in img.pixels() {
        *counts.entry([px[0], px[1], px[2]]).or_insert(0) += 1;
    }
    let mut entries: Vec<([u8; 3], usize)> = counts.into_iter().collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    entries.truncate(top_n);
    entries
}

/// 1. OCR Probe: run selected font or `ALL FONTS` on ROI `(x, y, w, h)`.
pub async fn lab_ocr_probe(bot: &mut crate::Bot, req: LabOcrRequest) -> Result<String> {
    let screen = grab_screen(bot).await?;
    let (rx, ry, rw, rh) = clamp_roi(screen.width(), screen.height(), req.x, req.y, req.w, req.h)?;
    let crop = image::imageops::crop_imm(&screen, rx, ry, rw, rh).to_image();

    let dir = debug_dir();
    let crop_path = dir.join("lab_ocr_crop.png");
    let overlay_path = dir.join("lab_ocr_overlay.png");
    crop.save(&crop_path)?;

    let mut overlay = screen.clone();
    crate::helpers::pixels::draw_rect(&mut overlay, rx as i32, ry as i32, rw, rh, COLOR_YELLOW, 2);

    let selected = req.font.trim();
    let is_all = selected.is_empty() || selected.eq_ignore_ascii_case(ALL_FONTS_LABEL);

    let (summary, label_text) = {
        let mut ocr = bot.auto_upgrade_ocr.borrow_mut();
        let prev_invert = ocr.invert;
        ocr.invert = req.invert;

        let res = if is_all {
            let mut font_names: Vec<String> = ocr.fonts.keys().cloned().collect();
            font_names.sort();
            if font_names.is_empty() {
                ocr.invert = prev_invert;
                anyhow::bail!("no OCR fonts loaded from assets/ocr_symbols");
            }
            let mut rows: Vec<(String, String, f32, usize)> = Vec::with_capacity(font_names.len());
            let mut err_count = 0usize;
            for name in &font_names {
                match ocr.recognize(&crop, name) {
                    Ok(r) => {
                        tracing::info!(
                            "VisionLab OCR [ALL] roi=({},{},{}x{}) invert={} font={} raw={:?} conf={:.3} chars={}",
                            rx, ry, rw, rh, req.invert, name, r.text, r.confidence, r.char_results.len()
                        );
                        rows.push((name.clone(), r.text, r.confidence, r.char_results.len()));
                    }
                    Err(e) => {
                        err_count += 1;
                        tracing::info!(
                            "VisionLab OCR [ALL] font={} err={}",
                            name, e
                        );
                    }
                }
            }
            rows.sort_by(|a, b| {
                let a_nonempty = !a.1.trim().is_empty();
                let b_nonempty = !b.1.trim().is_empty();
                b_nonempty
                    .cmp(&a_nonempty)
                    .then_with(|| b.2.total_cmp(&a.2))
                    .then_with(|| a.0.cmp(&b.0))
            });

            let ok_nonempty = rows.iter().filter(|r| !r.1.trim().is_empty()).count();
            let mut lines = Vec::new();
            lines.push(format!(
                "OCR ALL FONTS roi=({},{},{}x{}) invert={} | fonts={} nonempty={} err={}",
                rx, ry, rw, rh, req.invert, font_names.len(), ok_nonempty, err_count
            ));
            for (name, text, conf, ch) in &rows {
                lines.push(format!("  {:<22} conf={:.3} chars={:>2} raw={:?}", name, conf, ch, text));
            }
            lines.push(format!(
                "Saved: Logs/{}/lab_ocr_crop.png & lab_ocr_overlay.png",
                LAB_DEBUG_SUBDIR
            ));
            let top_lbl = rows
                .first()
                .map(|(n, t, c, _)| format!("{} {:.2} {}", n, c, t))
                .unwrap_or_else(|| "ALL: empty".to_string());
            (lines.join("\n"), top_lbl)
        } else {
            let r = ocr.recognize(&crop, selected)?;
            let chars_desc: Vec<String> = r
                .char_results
                .iter()
                .map(|c| format!("'{}':{:.2}({})", c.ch, c.confidence, c.template_name))
                .collect();
            tracing::info!(
                "VisionLab OCR roi=({},{},{}x{}) invert={} font={} raw={:?} conf={:.3} chars={} detail=[{}]",
                rx,
                ry,
                rw,
                rh,
                req.invert,
                selected,
                r.text,
                r.confidence,
                r.char_results.len(),
                chars_desc.join(", ")
            );
            let mut lines = vec![
                format!(
                    "OCR font={} roi=({},{},{}x{}) invert={}",
                    selected, rx, ry, rw, rh, req.invert
                ),
                format!(
                    "  raw={:?} | conf={:.3} | chars={}",
                    r.text,
                    r.confidence,
                    r.char_results.len()
                ),
            ];
            if !chars_desc.is_empty() {
                lines.push(format!("  detail: {}", chars_desc.join(" ")));
            }
            lines.push(format!(
                "Saved: Logs/{}/lab_ocr_crop.png & lab_ocr_overlay.png",
                LAB_DEBUG_SUBDIR
            ));
            (lines.join("\n"), format!("{} {:.2} {}", selected, r.confidence, r.text))
        };

        ocr.invert = prev_invert;
        res
    };

    let short_lbl: String = label_text.chars().take(48).collect();
    draw_label_bg(&mut overlay, rx as i32, ry as i32, &short_lbl, COLOR_YELLOW);
    overlay.save(&overlay_path)?;
    Ok(summary)
}

fn resolve_dynamic_roi(
    bot: &crate::Bot,
    screen: &Image,
    overlay: &mut Image,
    kind: LabDynamicRoi,
) -> Result<(u32, u32, u32, u32, String)> {
    let donate_roi = crate::donate::roi::DonateRoiConfig::default();
    let (ax0, ay0, ax1, ay1) = donate_roi.donate_window_anchor_rect;
    crate::helpers::pixels::draw_rect(
        overlay,
        ax0,
        ay0,
        (ax1 - ax0).max(0) as u32,
        (ay1 - ay0).max(0) as u32,
        COLOR_CYAN,
        1,
    );

    let anchor_path = Path::new("assets/templates/donate/buttons/donate_window_anchor.png");
    let anchor_tmpl = Template::load(anchor_path)?.with_scales(vec![1.0]);
    let anchor_conf = bot.config.advanced.template_confidence;
    let matcher = TemplateMatcher {
        min_confidence: anchor_conf,
        scales: vec![1.0],
        ..Default::default()
    };

    let Some(anchor_hit) = matcher.find_best_region(screen, &anchor_tmpl, donate_roi.donate_window_anchor_rect) else {
        let probe = TemplateMatcher {
            min_confidence: 0.0,
            scales: vec![1.0],
            ..Default::default()
        };
        let near = match probe.find_best_region(screen, &anchor_tmpl, donate_roi.donate_window_anchor_rect) {
            Some(b) => {
                crate::helpers::pixels::draw_rect(overlay, b.x, b.y, b.w, b.h, COLOR_RED, 2);
                format!("best={:.3}@({},{})", b.confidence, b.x, b.y)
            }
            None => "best=NONE".to_string(),
        };
        let _ = overlay.save(debug_dir().join("lab_template_overlay.png"));
        anyhow::bail!(
            "{}: donate_window_anchor.png not found in {:?} (min_conf={:.2}, {}) | overlay: Logs/{}/lab_template_overlay.png",
            kind.key(),
            donate_roi.donate_window_anchor_rect,
            anchor_conf,
            near,
            LAB_DEBUG_SUBDIR
        );
    };

    crate::helpers::pixels::draw_rect(
        overlay,
        anchor_hit.x,
        anchor_hit.y,
        anchor_hit.w,
        anchor_hit.h,
        COLOR_MAGENTA,
        2,
    );

    let offset = match kind {
        LabDynamicRoi::DonateTroops => bot.screen_cfg.donate_troop_offset_rect,
        LabDynamicRoi::DonateSpells => bot.screen_cfg.donate_spell_offset_rect,
    };
    let (sw, sh) = (screen.width() as i32, screen.height() as i32);
    let Some((rx, ry, rw, rh)) =
        crate::donate::resolve_relative_rect((anchor_hit.x, anchor_hit.y), offset, sw, sh)
    else {
        let _ = overlay.save(debug_dir().join("lab_template_overlay.png"));
        anyhow::bail!(
            "{}: resolved ROI is empty/uncalibrated for anchor=({},{}) offset={:?}",
            kind.key(),
            anchor_hit.x,
            anchor_hit.y,
            offset
        );
    };

    let note = format!(
        "dyn={} anchor=({},{}) a_conf={:.3}",
        kind.key(),
        anchor_hit.x,
        anchor_hit.y,
        anchor_hit.confidence
    );
    Ok((rx.max(0) as u32, ry.max(0) as u32, rw, rh, note))
}

/// 2. Template Probe: match a template PNG inside ROI or full screen.
pub async fn lab_template_probe(bot: &mut crate::Bot, req: LabTemplateRequest) -> Result<String> {
    let rel = req.template_rel.trim().replace('\\', "/");
    if rel.is_empty() {
        anyhow::bail!("template path is empty — pick a template PNG first");
    }
    if rel.contains("..") {
        anyhow::bail!("invalid template path {:?}", rel);
    }

    let tmpl_path = Path::new("assets").join("templates").join(&rel);
    let min_conf = req.min_conf.clamp(0.0, 1.0);
    let scales = if req.multi_scale {
        vec![0.8, 0.9, 1.0, 1.1, 1.2]
    } else {
        vec![1.0]
    };
    let tmpl = Template::load(&tmpl_path)?
        .with_name(rel.clone())
        .with_scales(scales.clone());

    let screen = grab_screen(bot).await?;
    let mut overlay = screen.clone();
    let (rx, ry, rw, rh, dyn_note) = if let Some(kind) = req.dynamic_roi {
        let (dx, dy, dw, dh, note) = resolve_dynamic_roi(bot, &screen, &mut overlay, kind)?;
        (dx, dy, dw, dh, format!(" | {}", note))
    } else if req.use_full_screen {
        (0, 0, screen.width(), screen.height(), String::new())
    } else {
        let (cx, cy, cw, ch) = clamp_roi(screen.width(), screen.height(), req.x, req.y, req.w, req.h)?;
        (cx, cy, cw, ch, String::new())
    };
    let region_bounds = (rx as i32, ry as i32, (rx + rw) as i32, (ry + rh) as i32);

    let matcher = TemplateMatcher {
        min_confidence: min_conf,
        scales: scales.clone(),
        ..Default::default()
    };

    let matches: Vec<Match> = if req.multi_scale {
        let sub = image::imageops::crop_imm(&screen, rx, ry, rw, rh).to_image();
        let mut found = if req.find_all {
            matcher.find_all(&sub, &tmpl)
        } else {
            matcher.find_best(&sub, &tmpl).into_iter().collect()
        };
        for m in &mut found {
            m.x += rx as i32;
            m.y += ry as i32;
        }
        found
    } else {
        let Some(cache) = TemplateMatcher::prepare_region_cache(&screen, region_bounds) else {
            anyhow::bail!("failed to prepare region cache for ({},{},{}x{})", rx, ry, rw, rh);
        };
        if req.find_all {
            matcher.find_all_region_cached_nms(&cache, &tmpl)
        } else {
            matcher.find_best_region_cached(&cache, &tmpl).into_iter().collect()
        }
    };

    let near_miss = if matches.is_empty() {
        let probe_matcher = TemplateMatcher {
            min_confidence: 0.0,
            scales: scales.clone(),
            ..Default::default()
        };
        if req.multi_scale {
            let sub = image::imageops::crop_imm(&screen, rx, ry, rw, rh).to_image();
            probe_matcher.find_best(&sub, &tmpl).map(|mut m| {
                m.x += rx as i32;
                m.y += ry as i32;
                m
            })
        } else {
            TemplateMatcher::prepare_region_cache(&screen, region_bounds)
                .and_then(|c| probe_matcher.find_best_region_cached(&c, &tmpl))
        }
    } else {
        None
    };

    crate::helpers::pixels::draw_rect(&mut overlay, rx as i32, ry as i32, rw, rh, COLOR_YELLOW, 2);

    let mode_lbl = if req.find_all { "all" } else { "best" };
    let mut lines = Vec::new();
    lines.push(format!(
        "Template {} ({}x{}) mode={} ms={} min_conf={:.3} roi=({},{},{}x{}){} | hits={}",
        rel,
        tmpl.image.width(),
        tmpl.image.height(),
        mode_lbl,
        req.multi_scale,
        min_conf,
        rx,
        ry,
        rw,
        rh,
        dyn_note,
        matches.len()
    ));

    if matches.is_empty() {
        if let Some(ref nm) = near_miss {
            let (cx, cy) = nm.center();
            crate::helpers::pixels::draw_rect(&mut overlay, nm.x, nm.y, nm.w, nm.h, COLOR_RED, 2);
            draw_crosshair(&mut overlay, cx, cy, 6, COLOR_RED);
            draw_label_bg(
                &mut overlay,
                nm.x,
                nm.y,
                &format!("MISS {:.3} s={:.2}", nm.confidence, nm.scale),
                COLOR_RED,
            );
            lines.push(format!(
                "  no hit >= {:.3} | near_miss=({},{}) center=({},{}) {}x{} conf={:.3} scale={:.2}",
                min_conf, nm.x, nm.y, cx, cy, nm.w, nm.h, nm.confidence, nm.scale
            ));
            tracing::info!(
                "VisionLab Template MISS tmpl={} roi=({},{},{}x{}) ms={} min_conf={:.3} near_miss=({},{}) center=({},{}) conf={:.3} scale={:.2}",
                rel, rx, ry, rw, rh, req.multi_scale, min_conf, nm.x, nm.y, cx, cy, nm.confidence, nm.scale
            );
        } else {
            lines.push(format!("  no hit >= {:.3} (template larger than ROI?)", min_conf));
            tracing::info!(
                "VisionLab Template MISS tmpl={} roi=({},{},{}x{}) ms={} min_conf={:.3} near_miss=none",
                rel, rx, ry, rw, rh, req.multi_scale, min_conf
            );
        }
    } else {
        for (i, m) in matches.iter().enumerate() {
            let (cx, cy) = m.center();
            crate::helpers::pixels::draw_rect(&mut overlay, m.x, m.y, m.w, m.h, COLOR_GREEN, 2);
            draw_crosshair(&mut overlay, cx, cy, 6, COLOR_CYAN);
            draw_label_bg(
                &mut overlay,
                m.x,
                m.y,
                &format!("#{} {:.3}", i + 1, m.confidence),
                COLOR_GREEN,
            );
            tracing::info!(
                "VisionLab Template HIT #{} tmpl={} xy=({},{}) center=({},{}) {}x{} conf={:.3} scale={:.2}",
                i + 1, rel, m.x, m.y, cx, cy, m.w, m.h, m.confidence, m.scale
            );
            if i < 12 {
                lines.push(format!(
                    "  #{:<2} xy=({},{}) center=({},{}) {}x{} conf={:.3} scale={:.2}",
                    i + 1, m.x, m.y, cx, cy, m.w, m.h, m.confidence, m.scale
                ));
            }
        }
        if matches.len() > 12 {
            lines.push(format!("  ... ({} more logged in tracing)", matches.len() - 12));
        }
    }

    let overlay_path = debug_dir().join("lab_template_overlay.png");
    overlay.save(&overlay_path)?;
    lines.push(format!("Saved: Logs/{}/lab_template_overlay.png", LAB_DEBUG_SUBDIR));
    Ok(lines.join("\n"))
}

/// 2b. Template Group Probe: scan every template matching an alias + optional filter.
pub async fn lab_template_group_probe(
    bot: &mut crate::Bot,
    req: LabTemplateBatchRequest,
) -> Result<String> {
    let all = list_template_pngs();
    let targets = filter_templates_by_alias(&all, &req.group_key, &req.filter);
    if targets.is_empty() {
        anyhow::bail!(
            "no templates match group={:?} filter={:?}",
            req.group_key,
            req.filter.trim()
        );
    }

    let min_conf = req.min_conf.clamp(0.0, 1.0);
    let scales = if req.multi_scale {
        vec![0.8, 0.9, 1.0, 1.1, 1.2]
    } else {
        vec![1.0]
    };
    let screen = grab_screen(bot).await?;
    let mut overlay = screen.clone();
    let (rx, ry, rw, rh, dyn_note) = if let Some(kind) = req.dynamic_roi {
        let (dx, dy, dw, dh, note) = resolve_dynamic_roi(bot, &screen, &mut overlay, kind)?;
        (dx, dy, dw, dh, format!(" | {}", note))
    } else if req.use_full_screen {
        (0, 0, screen.width(), screen.height(), String::new())
    } else {
        let (cx, cy, cw, ch) = clamp_roi(screen.width(), screen.height(), req.x, req.y, req.w, req.h)?;
        (cx, cy, cw, ch, String::new())
    };
    let region_bounds = (rx as i32, ry as i32, (rx + rw) as i32, (ry + rh) as i32);

    let matcher = TemplateMatcher {
        min_confidence: min_conf,
        scales: scales.clone(),
        ..Default::default()
    };

    let sub_img = if req.multi_scale {
        Some(image::imageops::crop_imm(&screen, rx, ry, rw, rh).to_image())
    } else {
        None
    };
    let region_cache = if req.multi_scale {
        None
    } else {
        Some(
            TemplateMatcher::prepare_region_cache(&screen, region_bounds)
                .ok_or_else(|| anyhow::anyhow!("failed to prepare region cache for ({},{},{}x{})", rx, ry, rw, rh))?,
        )
    };

    let root = Path::new("assets").join("templates");
    let mut hits: Vec<(String, Match)> = Vec::new();
    let mut load_err = 0usize;
    let mut loaded_tmpls: Vec<(String, Template)> = Vec::with_capacity(targets.len());

    for rel in &targets {
        let tmpl = match Template::load(&root.join(rel)) {
            Ok(t) => t.with_name(rel.clone()).with_scales(scales.clone()),
            Err(e) => {
                load_err += 1;
                tracing::info!("VisionLab Group skip tmpl={} err={}", rel, e);
                continue;
            }
        };

        let found: Vec<Match> = if let Some(ref sub) = sub_img {
            let mut f = if req.find_all {
                matcher.find_all(sub, &tmpl)
            } else {
                matcher.find_best(sub, &tmpl).into_iter().collect()
            };
            for m in &mut f {
                m.x += rx as i32;
                m.y += ry as i32;
            }
            f
        } else if let Some(ref cache) = region_cache {
            if req.find_all {
                matcher.find_all_region_cached_nms(cache, &tmpl)
            } else {
                matcher.find_best_region_cached(cache, &tmpl).into_iter().collect()
            }
        } else {
            Vec::new()
        };

        for m in found {
            hits.push((rel.clone(), m));
        }
        if targets.len() <= 160 {
            loaded_tmpls.push((rel.clone(), tmpl));
        }
    }

    hits.sort_by(|a, b| b.1.confidence.total_cmp(&a.1.confidence).then_with(|| a.0.cmp(&b.0)));

    crate::helpers::pixels::draw_rect(&mut overlay, rx as i32, ry as i32, rw, rh, COLOR_YELLOW, 2);

    let mode_lbl = if req.find_all { "all" } else { "best" };
    let mut lines = Vec::new();
    lines.push(format!(
        "Group {} filter={:?} scanned={} err={} mode={} ms={} min_conf={:.3} roi=({},{},{}x{}){} | hits={}",
        req.group_key,
        req.filter.trim(),
        targets.len(),
        load_err,
        mode_lbl,
        req.multi_scale,
        min_conf,
        rx,
        ry,
        rw,
        rh,
        dyn_note,
        hits.len()
    ));

    if hits.is_empty() {
        if !loaded_tmpls.is_empty() {
            let probe_matcher = TemplateMatcher {
                min_confidence: 0.0,
                scales: scales.clone(),
                ..Default::default()
            };
            let mut near: Vec<(String, Match)> = Vec::new();
            for (rel, tmpl) in &loaded_tmpls {
                let best = if let Some(ref sub) = sub_img {
                    probe_matcher.find_best(sub, tmpl).map(|mut m| {
                        m.x += rx as i32;
                        m.y += ry as i32;
                        m
                    })
                } else if let Some(ref cache) = region_cache {
                    probe_matcher.find_best_region_cached(cache, tmpl)
                } else {
                    None
                };
                if let Some(m) = best {
                    near.push((rel.clone(), m));
                }
            }
            near.sort_by(|a, b| b.1.confidence.total_cmp(&a.1.confidence));
            for (i, (rel, nm)) in near.iter().take(5).enumerate() {
                let (cx, cy) = nm.center();
                let short = rel.rsplit('/').next().unwrap_or(rel).trim_end_matches(".png");
                if i == 0 {
                    crate::helpers::pixels::draw_rect(&mut overlay, nm.x, nm.y, nm.w, nm.h, COLOR_RED, 2);
                    draw_crosshair(&mut overlay, cx, cy, 6, COLOR_RED);
                    draw_label_bg(&mut overlay, nm.x, nm.y, &format!("MISS {} {:.3}", short, nm.confidence), COLOR_RED);
                }
                lines.push(format!(
                    "  near#{} {} conf={:.3} xy=({},{}) center=({},{})",
                    i + 1, rel, nm.confidence, nm.x, nm.y, cx, cy
                ));
                tracing::info!(
                    "VisionLab Group MISS near#{} group={} tmpl={} conf={:.3} xy=({},{}) center=({},{})",
                    i + 1, req.group_key, rel, nm.confidence, nm.x, nm.y, cx, cy
                );
            }
        } else {
            lines.push(format!(
                "  no hits >= {:.3} (narrow group/filter <= 160 to probe top-5 near-miss)",
                min_conf
            ));
            tracing::info!(
                "VisionLab Group MISS group={} filter={:?} scanned={} min_conf={:.3}",
                req.group_key, req.filter.trim(), targets.len(), min_conf
            );
        }
    } else {
        for (i, (rel, m)) in hits.iter().enumerate() {
            let (cx, cy) = m.center();
            let short = rel.rsplit('/').next().unwrap_or(rel).trim_end_matches(".png");
            crate::helpers::pixels::draw_rect(&mut overlay, m.x, m.y, m.w, m.h, COLOR_GREEN, 2);
            draw_crosshair(&mut overlay, cx, cy, 5, COLOR_CYAN);
            draw_label_bg(&mut overlay, m.x, m.y, &format!("{} {:.2}", short, m.confidence), COLOR_GREEN);
            tracing::info!(
                "VisionLab Group HIT #{} group={} tmpl={} xy=({},{}) center=({},{}) {}x{} conf={:.3} scale={:.2}",
                i + 1, req.group_key, rel, m.x, m.y, cx, cy, m.w, m.h, m.confidence, m.scale
            );
            if i < 25 {
                lines.push(format!(
                    "  #{:<2} conf={:.3} xy=({},{}) c=({},{}) s={:.2} {}",
                    i + 1, m.confidence, m.x, m.y, cx, cy, m.scale, rel
                ));
            }
        }
        if hits.len() > 25 {
            lines.push(format!("  ... ({} more logged in tracing)", hits.len() - 25));
        }
    }

    let overlay_path = debug_dir().join("lab_template_overlay.png");
    overlay.save(&overlay_path)?;
    lines.push(format!("Saved: Logs/{}/lab_template_overlay.png", LAB_DEBUG_SUBDIR));
    Ok(lines.join("\n"))
}

/// 3. Pixel & Color Probe: inspect a single point or a box ROI.
pub async fn lab_color_probe(bot: &mut crate::Bot, req: LabColorRequest) -> Result<String> {
    let target = if req.target_hex.trim().is_empty() {
        None
    } else {
        Some(parse_hex_color(&req.target_hex)?)
    };

    let screen = grab_screen(bot).await?;
    let mut overlay = screen.clone();
    let dir = debug_dir();

    match req.mode {
        LabColorMode::Point { x, y } => {
            if x < 0 || y < 0 || (x as u32) >= screen.width() || (y as u32) >= screen.height() {
                anyhow::bail!(
                    "point ({},{}) out of bounds {}x{}",
                    x, y, screen.width(), screen.height()
                );
            }
            let px = ColorAnalyzer::new()
                .pixel_color(&screen, x as u32, y as u32)
                .ok_or_else(|| anyhow::anyhow!("failed to read pixel ({},{})", x, y))?;
            let rgb = [px[0], px[1], px[2]];
            let sat = rgb_saturation_pct(rgb[0], rgb[1], rgb[2]);

            draw_crosshair(&mut overlay, x, y, 10, COLOR_CYAN);
            let hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
            let mut lines = vec![format!(
                "Pixel ({},{}) = {} rgb=({},{},{}) sat={:.1}%",
                x, y, hex, rgb[0], rgb[1], rgb[2], sat
            )];
            let mut lbl = format!("{} s{:.0}%", hex, sat);

            if let Some(t) = target {
                let dist = rgb_distance(rgb, t);
                let ok = dist <= req.tolerance as f32;
                lines.push(format!(
                    "  target=#{:02X}{:02X}{:02X} tol={} dist={:.2} -> {}",
                    t[0], t[1], t[2], req.tolerance, dist, if ok { "MATCH" } else { "NO" }
                ));
                lbl = format!("{} d={:.1} {}", hex, dist, if ok { "OK" } else { "NO" });
            }

            tracing::info!("VisionLab Color Point: {}", lines.join(" | "));
            draw_label_bg(&mut overlay, x + 8, y, &lbl, COLOR_CYAN);
            overlay.save(dir.join("lab_color_overlay.png"))?;
            lines.push(format!("Saved: Logs/{}/lab_color_overlay.png", LAB_DEBUG_SUBDIR));
            Ok(lines.join("\n"))
        }
        LabColorMode::Box { x, y, w, h } => {
            let (rx, ry, rw, rh) = clamp_roi(screen.width(), screen.height(), x, y, w, h)?;
            let crop = image::imageops::crop_imm(&screen, rx, ry, rw, rh).to_image();
            crop.save(dir.join("lab_color_crop.png"))?;
            crate::helpers::pixels::draw_rect(&mut overlay, rx as i32, ry as i32, rw, rh, COLOR_YELLOW, 2);

            let total = (rw as usize) * (rh as usize);
            let mut lines = vec![format!(
                "Color Box roi=({},{},{}x{}) total_px={}",
                rx, ry, rw, rh, total
            )];

            if let Some(t) = target {
                let tol_sq = (req.tolerance as i32) * (req.tolerance as i32);
                let mut matched = 0usize;
                for px in crop.pixels() {
                    let dr = px[0] as i32 - t[0] as i32;
                    let dg = px[1] as i32 - t[1] as i32;
                    let db = px[2] as i32 - t[2] as i32;
                    if dr * dr + dg * dg + db * db <= tol_sq {
                        matched += 1;
                    }
                }
                let pct = if total > 0 { (matched as f64 / total as f64) * 100.0 } else { 0.0 };
                let msg = format!(
                    "  target=#{:02X}{:02X}{:02X} tol={} | matched={}/{} ({:.2}%)",
                    t[0], t[1], t[2], req.tolerance, matched, total, pct
                );
                lines.push(msg.clone());
                draw_label_bg(
                    &mut overlay,
                    rx as i32,
                    ry as i32,
                    &format!("#{:02X}{:02X}{:02X} {:.1}%", t[0], t[1], t[2], pct),
                    COLOR_YELLOW,
                );
                tracing::info!("VisionLab Color Box: {} | {}", lines[0], msg.trim());
            } else {
                let top = top_dominant_colors(&crop, 5);
                for (idx, (rgb, cnt)) in top.iter().enumerate() {
                    let pct = if total > 0 { (*cnt as f64 / total as f64) * 100.0 } else { 0.0 };
                    let sat = rgb_saturation_pct(rgb[0], rgb[1], rgb[2]);
                    lines.push(format!(
                        "  #{} #{:02X}{:02X}{:02X} rgb=({},{},{}) sat={:.1}% px={} ({:.2}%)",
                        idx + 1, rgb[0], rgb[1], rgb[2], rgb[0], rgb[1], rgb[2], sat, cnt, pct
                    ));
                }
                if let Some((rgb, cnt)) = top.first() {
                    let pct = if total > 0 { (*cnt as f64 / total as f64) * 100.0 } else { 0.0 };
                    draw_label_bg(
                        &mut overlay,
                        rx as i32,
                        ry as i32,
                        &format!("top #{:02X}{:02X}{:02X} {:.1}%", rgb[0], rgb[1], rgb[2], pct),
                        COLOR_YELLOW,
                    );
                }
                tracing::info!("VisionLab Color Box Top5: {}", lines.join(" | "));
            }

            overlay.save(dir.join("lab_color_overlay.png"))?;
            lines.push(format!(
                "Saved: Logs/{}/lab_color_crop.png & lab_color_overlay.png",
                LAB_DEBUG_SUBDIR
            ));
            Ok(lines.join("\n"))
        }
    }
}

/// 4a. Save full screenshot to `Logs/vision_debug/screen_<ts>.png`.
pub async fn lab_save_screenshot(bot: &mut crate::Bot) -> Result<String> {
    let screen = grab_screen(bot).await?;
    let name = format!("screen_{}.png", unique_ts());
    let out = debug_dir().join(&name);
    screen.save(&out)?;
    tracing::info!(
        "VisionLab Screenshot saved: {} ({}x{})",
        out.display(),
        screen.width(),
        screen.height()
    );
    Ok(format!(
        "Saved full screen: Logs/{}/{} ({}x{})",
        LAB_DEBUG_SUBDIR,
        name,
        screen.width(),
        screen.height()
    ))
}

/// 4b. Save ROI crop to `Logs/vision_debug/crop_<x>_<y>_<w>_<h>_<ts>.png`.
pub async fn lab_save_crop(bot: &mut crate::Bot, x: i32, y: i32, w: i32, h: i32) -> Result<String> {
    let screen = grab_screen(bot).await?;
    let (rx, ry, rw, rh) = clamp_roi(screen.width(), screen.height(), x, y, w, h)?;
    let crop = image::imageops::crop_imm(&screen, rx, ry, rw, rh).to_image();

    let dir = debug_dir();
    let name = format!("crop_{}_{}_{}_{}_{}.png", rx, ry, rw, rh, unique_ts());
    let out = dir.join(&name);
    crop.save(&out)?;

    let mut overlay = screen.clone();
    crate::helpers::pixels::draw_rect(&mut overlay, rx as i32, ry as i32, rw, rh, COLOR_YELLOW, 2);
    draw_label_bg(&mut overlay, rx as i32, ry as i32, &format!("{}x{}", rw, rh), COLOR_YELLOW);
    overlay.save(dir.join("lab_crop_overlay.png"))?;

    tracing::info!(
        "VisionLab Crop saved: {} roi=({},{},{}x{})",
        out.display(), rx, ry, rw, rh
    );
    Ok(format!(
        "Saved crop: Logs/{}/{} ({}x{}) | overlay: lab_crop_overlay.png",
        LAB_DEBUG_SUBDIR, name, rw, rh
    ))
}

/// 5a. Tap `(x, y)` repeated `times` with `delay_ms` spacing.
pub async fn lab_tap(
    bot: &mut crate::Bot,
    x: i32,
    y: i32,
    times: i32,
    delay_ms: u64,
) -> Result<String> {
    let cx = x.clamp(0, 1079);
    let cy = y.clamp(0, 759);
    let cnt = times.clamp(1, 200) as usize;
    let dly = delay_ms.clamp(0, 5000);
    tracing::info!("VisionLab Tap: ({},{}) times={} delay_ms={}", cx, cy, cnt, dly);
    for i in 0..cnt {
        bot.emulator.tap(cx, cy).await?;
        if i + 1 < cnt && dly > 0 {
            crate::control::sleep_control(Duration::from_millis(dly)).await?;
        }
    }
    Ok(format!("Tap OK: ({},{}) x{} delay={}ms", cx, cy, cnt, dly))
}

/// 5b. Swipe `(x1, y1) -> (x2, y2)` over `duration_ms`.
pub async fn lab_swipe(
    bot: &mut crate::Bot,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u32,
) -> Result<String> {
    let sx1 = x1.clamp(0, 1079);
    let sy1 = y1.clamp(0, 759);
    let sx2 = x2.clamp(0, 1079);
    let sy2 = y2.clamp(0, 759);
    let ms = duration_ms.clamp(1, 10000);
    tracing::info!("VisionLab Swipe: ({},{})->({},{}) {}ms", sx1, sy1, sx2, sy2, ms);
    bot.emulator.swipe(sx1, sy1, sx2, sy2, ms).await?;
    Ok(format!("Swipe OK: ({},{})->({},{}) {}ms", sx1, sy1, sx2, sy2, ms))
}

/// 5c. Safe ClickAway helper.
pub async fn lab_click_away(bot: &mut crate::Bot) -> Result<String> {
    tracing::info!("VisionLab ClickAway");
    crate::helpers::click::click_away(bot.emulator.as_ref()).await?;
    Ok("ClickAway OK".to_string())
}

/// 5d. Android Back key (KEYCODE_BACK = 4).
pub async fn lab_back(bot: &mut crate::Bot) -> Result<String> {
    tracing::info!("VisionLab Back (key 4)");
    bot.emulator.key_event(4).await?;
    Ok("Back OK (KEYCODE_BACK=4)".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn parse_hex_accepts_with_or_without_hash() {
        assert_eq!(parse_hex_color("#9CCF1B").unwrap(), [0x9C, 0xCF, 0x1B]);
        assert_eq!(parse_hex_color("eb1115").unwrap(), [0xEB, 0x11, 0x15]);
        assert!(parse_hex_color("#12345").is_err());
        assert!(parse_hex_color("#ZZZZZZ").is_err());
    }

    #[test]
    fn clamp_roi_validates_and_clamps() {
        assert_eq!(clamp_roi(1080, 760, 10, 20, 100, 50).unwrap(), (10, 20, 100, 50));
        assert_eq!(clamp_roi(1080, 760, 1000, 700, 200, 200).unwrap(), (1000, 700, 80, 60));
        assert!(clamp_roi(1080, 760, 10, 20, 0, 50).is_err());
        assert!(clamp_roi(1080, 760, 1080, 0, 10, 10).is_err());
    }

    #[test]
    fn saturation_and_top_colors() {
        assert_eq!(rgb_saturation_pct(0, 0, 0), 0.0);
        assert_eq!(rgb_saturation_pct(255, 255, 255), 0.0);
        assert!((rgb_saturation_pct(255, 0, 0) - 100.0).abs() < 0.01);

        let mut img = ImageBuffer::from_pixel(4, 1, Rgba([10, 20, 30, 255]));
        img.put_pixel(3, 0, Rgba([200, 100, 50, 255]));
        let top = top_dominant_colors(&img, 5);
        assert_eq!(top[0], ([10, 20, 30], 3));
        assert_eq!(top[1], ([200, 100, 50], 1));
    }

    #[test]
    fn alias_filter_matches_expected_prefixes() {
        let sample = vec![
            "attack_bar/normal/troop/barb.png".to_string(),
            "attack_bar/event/troop/lavaloon.png".to_string(),
            "attack_bar_bb/cannon.png".to_string(),
            "collect/trader/starry.png".to_string(),
            "donate/troops/wizard.png".to_string(),
        ];
        assert_eq!(filter_templates_by_alias(&sample, "attackbar_main", "").len(), 2);
        assert_eq!(filter_templates_by_alias(&sample, "attackbar_bb", ""), vec!["attack_bar_bb/cannon.png"]);
        assert_eq!(filter_templates_by_alias(&sample, "attackbar_main", "lava"), vec!["attack_bar/event/troop/lavaloon.png"]);
        assert_eq!(filter_templates_by_alias(&sample, "all_templates", "").len(), 5);
    }

    #[test]
    fn roi_presets_are_valid_and_in_bounds() {
        let presets = list_roi_presets();
        assert!(presets.len() >= 40);
        for p in presets {
            assert!(p.w > 0 && p.h > 0, "preset {} invalid size {}x{}", p.label, p.w, p.h);
            assert!(
                p.x >= 0 && p.y >= 0 && p.x + p.w <= 1080 && p.y + p.h <= 760,
                "preset {} out of bounds ({},{},{}x{})",
                p.label, p.x, p.y, p.w, p.h
            );
        }
    }
}