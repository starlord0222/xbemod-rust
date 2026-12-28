//! General Vision Lab UI panel body for the Vision Tester tab.

use egui::RichText;
use xbemod_core::vision_lab::{
    filter_templates_by_alias, list_ocr_fonts, list_roi_presets, list_template_pngs,
    LabColorMode, LabColorRequest, LabDynamicRoi, LabOcrRequest, LabTemplateBatchRequest,
    LabTemplateRequest, RoiPreset, ALL_FONTS_LABEL, TEMPLATE_ALIASES,
};

use crate::theme::{BG_CARD, BORDER_SUBTLE, TEXT_MUTED, TEXT_SECONDARY};
use crate::widgets;

use egui_phosphor::regular as icons;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabTab {
    Ocr,
    Template,
    Color,
    Capture,
    Input,
}

#[derive(Debug, Clone)]
pub enum LabAction {
    OcrProbe(LabOcrRequest),
    TemplateProbe(LabTemplateRequest),
    TemplateGroupProbe(LabTemplateBatchRequest),
    ColorProbe(LabColorRequest),
    SaveScreenshot,
    SaveCrop { x: i32, y: i32, w: i32, h: i32 },
    Tap { x: i32, y: i32, times: i32, delay_ms: u64 },
    Swipe { x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: u32 },
    ClickAway,
    Back,
    OpenDebugDir,
}

pub struct VisionLabState {
    pub active_tab: LabTab,
    pub status: String,
    pub roi_preset_label: String,
    pub cached_roi_presets: Option<Vec<RoiPreset>>,

    // OCR Probe
    pub ocr_x: i32,
    pub ocr_y: i32,
    pub ocr_w: i32,
    pub ocr_h: i32,
    pub ocr_font: String,
    pub ocr_invert: bool,
    pub cached_fonts: Option<Vec<String>>,

    // Template Probe
    pub tmpl_full_screen: bool,
    pub tmpl_dynamic_roi: Option<LabDynamicRoi>,
    pub tmpl_x: i32,
    pub tmpl_y: i32,
    pub tmpl_w: i32,
    pub tmpl_h: i32,
    pub tmpl_min_conf: f32,
    pub tmpl_find_all: bool,
    pub tmpl_multi_scale: bool,
    pub tmpl_group: String,
    pub tmpl_filter: String,
    pub tmpl_selected: String,
    pub cached_templates: Option<Vec<String>>,

    // Color Probe
    pub color_is_box: bool,
    pub color_x: i32,
    pub color_y: i32,
    pub color_w: i32,
    pub color_h: i32,
    pub color_target_hex: String,
    pub color_tolerance: u8,

    // Crop & Capture
    pub crop_x: i32,
    pub crop_y: i32,
    pub crop_w: i32,
    pub crop_h: i32,

    // Tap / Swipe
    pub tap_x: i32,
    pub tap_y: i32,
    pub tap_times: i32,
    pub tap_delay_ms: u64,
    pub swipe_x1: i32,
    pub swipe_y1: i32,
    pub swipe_x2: i32,
    pub swipe_y2: i32,
    pub swipe_ms: u32,
}

impl Default for VisionLabState {
    fn default() -> Self {
        Self {
            active_tab: LabTab::Ocr,
            status: String::new(),
            roi_preset_label: String::new(),
            cached_roi_presets: None,
            ocr_x: 75,
            ocr_y: 669,
            ocr_w: 90,
            ocr_h: 20,
            ocr_font: ALL_FONTS_LABEL.to_string(),
            ocr_invert: false,
            cached_fonts: None,
            tmpl_full_screen: true,
            tmpl_dynamic_roi: None,
            tmpl_x: 0,
            tmpl_y: 0,
            tmpl_w: 1080,
            tmpl_h: 760,
            tmpl_min_conf: 0.85,
            tmpl_find_all: false,
            tmpl_multi_scale: false,
            tmpl_group: "attackbar_main".to_string(),
            tmpl_filter: String::new(),
            tmpl_selected: String::new(),
            cached_templates: None,
            color_is_box: false,
            color_x: 540,
            color_y: 380,
            color_w: 80,
            color_h: 40,
            color_target_hex: String::new(),
            color_tolerance: 15,
            crop_x: 280,
            crop_y: 200,
            crop_w: 300,
            crop_h: 120,
            tap_x: 540,
            tap_y: 380,
            tap_times: 1,
            tap_delay_ms: 150,
            swipe_x1: 513,
            swipe_y1: 655,
            swipe_x2: 513,
            swipe_y2: 400,
            swipe_ms: 600,
        }
    }
}

