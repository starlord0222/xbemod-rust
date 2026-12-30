//! Shared attack deployment geometry, BattleCardChoice dismissal, hero ability timing,
//! and 2-pass leftover troop sweep across attack strategies (SmartFarm, CSV, etc.).

use crate::attack::models::{AttackBar, UnitKind};
use crate::bot::Bot;
use crate::control::{check_control, sleep_control};
use crate::helpers::click::{rand_range, tap};
use crate::screen::{
    capture_screen, detect_screen_in_context, dismiss_screen_step_with_image,
    ScreenContext, ScreenStep,
};
use anyhow::Result;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use xbemod_vision::{ColorAnalyzer, Image};

/// Four quadrants of the village diamond.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side4 {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Side4 {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "TL",
            Self::TopRight => "TR",
            Self::BottomLeft => "BL",
            Self::BottomRight => "BR",
        }
    }

    pub fn all() -> [Self; 4] {
        [
            Self::TopLeft,
            Self::TopRight,
            Self::BottomLeft,
            Self::BottomRight,
        ]
    }

    /// Two adjacent flank sides flanking `self` (e.g. TR -> [TL, BR]).
    pub fn adjacent_flanks(self) -> [Self; 2] {
        match self {
            Self::TopLeft => [Self::BottomLeft, Self::TopRight],
            Self::TopRight => [Self::TopLeft, Self::BottomRight],
            Self::BottomLeft => [Self::TopLeft, Self::BottomRight],
            Self::BottomRight => [Self::BottomLeft, Self::TopRight],
        }
    }
}

/// Compute the outer deploy edge `(start, end)` for `side` from a 1080x760 village `diamond`
/// `(left, right, top, bottom)` pushed outward by `outward_px` and clamped to `bounds`.
pub fn edge_from_diamond(
    diamond: (i32, i32, i32, i32),
    side: Side4,
    outward_px: i32,
    bounds: (i32, i32, i32, i32),
) -> ((i32, i32), (i32, i32)) {
    let (left, right, top, bottom) = diamond;
    let mid_x = (left + right) / 2;
    let mid_y = (top + bottom) / 2;

    let (raw_s, raw_e) = match side {
        Side4::TopLeft => ((left - outward_px, mid_y - outward_px / 2), (mid_x - outward_px / 2, top - outward_px)),
        Side4::TopRight => ((mid_x + outward_px / 2, top - outward_px), (right + outward_px, mid_y - outward_px / 2)),
        Side4::BottomLeft => ((left - outward_px, mid_y + outward_px / 2), (mid_x - outward_px / 2, bottom + outward_px)),
        Side4::BottomRight => ((right + outward_px, mid_y + outward_px / 2), (mid_x + outward_px / 2, bottom + outward_px)),
    };

    let (min_x, max_x, min_y, max_y) = (bounds.0 as f32, bounds.1 as f32, bounds.2 as f32, bounds.3 as f32);
    let (x0, y0) = (raw_s.0 as f32, raw_s.1 as f32);
    let (dx, dy) = (raw_e.0 as f32 - x0, raw_e.1 as f32 - y0);
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    let mut clipped = true;
    for (p, q) in [(-dx, x0 - min_x), (dx, max_x - x0), (-dy, y0 - min_y), (dy, max_y - y0)] {
        if p.abs() < 1e-6 {
            if q < 0.0 { clipped = false; break; }
        } else {
            let r = q / p;
            if p < 0.0 { if r > t1 { clipped = false; break; } if r > t0 { t0 = r; } }
            else { if r < t0 { clipped = false; break; } if r < t1 { t1 = r; } }
        }
    }
    let clamp_pt = |(x, y): (i32, i32)| (x.clamp(bounds.0, bounds.1), y.clamp(bounds.2, bounds.3));
    if !clipped {
        return (clamp_pt(raw_s), clamp_pt(raw_e));
    }
    (
        clamp_pt(((x0 + t0 * dx).round() as i32, (y0 + t0 * dy).round() as i32)),
        clamp_pt(((x0 + t1 * dx).round() as i32, (y0 + t1 * dy).round() as i32)),
    )
}

