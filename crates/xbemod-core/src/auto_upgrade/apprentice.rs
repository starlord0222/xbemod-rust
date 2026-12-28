//! Builder Apprentice & Lab Assistant handling (shared Helper Hut flow).

use crate::auto_upgrade::assets::AutoUpgradeAssets;
use crate::auto_upgrade::models::AutoUpgradeConfig;
use crate::auto_upgrade::roi::AutoUpgradeRoiConfig;
use crate::helpers::click::{click_away, tap, tap_rect_random, wait_ms};
use crate::helpers::image_search::{match_in_rect, rect_bounds};
use crate::helpers::pixels::{check_pixel, grab_screen, wait_for_pixel};
use anyhow::Result;
use std::path::Path;
use xbemod_emulator::EmulatorControl;
use xbemod_vision::ScreenCapture;

/// Compute horizontal "Available" search bounds `(x0, y0, x1, y1)` anchored to the left of
/// the matched helper face icon so a lower row (e.g., Goblin Builder/Researcher) is never matched.
pub fn available_roi_left_of_icon(
    icon_x: i32,
    icon_y: i32,
    icon_h: u32,
    fallback_roi: (i32, i32, u32, u32),
) -> (i32, i32, i32, i32) {
    let cy = icon_y + (icon_h as i32) / 2;
    let x0 = (icon_x - 95).max(fallback_roi.0.min(520));
    let x1 = icon_x + 8;
    let half_h = ((icon_h as i32) / 2 + 8).clamp(16, 22);
    (x0, cy - half_h, x1, cy + half_h)
}

/// Flow bersama untuk mengaktifkan Builder Apprentice (tab Buildings) atau Lab Assistant (tab Laboratory).
async fn check_helper_assign(
    label: &str,
    badge_tpl: Option<&xbemod_vision::Template>,
    badge_rel: &str,
    emulator: &dyn EmulatorControl,
    capture: &mut dyn ScreenCapture,
    screenshot_path: &Path,
    assets: &AutoUpgradeAssets,
    roi: &AutoUpgradeRoiConfig,
    config: &AutoUpgradeConfig,
) -> Result<bool> {
    // 1. Cek bar progress hijau (#83CC38, tol 20)
    let screen = grab_screen(emulator, capture, screenshot_path).await?;
    let (px, py, _, _) = roi.apprentice_progress;
    if !check_pixel(&screen, (px, py), roi.apprentice_green, 20) {
        if px >= 0 && py >= 0 && (px as u32) < screen.width() && (py as u32) < screen.height() {
            let p = screen.get_pixel(px as u32, py as u32);
            tracing::info!(
                "{} progress ({}, {}) bukan hijau #83CC38, terbaca #{:02X}{:02X}{:02X}",
                label, px, py, p.0[0], p.0[1], p.0[2]
            );
        }
        return Ok(false);
    }

    // 2. Helper Hut hanya tersedia di TH >= 9
    if config.town_hall_level < 9 {
        return Ok(false);
    }

    tracing::info!("Checking {}", label);

    // 3. Cek ikon badge helper di Builder Menu
    let Some(icon_tpl) = badge_tpl else {
        tracing::warn!(
            "{}: {}/{} belum dimuat",
            label,
            assets.base.display(),
            badge_rel
        );
        return Ok(false);
    };
    let Some(icon_match) = match_in_rect(
        &screen,
        icon_tpl,
        rect_bounds(roi.apprentice_icon_region),
        0.80,
    ) else {
        if let Some(hint) = match_in_rect(
            &screen,
            icon_tpl,
            (0, 0, screen.width() as i32, screen.height() as i32),
            0.50,
        ) {
            tracing::info!(
                "{} tidak di {:?}, tapi ditemukan di ({}, {}, w={}, h={}) conf={:.2}",
                label,
                roi.apprentice_icon_region,
                hint.x,
                hint.y,
                hint.w,
                hint.h,
                hint.confidence
            );
        } else {
            tracing::info!(
                "{} not Available (tidak ketemu di {:?} maupun layar penuh)",
                label,
                roi.apprentice_icon_region
            );
        }
        return Ok(false);
    };

    // 4. Cek indikator "Available" sejajar ke kiri dari icon_match (agar tidak nyasar ke baris Goblin)
    let click_target = if let Some(avail_tpl) = &assets.apprentice_available {
        let avail_bounds = available_roi_left_of_icon(
            icon_match.x,
            icon_match.y,
            icon_match.h,
            roi.apprentice_available_region,
        );
        let Some(avail_match) = match_in_rect(&screen, avail_tpl, avail_bounds, 0.70) else {
            if let Some(hint) = match_in_rect(
                &screen,
                avail_tpl,
                rect_bounds(roi.apprentice_available_region),
                0.70,
            ) {
                tracing::info!(
                    "{} icon@({},{}) tidak Available di strip baris {:?} (ada Available di baris lain @({},{}) conf={:.2}, skip)",
                    label,
                    icon_match.x,
                    icon_match.y,
                    avail_bounds,
                    hint.x,
                    hint.y,
                    hint.confidence
                );
            } else {
                tracing::info!(
                    "{} not Available di strip baris {:?} (icon@({},{}))",
                    label,
                    avail_bounds,
                    icon_match.x,
                    icon_match.y
                );
            }
            return Ok(false);
        };
        (
            avail_match.x + avail_match.w as i32 / 2,
            avail_match.y + avail_match.h as i32 / 2,
        )
    } else {
        (
            icon_match.x + icon_match.w as i32 / 2,
            icon_match.y + icon_match.h as i32 / 2,
        )
    };

    tracing::info!("{} Available, tap ({}, {})", label, click_target.0, click_target.1);
    tap(emulator, click_target.0, click_target.1).await?;
    wait_ms(500).await;

    // 5. Tunggu window Helper Hut terbuka (#E82125 tombol X, tol 10, timeout 2s)
    let Some(helper_screen) = wait_for_pixel(
        emulator,
        capture,
        screenshot_path,
        roi.apprentice_window_pixel,
        roi.apprentice_window_color,
        10,
        2000,
    )
    .await?
    else {
        let s = grab_screen(emulator, capture, screenshot_path).await?;
        let dbg_hut = xbemod_common::logs_path("debug_helper_hut.png");
                if let Some(parent) = dbg_hut.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = s.save(&dbg_hut);
        let (wx, wy) = roi.apprentice_window_pixel;
        let p = s.get_pixel(wx as u32, wy as u32);
        tracing::warn!(
            "{} window tidak muncul di ({}, {}), terbaca #{:02X}{:02X}{:02X} (cek Logs/debug_helper_hut.png di folder profile)",
            label, wx, wy, p.0[0], p.0[1], p.0[2]
        );
        return Ok(false);
    };

    // 6. Cari & klik tombol Assign di Helper Hut
    if let Some(assign_tpl) = &assets.apprentice_assign {
        if let Some(m) = match_in_rect(
            &helper_screen,
            assign_tpl,
            rect_bounds(roi.apprentice_assign_region),
            0.80,
        ) {
            tap_rect_random(emulator, (m.x, m.y, m.w, m.h)).await?;
        } else {
            tracing::debug!("Tombol Assign {} tidak ditemukan di Helper Hut", label);
            return Ok(false);
        }
    } else {
        tracing::warn!("dialogs/apprentice_assign.png belum dimuat, fallback tap tengah region");
        tap_rect_random(emulator, roi.apprentice_assign_region).await?;
    }
    wait_ms(500).await;

    // 7. Tunggu tombol Confirm hijau muncul (#8BD43A, tol 10, timeout 2s)
    if wait_for_pixel(
        emulator,
        capture,
        screenshot_path,
        roi.apprentice_confirm_pixel,
        roi.apprentice_confirm_green,
        10,
        2000,
    )
    .await?
    .is_none()
    {
        tracing::warn!("Popup konfirmasi {} tidak muncul", label);
        return Ok(false);
    }

    // 8. Klik Keep Assign -> Confirm -> ClickAway
    tap(emulator, roi.keep_assign_pos.0, roi.keep_assign_pos.1).await?;
    wait_ms(500).await;

    tap_rect_random(emulator, roi.apprentice_confirm_btn).await?;
    wait_ms(1000).await;

    click_away(emulator).await?;
    wait_ms(1000).await;

    tracing::info!("SpeedUp Upgrade, activating {}", label);
    Ok(true)
}