impl VisionLabState {
    fn ensure_fonts(&mut self) -> &[String] {
        if self.cached_fonts.is_none() {
            self.cached_fonts = Some(list_ocr_fonts());
        }
        self.cached_fonts.as_deref().unwrap_or(&[])
    }

    fn ensure_templates(&mut self) -> &[String] {
        if self.cached_templates.is_none() {
            self.cached_templates = Some(list_template_pngs());
        }
        self.cached_templates.as_deref().unwrap_or(&[])
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, busy: bool) -> Option<LabAction> {
        let mut action: Option<LabAction> = None;

        ui.push_id("general_vision_lab", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (tab, icon, key) in [
                    (LabTab::Ocr, icons::SCAN, "vision_lab.tab_ocr"),
                    (LabTab::Template, icons::MAGNIFYING_GLASS, "vision_lab.tab_template"),
                    (LabTab::Color, icons::CROSSHAIR, "vision_lab.tab_color"),
                    (LabTab::Capture, icons::FLOPPY_DISK, "vision_lab.tab_capture"),
                    (LabTab::Input, icons::TERMINAL, "vision_lab.tab_input"),
                ] {
                    let label = xbemod_common::tr(key);
                    if widgets::subtab_pill(ui, icon, label, self.active_tab == tab).clicked() {
                        self.active_tab = tab;
                    }
                }
                ui.separator();
                if ui
                    .button(format!(
                        "{} {}",
                        icons::FOLDER_OPEN,
                        xbemod_common::tr("vision_lab.open_dir")
                    ))
                    .clicked()
                {
                    action = Some(LabAction::OpenDebugDir);
                }
            });

            ui.add_space(6.0);
            match self.active_tab {
                LabTab::Ocr => self.draw_ocr(ui, busy, &mut action),
                LabTab::Template => self.draw_template(ui, busy, &mut action),
                LabTab::Color => self.draw_color(ui, busy, &mut action),
                LabTab::Capture => self.draw_capture(ui, busy, &mut action),
                LabTab::Input => self.draw_input(ui, busy, &mut action),
            }