/// Deploy-safe edge point interpolation: avoids dumping low-count waves (tanks / wall breakers)
/// on extreme corner vertices by using midpoint cells (`<= 4`) or an inset span (`>= 5`).
pub(crate) fn interpolate_deploy_points(start: (i32, i32), end: (i32, i32), count: usize) -> Vec<(i32, i32)> {
    if count == 0 { return Vec::new(); }
    if count == 1 { return vec![((start.0 + end.0) / 2, (start.1 + end.1) / 2)]; }
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let t = if count <= 4 {
            (i as f32 + 0.5) / count as f32
        } else {
            0.06 + 0.88 * (i as f32 / (count - 1) as f32)
        };
        let x = (start.0 as f32 + (end.0 - start.0) as f32 * t).round() as i32;
        let y = (start.1 as f32 + (end.1 - start.1) as f32 * t).round() as i32;
        pts.push((x, y));
    }
    pts
}

/// Trim the `avoid_pt` corner end of `(start, end)` by `trim_frac` (e.g. `0.35`) when a funnel
/// hero already cleared that corner, so main troops do not split behind the funnel.
pub fn trim_edge_away_from_point(
    start: (i32, i32),
    end: (i32, i32),
    avoid_pt: (i32, i32),
    trim_frac: f32,
) -> ((i32, i32), (i32, i32)) {
    let f = trim_frac.clamp(0.0, 0.45);
    let d2_s = (start.0 - avoid_pt.0) * (start.0 - avoid_pt.0)
        + (start.1 - avoid_pt.1) * (start.1 - avoid_pt.1);
    let d2_e = (end.0 - avoid_pt.0) * (end.0 - avoid_pt.0)
        + (end.1 - avoid_pt.1) * (end.1 - avoid_pt.1);
    if d2_s <= d2_e {
        let ns = (
            (start.0 as f32 + (end.0 - start.0) as f32 * f).round() as i32,
            (start.1 as f32 + (end.1 - start.1) as f32 * f).round() as i32,
        );
        (ns, end)
    } else {
        let ne = (
            (end.0 as f32 + (start.0 - end.0) as f32 * f).round() as i32,
            (end.1 as f32 + (start.1 - end.1) as f32 * f).round() as i32,
        );
        (start, ne)
    }
}

/// Project `target` onto the outer deploy edge `(start, end)`, clamped to `[0.15, 0.85]`
/// along the segment so cleanup heroes drop on the safe green border behind surviving troops.
pub fn project_point_onto_edge(
    start: (i32, i32),
    end: (i32, i32),
    target: (i32, i32),
) -> (i32, i32) {
    let vx = (end.0 - start.0) as f32;
    let vy = (end.1 - start.1) as f32;
    let len2 = vx * vx + vy * vy;
    if len2 <= 1.0 {
        return start;
    }
    let wx = (target.0 - start.0) as f32;
    let wy = (target.1 - start.1) as f32;
    let t = ((wx * vx + wy * vy) / len2).clamp(0.15, 0.85);
    (
        (start.0 as f32 + vx * t).round() as i32,
        (start.1 as f32 + vy * t).round() as i32,
    )
}

#[derive(Debug, Clone)]
pub(crate) struct DroppedHero {
    pub name: String,
    pub tap_x: i32,
    pub tap_y: i32,
    pub dropped_at: Instant,
    pub activated: bool,
}

