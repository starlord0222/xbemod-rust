use xbemod_vision::{Image, Match, Template, TemplateMatcher};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskMode {
    Off,
    RgbTol,
    WhiteDigits,
}

pub struct RoiState {
    pub roi: (i32, i32, u32, u32),
    pub picked_px: Option<(i32, i32)>,
    pub picked_rgb: [u8; 3],
    pub ncc_min_conf: f32,
    pub ncc_matches: Vec<Match>,
    pub save_name: String,

    pub mask_mode: MaskMode,
    pub mask_tol: u8,
    pub white_min_rgb: u8,
    pub white_max_sat: u8,
    pub mask_tex: Option<egui::TextureHandle>,
    pub mask_stats: String,
    pub preview_dirty: bool,
}

impl Default for RoiState {
    fn default() -> Self {
        Self {
            roi: (100, 260, 120, 60),
            picked_px: None,
            picked_rgb: [255, 255, 255],
            ncc_min_conf: 0.80,
            ncc_matches: Vec::new(),
            save_name: "crop_sample".to_string(),
            mask_mode: MaskMode::Off,
            mask_tol: 25,
            white_min_rgb: 220,
            white_max_sat: 35,
            mask_tex: None,
            mask_stats: String::new(),
            preview_dirty: false,
        }
    }
}

impl RoiState {
    pub fn clamp_roi(&mut self, img_w: i32, img_h: i32) {
        self.roi.0 = self.roi.0.clamp(0, (img_w - 1).max(0));
        self.roi.1 = self.roi.1.clamp(0, (img_h - 1).max(0));
        self.roi.2 = self.roi.2.clamp(1, (img_w - self.roi.0).max(1) as u32);
        self.roi.3 = self.roi.3.clamp(1, (img_h - self.roi.1).max(1) as u32);
    }

    pub fn nudge_roi(&mut self, dx: i32, dy: i32, resize: bool, img_w: i32, img_h: i32) {
        if resize {
            let nw = (self.roi.2 as i32 + dx).max(1) as u32;
            let nh = (self.roi.3 as i32 + dy).max(1) as u32;
            self.roi.2 = nw;
            self.roi.3 = nh;
        } else {
            self.roi.0 += dx;
            self.roi.1 += dy;
        }
        self.clamp_roi(img_w, img_h);
        self.preview_dirty = true;
    }

    pub fn run_self_ncc(&mut self, img: &Image) -> String {
        self.clamp_roi(img.width() as i32, img.height() as i32);
        let (x, y, w, h) = self.roi;
        let crop = image::imageops::crop_imm(img, x as u32, y as u32, w, h).to_image();
        let tmpl = Template::from_image(crop);
        let matcher = TemplateMatcher {
            min_confidence: self.ncc_min_conf,
            scales: vec![1.0],
            ..Default::default()
        };
        let bounds = (0, 0, img.width() as i32, img.height() as i32);
        let Some(cache) = TemplateMatcher::prepare_region_cache(img, bounds) else {
            self.ncc_matches.clear();
            return "Failed to prepare region cache.".to_string();
        };
        let mut hits = matcher.find_all_region_cached_nms(&cache, &tmpl);
        hits.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        let summary: Vec<String> = hits
            .iter()
            .take(10)
            .map(|m| {
                let c = m.center();
                format!("{:.3}@({},{}) [box {},{} {}x{}]", m.confidence, c.0, c.1, m.x, m.y, m.w, m.h)
            })
            .collect();
        let count = hits.len();
        self.ncc_matches = hits;
        format!("NCC hits (>= {:.2}): {} -> {:?}", self.ncc_min_conf, count, summary)
    }

    pub fn refresh_mask_preview(&mut self, ctx: &egui::Context, img: Option<&Image>) {
        if !self.preview_dirty {
            return;
        }
        self.preview_dirty = false;
        let Some(src) = img else {
            self.mask_tex = None;
            self.mask_stats.clear();
            return;
        };
        if self.mask_mode == MaskMode::Off {
            self.mask_tex = None;
            self.mask_stats.clear();
            return;
        }
        self.clamp_roi(src.width() as i32, src.height() as i32);
        let (rx, ry, rw, rh) = self.roi;
        let crop = image::imageops::crop_imm(src, rx as u32, ry as u32, rw, rh).to_image();
        let mut masked = image::RgbaImage::from_pixel(rw, rh, image::Rgba([0, 0, 0, 255]));
        let mut hits = 0usize;
        let total = (rw as usize) * (rh as usize);

        for (x, y, p) in crop.enumerate_pixels() {
            let pass = match self.mask_mode {
                MaskMode::Off => false,
                MaskMode::RgbTol => {
                    p[0].abs_diff(self.picked_rgb[0]) <= self.mask_tol
                        && p[1].abs_diff(self.picked_rgb[1]) <= self.mask_tol
                        && p[2].abs_diff(self.picked_rgb[2]) <= self.mask_tol
                }
                MaskMode::WhiteDigits => {
                    let min_c = p[0].min(p[1]).min(p[2]);
                    let max_c = p[0].max(p[1]).max(p[2]);
                    min_c >= self.white_min_rgb && max_c.saturating_sub(min_c) <= self.white_max_sat
                }
            };
            if pass {
                hits += 1;
                masked.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let pct = if total > 0 {
            (hits as f32 / total as f32) * 100.0
        } else {
            0.0
        };
        self.mask_stats = format!("Mask hits: {}/{} ({:.1}%)", hits, total, pct);
        let ci = egui::ColorImage::from_rgba_unmultiplied([rw as usize, rh as usize], masked.as_raw());
        self.mask_tex = Some(ctx.load_texture("roi_mask_prev", ci, egui::TextureOptions::NEAREST));
    }

    pub fn save_roi_crop(&mut self, img: &Image, custom_path: Option<&std::path::Path>) -> Result<String, String> {
        self.clamp_roi(img.width() as i32, img.height() as i32);
        let (x, y, w, h) = self.roi;
        let crop = image::imageops::crop_imm(img, x as u32, y as u32, w, h).to_image();
        let out_path = if let Some(p) = custom_path {
            p.to_path_buf()
        } else {
            let dir = std::path::PathBuf::from("Logs/dev_crops");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let clean = self.save_name.trim();
            let stem = if clean.is_empty() { "crop_sample" } else { clean };
            let fname = if stem.ends_with(".png") {
                stem.to_string()
            } else {
                format!("{}.png", stem)
            };
            dir.join(fname)
        };
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        crop.save(&out_path).map_err(|e| e.to_string())?;
        Ok(format!("Saved crop {}x{} -> {}", w, h, out_path.display()))
    }
}