/// Cek & aktifkan Builder Apprentice di tab Buildings.
pub async fn check_builder_apprentice(
    emulator: &dyn EmulatorControl,
    capture: &mut dyn ScreenCapture,
    screenshot_path: &Path,
    assets: &AutoUpgradeAssets,
    roi: &AutoUpgradeRoiConfig,
    config: &AutoUpgradeConfig,
) -> Result<()> {
    let _ = check_helper_assign(
        "BuilderApprentice",
        assets.apprentice_badge.as_ref(),
        "dialogs/apprentice_badge.png",
        emulator,
        capture,
        screenshot_path,
        assets,
        roi,
        config,
    )
    .await?;
    Ok(())
}

/// Cek & aktifkan Lab Assistant di tab Laboratory (saat ada riset aktif).
pub async fn check_lab_assistant(
    emulator: &dyn EmulatorControl,
    capture: &mut dyn ScreenCapture,
    screenshot_path: &Path,
    assets: &AutoUpgradeAssets,
    roi: &AutoUpgradeRoiConfig,
    config: &AutoUpgradeConfig,
) -> Result<bool> {
    check_helper_assign(
        "LabAssistant",
        assets.lab_assistant_badge.as_ref(),
        "dialogs/lab_assistant_badge.png",
        emulator,
        capture,
        screenshot_path,
        assets,
        roi,
        config,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::available_roi_left_of_icon;

    #[test]
    fn available_roi_anchors_to_icon_row_and_excludes_goblin() {
        let fallback = (550, 240, 100, 100);
        // Lab Assistant 25x25 around (612, 250) -> row cy=262
        let (x0, y0, x1, y1) = available_roi_left_of_icon(612, 250, 25, fallback);
        assert!((x0..=x1).contains(&588));
        assert!((y0..=y1).contains(&266));
        assert!(!(y0..=y1).contains(&308));

        // Builder Apprentice 15x15 around (617, 255) -> row cy=262
        let (bx0, by0, bx1, by1) = available_roi_left_of_icon(617, 255, 15, fallback);
        assert!((bx0..=bx1).contains(&588));
        assert!((by0..=by1).contains(&266));
        assert!(!(by0..=by1).contains(&308));
    }
}