pub(crate) async fn activate_due_hero_abilities(
    bot: &Bot,
    dropped_heroes: &mut [DroppedHero],
    phase: &str,
) -> bool {
    let mut any = false;
    for hero in dropped_heroes {
        let hero_delay = Duration::from_secs(
            bot.config.attack.hero_delays.delay_for(&hero.name, bot.config.attack.hero_ability_delay_secs),
        );
        if !hero.activated && hero.dropped_at.elapsed() >= hero_delay {
            tracing::info!(
                "{}: activating Hero {} ability ({}s since deploy)",
                phase,
                hero.name,
                hero.dropped_at.elapsed().as_secs()
            );
            let _ = tap(&*bot.emulator, hero.tap_x, hero.tap_y).await;
            hero.activated = true;
            any = true;
        }
    }
    any
}

static LAST_CARD_DISMISSED_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn record_battle_card_dismissed() {
    let lock = LAST_CARD_DISMISSED_AT.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(Instant::now());
    }
}

pub(crate) fn take_recent_battle_card_dismissal(max_age: Duration) -> Option<Instant> {
    let lock = LAST_CARD_DISMISSED_AT.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        if let Some(ts) = guard.take() {
            if ts.elapsed() <= max_age {
                return Some(ts);
            }
        }
    }
    None
}

pub(crate) fn is_battle_card_victory_variant(
    analyzer: &ColorAnalyzer,
    img: &Image,
    cfg: &crate::screen::CoCScreenConfig,
) -> bool {
    let mut any = false;
    for p in &cfg.battle_card_choice_victory {
        if !p.is_calibrated() {
            continue;
        }
        any = true;
        if !analyzer.color_at(img, p.x, p.y, p.color, cfg.tolerance) {
            return false;
        }
    }
    any
}

fn battle_card_choice_calibrated(cfg: &crate::screen::CoCScreenConfig) -> bool {
    cfg.battle_card_choice.iter().any(|p| p.is_calibrated())
        || cfg
            .battle_card_choice_victory
            .iter()
            .any(|p| p.is_calibrated())
}

async fn wait_battle_card_auto_timeout(bot: &mut Bot, max_wait: Duration) -> Result<bool> {
    let analyzer = ColorAnalyzer::new();
    let start = Instant::now();
    tracing::info!(
        "BattleCardChoice: waiting for CoC auto-timeout (max {}s)...",
        max_wait.as_secs()
    );
    while start.elapsed() < max_wait {
        check_control().await?;
        sleep_control(Duration::from_millis(500)).await?;
        let img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        if detect_screen_in_context(&analyzer, &img, &bot.screen_cfg, ScreenContext::Attack)
            != ScreenStep::BattleCardChoice
        {
            tracing::info!(
                "BattleCardChoice finished after waiting {:.1}s",
                start.elapsed().as_secs_f32()
            );
            return Ok(true);
        }
    }
    tracing::warn!(
        "BattleCardChoice still visible after timeout {}s; continuing monitor",
        max_wait.as_secs()
    );
    Ok(false)
}