            if !self.status.is_empty() {
                ui.add_space(6.0);
                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(xbemod_common::tr("vision_lab.output"))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            if ui
                                .small_button(format!(
                                    "{} {}",
                                    icons::TRASH,
                                    xbemod_common::tr("vision_lab.clear_status")
                                ))
                                .clicked()
                            {
                                self.status.clear();
                            }
                        });
                        let mut ro = self.status.as_str();
                        ui.add(
                            egui::TextEdit::multiline(&mut ro)
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(4)
                                .desired_width(f32::INFINITY),
                        );
                    });
            }
        });

        action
    }

    fn ensure_roi_presets(&mut self) -> Vec<RoiPreset> {
        if self.cached_roi_presets.is_none() {
            self.cached_roi_presets = Some(list_roi_presets());
        }
        self.cached_roi_presets.clone().unwrap_or_default()
    }

    fn draw_roi_preset_picker(
        ui: &mut egui::Ui,
        id_salt: &str,
        presets: &[RoiPreset],
        selected_label: &mut String,
        x: &mut i32,
        y: &mut i32,
        w: &mut i32,
        h: &mut i32,
    ) -> Option<bool> {
        let mut applied_full: Option<bool> = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(xbemod_common::tr("vision_lab.roi_preset"));
            let shown = if selected_label.is_empty() {
                xbemod_common::tr("vision_lab.pick_roi").to_string()
            } else {
                selected_label.clone()
            };
            ui.push_id(id_salt, |ui| {
                egui::ComboBox::from_label("")
                    .selected_text(shown)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for p in presets {
                            let lbl = format!("{} ({},{},{}x{})", p.label, p.x, p.y, p.w, p.h);
                            if ui
                                .selectable_label(selected_label == p.label, lbl)
                                .clicked()
                            {
                                *selected_label = p.label.to_string();
                                *x = p.x;
                                *y = p.y;
                                *w = p.w;
                                *h = p.h;
                                applied_full = Some(p.label == "full_screen");
                            }
                        }
                    });
            });
        });
        applied_full
    }

    fn draw_roi_row(ui: &mut egui::Ui, x: &mut i32, y: &mut i32, w: &mut i32, h: &mut i32) {
        ui.horizontal_wrapped(|ui| {
            ui.label("X:");
            ui.add(egui::DragValue::new(x).range(0..=1079));
            ui.label("Y:");
            ui.add(egui::DragValue::new(y).range(0..=759));
            ui.label("W:");
            ui.add(egui::DragValue::new(w).range(1..=1080));
            ui.label("H:");
            ui.add(egui::DragValue::new(h).range(1..=760));
        });
    }

    fn draw_ocr(&mut self, ui: &mut egui::Ui, busy: bool, action: &mut Option<LabAction>) {
        let presets = self.ensure_roi_presets();
        Self::draw_roi_preset_picker(
            ui,
            "lab_roi_ocr",
            &presets,
            &mut self.roi_preset_label,
            &mut self.ocr_x,
            &mut self.ocr_y,
            &mut self.ocr_w,
            &mut self.ocr_h,
        );
        Self::draw_roi_row(ui, &mut self.ocr_x, &mut self.ocr_y, &mut self.ocr_w, &mut self.ocr_h);
        ui.add_space(4.0);
        let fonts = self.ensure_fonts().to_vec();
        ui.horizontal_wrapped(|ui| {
            ui.label(xbemod_common::tr("vision_lab.font"));
            ui.push_id("lab_font_combo", |ui| {
                egui::ComboBox::from_label("")
                    .selected_text(&self.ocr_font)
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.ocr_font,
                            ALL_FONTS_LABEL.to_string(),
                            ALL_FONTS_LABEL,
                        );
                        ui.separator();
                        for f in &fonts {
                            ui.selectable_value(&mut self.ocr_font, f.clone(), f);
                        }
                    });
            });
            if ui
                .button(icons::ARROWS_CLOCKWISE)
                .on_hover_text(xbemod_common::tr("vision_lab.refresh_assets"))
                .clicked()
            {
                self.cached_fonts = Some(list_ocr_fonts());
            }
            ui.checkbox(&mut self.ocr_invert, xbemod_common::tr("vision_lab.invert"));
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::PLAY,
                        xbemod_common::tr("vision_lab.run_ocr")
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::OcrProbe(LabOcrRequest {
                    x: self.ocr_x,
                    y: self.ocr_y,
                    w: self.ocr_w,
                    h: self.ocr_h,
                    font: self.ocr_font.clone(),
                    invert: self.ocr_invert,
                }));
            }
        });
    }

    fn draw_template(&mut self, ui: &mut egui::Ui, busy: bool, action: &mut Option<LabAction>) {
        let templates = self.ensure_templates().to_vec();

        // Row 1: Group alias selector + text filter + refresh
        ui.horizontal_wrapped(|ui| {
            ui.label(xbemod_common::tr("vision_lab.group"));
            let cur_group = self.tmpl_group.clone();
            let cur_group_cnt = filter_templates_by_alias(&templates, &cur_group, "").len();
            ui.push_id("lab_group_combo", |ui| {
                egui::ComboBox::from_label("")
                    .selected_text(format!("{} ({})", cur_group, cur_group_cnt))
                    .width(235.0)
                    .show_ui(ui, |ui| {
                        for alias in TEMPLATE_ALIASES {
                            let cnt = filter_templates_by_alias(&templates, alias.key, "").len();
                            let lbl = format!("{} ({})", alias.key, cnt);
                            ui.selectable_value(&mut self.tmpl_group, alias.key.to_string(), lbl);
                        }
                    });
            });

            ui.label(xbemod_common::tr("vision_lab.filter"));
            ui.add(
                egui::TextEdit::singleline(&mut self.tmpl_filter)
                    .hint_text("name / subfolder")
                    .desired_width(150.0),
            );
            if ui
                .button(icons::ARROWS_CLOCKWISE)
                .on_hover_text(xbemod_common::tr("vision_lab.refresh_assets"))
                .clicked()
            {
                self.cached_templates = Some(list_template_pngs());
            }
        });

        let filtered = filter_templates_by_alias(&templates, &self.tmpl_group, &self.tmpl_filter);

        // Row 2: Inline virtualized template list (no popup closing when clicking scrollbar)
        ui.add_space(4.0);
        egui::Frame::none()
            .fill(BG_CARD)
            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
            .rounding(egui::Rounding::same(6.0))
            .inner_margin(egui::Margin::symmetric(6.0, 4.0))
            .show(ui, |ui| {
                let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
                egui::ScrollArea::vertical()
                    .id_source("lab_tmpl_inline_list")
                    .max_height(150.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        if filtered.is_empty() {
                            ui.label(
                                RichText::new(xbemod_common::tr("vision_lab.empty_group"))
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                        } else {
                            for idx in range {
                                let item = &filtered[idx];
                                let selected = self.tmpl_selected == *item;
                                if ui
                                    .selectable_label(
                                        selected,
                                        RichText::new(item).monospace().size(11.5),
                                    )
                                    .clicked()
                                {
                                    self.tmpl_selected = item.clone();
                                }
                            }
                        }
                    });
            });

        // Row 3: Selected indicator + count
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            let sel_text = if self.tmpl_selected.is_empty() {
                xbemod_common::tr("vision_lab.pick_template").to_string()
            } else {
                self.tmpl_selected.clone()
            };
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    xbemod_common::tr("vision_lab.selected"),
                    sel_text
                ))
                .size(11.5)
                .color(TEXT_SECONDARY),
            );
            ui.label(
                RichText::new(format!("({} shown)", filtered.len()))
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
        });

        // Row 4: Options
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut self.tmpl_full_screen,
                    xbemod_common::tr("vision_lab.full_screen"),
                )
                .changed()
                && self.tmpl_full_screen
            {
                self.tmpl_dynamic_roi = None;
            }
            ui.label(xbemod_common::tr("vision_lab.min_conf"));
            ui.add(
                egui::DragValue::new(&mut self.tmpl_min_conf)
                    .speed(0.01)
                    .range(0.0..=1.0)
                    .fixed_decimals(2),
            );
            ui.checkbox(&mut self.tmpl_find_all, xbemod_common::tr("vision_lab.mode_all"));
            ui.checkbox(
                &mut self.tmpl_multi_scale,
                xbemod_common::tr("vision_lab.multi_scale"),
            );
        });

        let presets = self.ensure_roi_presets();
        ui.horizontal_wrapped(|ui| {
            ui.label(xbemod_common::tr("vision_lab.roi_preset"));
            let shown = if let Some(kind) = self.tmpl_dynamic_roi {
                format!("{} (dynamic)", kind.key())
            } else if self.roi_preset_label.is_empty() {
                xbemod_common::tr("vision_lab.pick_roi").to_string()
            } else {
                self.roi_preset_label.clone()
            };
            ui.push_id("lab_roi_tmpl", |ui| {
                egui::ComboBox::from_label("")
                    .selected_text(shown)
                    .width(290.0)
                    .show_ui(ui, |ui| {
                        for kind in [LabDynamicRoi::DonateTroops, LabDynamicRoi::DonateSpells] {
                            let lbl = format!("{} (dynamic: anchor)", kind.key());
                            if ui
                                .selectable_label(self.tmpl_dynamic_roi == Some(kind), lbl)
                                .clicked()
                            {
                                self.tmpl_dynamic_roi = Some(kind);
                                self.roi_preset_label = kind.key().to_string();
                                self.tmpl_full_screen = false;
                            }
                        }
                        ui.separator();
                        for p in &presets {
                            let lbl = format!("{} ({},{},{}x{})", p.label, p.x, p.y, p.w, p.h);
                            if ui
                                .selectable_label(
                                    self.tmpl_dynamic_roi.is_none() && self.roi_preset_label == p.label,
                                    lbl,
                                )
                                .clicked()
                            {
                                self.tmpl_dynamic_roi = None;
                                self.roi_preset_label = p.label.to_string();
                                self.tmpl_x = p.x;
                                self.tmpl_y = p.y;
                                self.tmpl_w = p.w;
                                self.tmpl_h = p.h;
                                self.tmpl_full_screen = p.label == "full_screen";
                            }
                        }
                    });
            });
        });

        if let Some(kind) = self.tmpl_dynamic_roi {
            ui.label(
                RichText::new(format!(
                    "Dynamic ROI: scans donate_window_anchor.png -> {}",
                    kind.key()
                ))
                .size(11.0)
                .color(TEXT_SECONDARY),
            );
        } else if !self.tmpl_full_screen {
            Self::draw_roi_row(
                ui,
                &mut self.tmpl_x,
                &mut self.tmpl_y,
                &mut self.tmpl_w,
                &mut self.tmpl_h,
            );
        }

        // Row 5: Action buttons (single selected or batch scan group)
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy && !self.tmpl_selected.is_empty(),
                    egui::Button::new(format!(
                        "{} {}",
                        icons::PLAY,
                        xbemod_common::tr("vision_lab.run_template")
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::TemplateProbe(LabTemplateRequest {
                    template_rel: self.tmpl_selected.clone(),
                    use_full_screen: self.tmpl_full_screen,
                    dynamic_roi: self.tmpl_dynamic_roi,
                    x: self.tmpl_x,
                    y: self.tmpl_y,
                    w: self.tmpl_w,
                    h: self.tmpl_h,
                    min_conf: self.tmpl_min_conf,
                    find_all: self.tmpl_find_all,
                    multi_scale: self.tmpl_multi_scale,
                }));
            }
            if ui
                .add_enabled(
                    !busy && !filtered.is_empty(),
                    egui::Button::new(format!(
                        "{} {} ({})",
                        icons::SCAN,
                        xbemod_common::tr("vision_lab.scan_group"),
                        filtered.len()
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::TemplateGroupProbe(LabTemplateBatchRequest {
                    group_key: self.tmpl_group.clone(),
                    filter: self.tmpl_filter.clone(),
                    use_full_screen: self.tmpl_full_screen,
                    dynamic_roi: self.tmpl_dynamic_roi,
                    x: self.tmpl_x,
                    y: self.tmpl_y,
                    w: self.tmpl_w,
                    h: self.tmpl_h,
                    min_conf: self.tmpl_min_conf,
                    find_all: self.tmpl_find_all,
                    multi_scale: self.tmpl_multi_scale,
                }));
            }
        });
    }

    fn draw_color(&mut self, ui: &mut egui::Ui, busy: bool, action: &mut Option<LabAction>) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.color_is_box,
                false,
                xbemod_common::tr("vision_lab.mode_point"),
            );
            ui.selectable_value(
                &mut self.color_is_box,
                true,
                xbemod_common::tr("vision_lab.mode_box"),
            );
        });
        if self.color_is_box {
            let presets = self.ensure_roi_presets();
            Self::draw_roi_preset_picker(
                ui,
                "lab_roi_color",
                &presets,
                &mut self.roi_preset_label,
                &mut self.color_x,
                &mut self.color_y,
                &mut self.color_w,
                &mut self.color_h,
            );
            Self::draw_roi_row(
                ui,
                &mut self.color_x,
                &mut self.color_y,
                &mut self.color_w,
                &mut self.color_h,
            );
        } else {
            ui.horizontal(|ui| {
                ui.label("X:");
                ui.add(egui::DragValue::new(&mut self.color_x).range(0..=1079));
                ui.label("Y:");
                ui.add(egui::DragValue::new(&mut self.color_y).range(0..=759));
            });
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(xbemod_common::tr("vision_lab.target_hex"));
            ui.add(
                egui::TextEdit::singleline(&mut self.color_target_hex)
                    .hint_text("#9CCF1B (optional)")
                    .desired_width(130.0),
            );
            ui.label(xbemod_common::tr("vision_lab.tolerance"));
            ui.add(egui::DragValue::new(&mut self.color_tolerance).range(0..=255));
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::PLAY,
                        xbemod_common::tr("vision_lab.run_color")
                    )),
                )
                .clicked()
            {
                let mode = if self.color_is_box {
                    LabColorMode::Box {
                        x: self.color_x,
                        y: self.color_y,
                        w: self.color_w,
                        h: self.color_h,
                    }
                } else {
                    LabColorMode::Point {
                        x: self.color_x,
                        y: self.color_y,
                    }
                };
                *action = Some(LabAction::ColorProbe(LabColorRequest {
                    mode,
                    target_hex: self.color_target_hex.clone(),
                    tolerance: self.color_tolerance,
                }));
            }
        });
    }

    fn draw_capture(&mut self, ui: &mut egui::Ui, busy: bool, action: &mut Option<LabAction>) {
        let presets = self.ensure_roi_presets();
        Self::draw_roi_preset_picker(
            ui,
            "lab_roi_crop",
            &presets,
            &mut self.roi_preset_label,
            &mut self.crop_x,
            &mut self.crop_y,
            &mut self.crop_w,
            &mut self.crop_h,
        );
        Self::draw_roi_row(ui, &mut self.crop_x, &mut self.crop_y, &mut self.crop_w, &mut self.crop_h);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::FLOPPY_DISK,
                        xbemod_common::tr("vision_lab.save_full")
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::SaveScreenshot);
            }
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::SCAN,
                        xbemod_common::tr("vision_lab.save_crop")
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::SaveCrop {
                    x: self.crop_x,
                    y: self.crop_y,
                    w: self.crop_w,
                    h: self.crop_h,
                });
            }
        });
    }

    fn draw_input(&mut self, ui: &mut egui::Ui, busy: bool, action: &mut Option<LabAction>) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Tap X:");
            ui.add(egui::DragValue::new(&mut self.tap_x).range(0..=1079));
            ui.label("Y:");
            ui.add(egui::DragValue::new(&mut self.tap_y).range(0..=759));
            ui.label(xbemod_common::tr("vision_lab.times"));
            ui.add(egui::DragValue::new(&mut self.tap_times).range(1..=200));
            ui.label(xbemod_common::tr("vision_lab.delay_ms"));
            ui.add(egui::DragValue::new(&mut self.tap_delay_ms).range(0..=5000));
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::PLAY,
                        xbemod_common::tr("vision_lab.btn_tap")
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::Tap {
                    x: self.tap_x,
                    y: self.tap_y,
                    times: self.tap_times,
                    delay_ms: self.tap_delay_ms,
                });
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Swipe (");
            ui.add(egui::DragValue::new(&mut self.swipe_x1).range(0..=1079));
            ui.label(",");
            ui.add(egui::DragValue::new(&mut self.swipe_y1).range(0..=759));
            ui.label(")->(");
            ui.add(egui::DragValue::new(&mut self.swipe_x2).range(0..=1079));
            ui.label(",");
            ui.add(egui::DragValue::new(&mut self.swipe_y2).range(0..=759));
            ui.label(") ms:");
            ui.add(egui::DragValue::new(&mut self.swipe_ms).range(1..=10000));
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(format!(
                        "{} {}",
                        icons::PLAY,
                        xbemod_common::tr("vision_lab.btn_swipe")
                    )),
                )
                .clicked()
            {
                *action = Some(LabAction::Swipe {
                    x1: self.swipe_x1,
                    y1: self.swipe_y1,
                    x2: self.swipe_x2,
                    y2: self.swipe_y2,
                    duration_ms: self.swipe_ms,
                });
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new(xbemod_common::tr("vision_lab.btn_clickaway")))
                .clicked()
            {
                *action = Some(LabAction::ClickAway);
            }
            if ui
                .add_enabled(!busy, egui::Button::new(xbemod_common::tr("vision_lab.btn_back")))
                .clicked()
            {
                *action = Some(LabAction::Back);
            }
        });
    }
}