pub(crate) async fn dismiss_battle_card_from_image(bot: &mut Bot, img: &Image) -> Result<bool> {
    if !battle_card_choice_calibrated(&bot.screen_cfg) {
        return Ok(false);
    }
    let analyzer = ColorAnalyzer::new();
    if detect_screen_in_context(&analyzer, img, &bot.screen_cfg, ScreenContext::Attack)
        != ScreenStep::BattleCardChoice
    {
        return Ok(false);
    }

    tracing::info!(
        "BattleCardChoice: popup detected, waiting 2.4s for entry animation then picking card..."
    );
    sleep_control(Duration::from_millis(2400)).await?;

    let settled = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path)
        .await
        .unwrap_or_else(|_| img.clone());
    if detect_screen_in_context(&analyzer, &settled, &bot.screen_cfg, ScreenContext::Attack)
        != ScreenStep::BattleCardChoice
    {
        return Ok(true);
    }

    let victory_variant = is_battle_card_victory_variant(&analyzer, &settled, &bot.screen_cfg);
    let mut acted = dismiss_screen_step_with_image(
        &*bot.emulator,
        ScreenStep::BattleCardChoice,
        Some(&settled),
        &bot.screen_cfg,
    )
    .await?;
    if !acted {
        let closed = wait_battle_card_auto_timeout(bot, Duration::from_secs(35)).await?;
        if closed && !victory_variant {
            record_battle_card_dismissed();
        }
        return Ok(closed);
    }

    for attempt in 1u8..=3u8 {
        sleep_control(Duration::from_millis(700)).await?;
        let verify_img =
            capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        if detect_screen_in_context(&analyzer, &verify_img, &bot.screen_cfg, ScreenContext::Attack)
            != ScreenStep::BattleCardChoice
        {
            if !victory_variant {
                record_battle_card_dismissed();
            }
            return Ok(true);
        }
        tracing::info!(
            "BattleCardChoice: still visible after tap (#{}), retrying in 900ms...",
            attempt
        );
        sleep_control(Duration::from_millis(900)).await?;
        acted = dismiss_screen_step_with_image(
            &*bot.emulator,
            ScreenStep::BattleCardChoice,
            Some(&verify_img),
            &bot.screen_cfg,
        )
        .await?;
        if !acted {
            let closed = wait_battle_card_auto_timeout(bot, Duration::from_secs(35)).await?;
            if closed && !victory_variant {
                record_battle_card_dismissed();
            }
            return Ok(closed);
        }
    }

    let closed = wait_battle_card_auto_timeout(bot, Duration::from_secs(35)).await?;
    if closed && !victory_variant {
        record_battle_card_dismissed();
    }
    Ok(closed)
}

pub(crate) async fn dismiss_battle_card_if_present(bot: &mut Bot) -> Result<bool> {
    if !battle_card_choice_calibrated(&bot.screen_cfg) {
        return Ok(false);
    }
    let img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
    dismiss_battle_card_from_image(bot, &img).await
}

pub(crate) async fn deploy_slot_at_points(
    bot: &mut Bot,
    slot_name: &str,
    slot_tap: (i32, i32),
    pts: &[(i32, i32)],
    total_amount: u32,
    last_card_check: &mut Instant,
) -> Result<u32> {
    if total_amount == 0 || pts.is_empty() {
        return Ok(0);
    }
    check_control().await?;
    bot.emulator.tap(slot_tap.0, slot_tap.1).await?;
    sleep_control(Duration::from_millis(180)).await?;

    let mut remaining = total_amount;
    let mut deployed = 0u32;
    let drop_n = pts.len();
    let base_taps = (total_amount as usize) / drop_n;
    let extra_taps = (total_amount as usize) % drop_n;

    for (pt_idx, &(px, py)) in pts.iter().enumerate() {
        let taps_here = (base_taps + usize::from(pt_idx < extra_taps)).max(usize::from(drop_n == 1));
        for _ in 0..taps_here {
            if remaining == 0 {
                break;
            }
            check_control().await?;
            let jx = (px + rand_range(-1, 1)).clamp(
                bot.attack_roi.deploy_bounds.0,
                bot.attack_roi.deploy_bounds.1,
            );
            let jy = (py + rand_range(-1, 1)).clamp(
                bot.attack_roi.deploy_bounds.2,
                bot.attack_roi.deploy_bounds.3,
            );
            if last_card_check.elapsed() >= Duration::from_millis(1500) {
                if dismiss_battle_card_if_present(bot).await? {
                    check_control().await?;
                    bot.emulator.tap(slot_tap.0, slot_tap.1).await?;
                    sleep_control(Duration::from_millis(180)).await?;
                }
                *last_card_check = Instant::now();
            }
            tracing::debug!(
                "  -> {} select ({},{}) -> tap ({},{})",
                slot_name,
                slot_tap.0,
                slot_tap.1,
                jx,
                jy
            );
            bot.emulator.tap(jx, jy).await?;
            remaining -= 1;
            deployed += 1;
            sleep_control(Duration::from_millis(65)).await?;
        }
    }
    Ok(deployed)
}

pub(crate) async fn deploy_slot_along_diamond(
    bot: &mut Bot,
    slot_name: &str,
    slot_tap: (i32, i32),
    amount: u32,
    diamond: (i32, i32, i32, i32),
    sides: &[Side4],
    max_points_per_edge: usize,
    funnel_avoid: Option<(Side4, (i32, i32))>,
    last_card_check: &mut Instant,
    mut dropped_heroes: Option<&mut [DroppedHero]>,
) -> Result<u32> {
    let mut last_hero_check = Instant::now();
    if amount == 0 || sides.is_empty() {
        return Ok(0);
    }

    if last_card_check.elapsed() >= Duration::from_millis(1500) {
        let _ = dismiss_battle_card_if_present(bot).await?;
        *last_card_check = Instant::now();
    }

    check_control().await?;
    bot.emulator.tap(slot_tap.0, slot_tap.1).await?;
    sleep_control(Duration::from_millis(180)).await?;

    let mut remaining = amount;
    let mut deployed = 0u32;

    for (edge_idx, &side) in sides.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        let edges_left = sides.len() - edge_idx;
        let edge_quota = ((remaining as usize) + edges_left - 1) / edges_left;
        let (raw_start, raw_end) = edge_from_diamond(
            diamond,
            side,
            1,
            bot.attack_roi.deploy_bounds,
        );
        let (start, end) = match funnel_avoid {
            Some((avoid_side, avoid_pt)) if avoid_side == side => {
                trim_edge_away_from_point(raw_start, raw_end, avoid_pt, 0.35)
            }
            _ => (raw_start, raw_end),
        };
        let drop_n = edge_quota.min(max_points_per_edge.max(1)).max(1);
        let tap_delay_ms = if amount >= 20 { 38 } else { 65 };
        tracing::debug!("Deploy: edge {} {:?} -> {:?} (pts={})", side.as_str(), start, end, drop_n);
        let pts = interpolate_deploy_points(start, end, drop_n);
        let base_taps = edge_quota / drop_n;
        let extra_taps = edge_quota % drop_n;

        for (pt_idx, (px, py)) in pts.into_iter().enumerate() {
            let taps_here = base_taps + usize::from(pt_idx < extra_taps);
            for _ in 0..taps_here {
                if remaining == 0 {
                    break;
                }
                check_control().await?;
                let jx = (px + rand_range(-1, 1)).clamp(
                    bot.attack_roi.deploy_bounds.0,
                    bot.attack_roi.deploy_bounds.1,
                );
                let jy = (py + rand_range(-1, 1)).clamp(
                    bot.attack_roi.deploy_bounds.2,
                    bot.attack_roi.deploy_bounds.3,
                );
                tracing::debug!("  -> {} select ({},{}) -> tap {} ({},{})", slot_name, slot_tap.0, slot_tap.1, side.as_str(), jx, jy);
                if last_card_check.elapsed() >= Duration::from_millis(1500) {
                    if dismiss_battle_card_if_present(bot).await? {
                        check_control().await?;
                        bot.emulator.tap(slot_tap.0, slot_tap.1).await?;
                        sleep_control(Duration::from_millis(180)).await?;
                    }
                    *last_card_check = Instant::now();
                }
                if let Some(heroes) = dropped_heroes.as_deref_mut() {
                    if last_hero_check.elapsed() >= Duration::from_millis(600) {
                        last_hero_check = Instant::now();
                        if activate_due_hero_abilities(bot, heroes, "Attack Deploy").await {
                            check_control().await?;
                            bot.emulator.tap(slot_tap.0, slot_tap.1).await?;
                            sleep_control(Duration::from_millis(160)).await?;
                        }
                    }
                }
                bot.emulator.tap(jx, jy).await?;
                remaining -= 1;
                deployed += 1;
                sleep_control(Duration::from_millis(tap_delay_ms)).await?;
            }
        }
    }

    if remaining > 0 {
        let (start, end) = edge_from_diamond(
            diamond,
            sides[0],
            1,
            bot.attack_roi.deploy_bounds,
        );
        let mid = ((start.0 + end.0) / 2, (start.1 + end.1) / 2);
        for _ in 0..remaining {
            check_control().await?;
            tracing::debug!("  -> {} select ({},{}) -> tap {} ({},{})", slot_name, slot_tap.0, slot_tap.1, sides[0].as_str(), mid.0, mid.1);
            bot.emulator.tap(mid.0, mid.1).await?;
            deployed += 1;
            sleep_control(Duration::from_millis(55)).await?;
        }
    }

    Ok(deployed)
}

/// Shared 2-pass leftover troop sweep using `refresh_remaining_bar_with_troop_rescan`:
/// - Pass 1: drops remaining troops along `primary_side`
/// - Pass 2: re-reads bar and drops any stragglers on safe left/right corner endpoints of `primary_side`
pub(crate) async fn sweep_leftover_troops(
    bot: &mut Bot,
    bar: &mut AttackBar,
    diamond: (i32, i32, i32, i32),
    primary_side: Side4,
    funnel_avoid: Option<(Side4, (i32, i32))>,
    last_card_check: &mut Instant,
) -> Result<u32> {
    let mut total = 0u32;
    let primary = [primary_side];

    for pass in 1u8..=2u8 {
        sleep_control(Duration::from_millis(if pass == 1 { 800 } else { 500 })).await?;
        let mut img =
            capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        if dismiss_battle_card_from_image(bot, &img).await? {
            img = capture_screen(&*bot.emulator, &mut *bot.capture, &bot.screenshot_path).await?;
        }

        {
            let ocr = bot.auto_upgrade_ocr.borrow();
            crate::attack::bar::refresh_remaining_bar_with_troop_rescan(&img, bar, &ocr, &bot.attack_roi, true);
        }

        let leftover_indices: Vec<usize> = bar
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.kind == UnitKind::Troop && s.amount > 0)
            .map(|(i, _)| i)
            .collect();
        if leftover_indices.is_empty() {
            break;
        }

        if pass == 1 {
            for idx in leftover_indices {
                let (tap_pos, qty, name) = {
                    let s = &bar.slots[idx];
                    ((s.tap_x, s.tap_y), s.amount, s.name.clone())
                };
                tracing::info!("Leftover sweep pass #1: {} x{} on side {}", name, qty, primary_side.as_str());
                let n = deploy_slot_along_diamond(
                    bot,
                    &name,
                    tap_pos,
                    qty,
                    diamond,
                    &primary,
                    4,
                    funnel_avoid,
                    last_card_check,
                    None,
                )
                .await?;
                bar.slots[idx].amount = bar.slots[idx].amount.saturating_sub(n);
                total += n;
                sleep_control(Duration::from_millis(120)).await?;
            }
        } else {
            let safe_outward = (bot.attack_roi.tile_px / 2).max(4);
            let (p_left, p_right) = edge_from_diamond(
                diamond,
                primary_side,
                safe_outward,
                bot.attack_roi.deploy_bounds,
            );
            let safe_corners = [p_left, p_right];
            for idx in leftover_indices {
                let (tap_pos, qty, name) = {
                    let s = &bar.slots[idx];
                    ((s.tap_x, s.tap_y), s.amount, s.name.clone())
                };
                tracing::info!(
                    "Leftover sweep pass #2: {} x{} to safe corner {} ({:?}, {:?})",
                    name,
                    qty,
                    primary_side.as_str(),
                    p_left,
                    p_right
                );
                let n = deploy_slot_at_points(
                    bot,
                    &name,
                    tap_pos,
                    &safe_corners,
                    qty,
                    last_card_check,
                )
                .await?;
                bar.slots[idx].amount = bar.slots[idx].amount.saturating_sub(n);
                total += n;
                sleep_control(Duration::from_millis(120)).await?;
            }
        }
    }

    Ok(total)
}