use std::path::{Path, PathBuf};
use xbemod_core::village::objects::{STONE_REGION, TREE_REGION};
use xbemod_core::village::size::VillageSizeResult;
use xbemod_vision::{Image, Template, TemplateMatcher};

#[derive(Debug, Clone)]
pub struct SceneryEntry {
    pub code: String,
    pub name: String,
    pub dist: f32,
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
    pub calibrated_1080: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibStep {
    Stone = 0,
    Tree = 1,
    DiamondTop = 2,
    DiamondRight = 3,
    DiamondBottom = 4,
    DiamondLeft = 5,
}

impl CalibStep {
    pub const ALL: [Self; 6] = [
        Self::Stone,
        Self::Tree,
        Self::DiamondTop,
        Self::DiamondRight,
        Self::DiamondBottom,
        Self::DiamondLeft,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stone => "1. Stone (Red)",
            Self::Tree => "2. Tree (Blue)",
            Self::DiamondTop => "3. Diamond Top",
            Self::DiamondRight => "4. Diamond Right",
            Self::DiamondBottom => "5. Diamond Bottom",
            Self::DiamondLeft => "6. Diamond Left",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Stone => Self::Tree,
            Self::Tree => Self::DiamondTop,
            Self::DiamondTop => Self::DiamondRight,
            Self::DiamondRight => Self::DiamondBottom,
            Self::DiamondBottom => Self::DiamondLeft,
            Self::DiamondLeft => Self::Stone,
        }
    }
}

pub struct SceneryState {
    pub entries: Vec<SceneryEntry>,
    pub filtered_indices: Vec<usize>,
    pub selected_filtered_idx: Option<usize>,
    pub search_query: String,
    pub only_todo: bool,

    pub step: CalibStep,
    pub last_edited: CalibStep,
    pub stone: Option<(i32, i32)>,
    pub tree: Option<(i32, i32)>,
    pub d_top: Option<i32>,
    pub d_right: Option<i32>,
    pub d_bottom: Option<i32>,
    pub d_left: Option<i32>,

    pub stone_w: u32,
    pub stone_h: u32,
    pub tree_w: u32,
    pub tree_h: u32,
    pub conf: u8,

    pub stone_tex: Option<egui::TextureHandle>,
    pub tree_tex: Option<egui::TextureHandle>,
    pub loupe_tex: Option<egui::TextureHandle>,
    pub last_hover_px: Option<(i32, i32)>,
    pub preview_dirty: bool,
    pub last_vision: Option<VillageSizeResult>,
}

impl Default for SceneryState {
    fn default() -> Self {
        let mut s = Self {
            entries: Vec::new(),
            filtered_indices: Vec::new(),
            selected_filtered_idx: None,
            search_query: String::new(),
            only_todo: false,
            step: CalibStep::Stone,
            last_edited: CalibStep::Stone,
            stone: None,
            tree: None,
            d_top: None,
            d_right: None,
            d_bottom: None,
            d_left: None,
            stone_w: 24,
            stone_h: 24,
            tree_w: 24,
            tree_h: 24,
            conf: 93,
            stone_tex: None,
            tree_tex: None,
            loupe_tex: None,
            last_hover_px: None,
            preview_dirty: false,
            last_vision: None,
        };
        s.reload_sceneries();
        s
    }
}

impl SceneryState {
    pub fn scenery_rs_path() -> PathBuf {
        PathBuf::from("crates/xbemod-core/src/village/scenery.rs")
    }

    pub fn reload_sceneries(&mut self) {
        let prev_code = self.selected_entry().map(|e| e.code.clone());
        self.entries = parse_scenery_rs(&Self::scenery_rs_path()).unwrap_or_default();
        self.rebuild_filter(prev_code.as_deref());
    }

    pub fn rebuild_filter(&mut self, keep_code: Option<&str>) {
        let q = self.search_query.trim().to_ascii_lowercase();
        let mut matched: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if self.only_todo && e.calibrated_1080 {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                e.code.to_ascii_lowercase().contains(&q)
                    || e.name.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        matched.sort_by(|&a, &b| {
            let ea = &self.entries[a];
            let eb = &self.entries[b];
            if !q.is_empty() {
                let a_prefix = ea.code.to_ascii_lowercase().starts_with(&q);
                let b_prefix = eb.code.to_ascii_lowercase().starts_with(&q);
                if a_prefix != b_prefix {
                    return b_prefix.cmp(&a_prefix);
                }
            }
            ea.code.cmp(&eb.code)
        });

        self.filtered_indices = matched;
        if let Some(code) = keep_code {
            self.selected_filtered_idx = self
                .filtered_indices
                .iter()
                .position(|&i| self.entries[i].code == code);
        } else {
            self.selected_filtered_idx = None;
        }
    }

    pub fn selected_entry(&self) -> Option<&SceneryEntry> {
        let sel = self.selected_filtered_idx?;
        let idx = *self.filtered_indices.get(sel)?;
        self.entries.get(idx)
    }

    pub fn calibrated_count(&self) -> usize {
        self.entries.iter().filter(|e| e.calibrated_1080).count()
    }

    pub fn handle_canvas_click(&mut self, x: i32, y: i32) {
        self.last_edited = self.step;
        match self.step {
            CalibStep::Stone => self.stone = Some((x, y)),
            CalibStep::Tree => self.tree = Some((x, y)),
            CalibStep::DiamondTop => self.d_top = Some(y),
            CalibStep::DiamondRight => self.d_right = Some(x),
            CalibStep::DiamondBottom => self.d_bottom = Some(y),
            CalibStep::DiamondLeft => self.d_left = Some(x),
        }
        self.step = self.step.next();
        self.preview_dirty = true;
    }

    pub fn nudge_last(&mut self, dx: i32, dy: i32) -> bool {
        let mut changed = false;
        match self.last_edited {
            CalibStep::Stone => {
                if let Some((x, y)) = self.stone {
                    self.stone = Some(((x + dx).clamp(0, 1079), (y + dy).clamp(0, 759)));
                    changed = true;
                }
            }
            CalibStep::Tree => {
                if let Some((x, y)) = self.tree {
                    self.tree = Some(((x + dx).clamp(0, 1079), (y + dy).clamp(0, 759)));
                    changed = true;
                }
            }
            CalibStep::DiamondTop => {
                if let Some(v) = self.d_top {
                    self.d_top = Some((v + dy).clamp(0, 759));
                    changed = true;
                }
            }
            CalibStep::DiamondRight => {
                if let Some(v) = self.d_right {
                    self.d_right = Some((v + dx).clamp(0, 1079));
                    changed = true;
                }
            }
            CalibStep::DiamondBottom => {
                if let Some(v) = self.d_bottom {
                    self.d_bottom = Some((v + dy).clamp(0, 759));
                    changed = true;
                }
            }
            CalibStep::DiamondLeft => {
                if let Some(v) = self.d_left {
                    self.d_left = Some((v + dx).clamp(0, 1079));
                    changed = true;
                }
            }
        }
        if changed {
            self.preview_dirty = true;
        }
        changed
    }

    pub fn prefill_ref_diamond(&mut self) -> Option<String> {
        let e = self.selected_entry()?.clone();
        let scale = if e.calibrated_1080 {
            1.0
        } else {
            675.36 / 592.24
        };
        self.d_left = Some((e.left as f32 * scale).round() as i32);
        self.d_right = Some((e.right as f32 * scale).round() as i32);
        self.d_top = Some((e.top as f32 * scale).round() as i32);
        self.d_bottom = Some((e.bottom as f32 * scale).round() as i32);
        Some(format!(
            "Prefilled diamond from {} ({}) scale={:.3}",
            e.code, e.name, scale
        ))
    }

    pub fn reset_points(&mut self) {
        self.stone = None;
        self.tree = None;
        self.d_top = None;
        self.d_right = None;
        self.d_bottom = None;
        self.d_left = None;
        self.step = CalibStep::Stone;
        self.last_edited = CalibStep::Stone;
        self.stone_tex = None;
        self.tree_tex = None;
        self.loupe_tex = None;
        self.last_hover_px = None;
        self.preview_dirty = false;
        self.last_vision = None;
    }

    pub fn diamond(&self) -> Option<(i32, i32, i32, i32)> {
        Some((self.d_left?, self.d_right?, self.d_top?, self.d_bottom?))
    }

    pub fn stone_to_tree_dist(&self) -> Option<f32> {
        let (sx, sy) = self.stone?;
        let (tx, ty) = self.tree?;
        let dx = (tx - sx) as f32;
        let dy = (ty - sy) as f32;
        Some((dx * dx + dy * dy).sqrt())
    }

    pub fn refresh_previews(
        &mut self,
        ctx: &egui::Context,
        img: Option<&Image>,
        hover_px: Option<(i32, i32)>,
    ) {
        let hover_changed = hover_px != self.last_hover_px;
        if !self.preview_dirty && !hover_changed {
            return;
        }
        self.last_hover_px = hover_px;
        self.preview_dirty = false;

        let Some(src) = img else {
            self.stone_tex = None;
            self.tree_tex = None;
            self.loupe_tex = None;
            return;
        };

        let stone_pt = if self.step == CalibStep::Stone {
            hover_px.or(self.stone)
        } else {
            self.stone
        };
        if let Some((sx, sy)) = stone_pt {
            let crop = crop_centered(src, sx, sy, self.stone_w, self.stone_h);
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [crop.width() as usize, crop.height() as usize],
                crop.as_raw(),
            );
            self.stone_tex = Some(ctx.load_texture("stone_prev", ci, egui::TextureOptions::NEAREST));
        } else {
            self.stone_tex = None;
        }

        let tree_pt = if self.step == CalibStep::Tree {
            hover_px.or(self.tree)
        } else {
            self.tree
        };
        if let Some((tx, ty)) = tree_pt {
            let crop = crop_centered(src, tx, ty, self.tree_w, self.tree_h);
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [crop.width() as usize, crop.height() as usize],
                crop.as_raw(),
            );
            self.tree_tex = Some(ctx.load_texture("tree_prev", ci, egui::TextureOptions::NEAREST));
        } else {
            self.tree_tex = None;
        }

        if let Some((hx, hy)) = hover_px {
            let lcrop = crop_centered(src, hx, hy, 25, 25);
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [lcrop.width() as usize, lcrop.height() as usize],
                lcrop.as_raw(),
            );
            self.loupe_tex = Some(ctx.load_texture("hover_loupe", ci, egui::TextureOptions::NEAREST));
        } else {
            self.loupe_tex = None;
        }
    }

    pub fn test_live_vision(&mut self, img: &Image) -> String {
        let mut lines = Vec::new();
        if let Some((sx, sy)) = self.stone {
            let crop = crop_centered(img, sx, sy, self.stone_w, self.stone_h);
            let tmpl = Template::from_image(crop);
            let matcher = TemplateMatcher {
                min_confidence: 0.70,
                scales: vec![1.0],
                ..Default::default()
            };
            if let Some(cache) = TemplateMatcher::prepare_region_cache(img, STONE_REGION) {
                let hits = matcher.find_all_region_cached_nms(&cache, &tmpl);
                let top: Vec<String> = hits
                    .iter()
                    .take(3)
                    .map(|m| {
                        let c = m.center();
                        format!("{:.3}@({},{})", m.confidence, c.0, c.1)
                    })
                    .collect();
                lines.push(format!("Stone crop self-NCC in STONE_REGION: {:?}", top));
            }
        }
        if let Some((tx, ty)) = self.tree {
            let crop = crop_centered(img, tx, ty, self.tree_w, self.tree_h);
            let tmpl = Template::from_image(crop);
            let matcher = TemplateMatcher {
                min_confidence: 0.70,
                scales: vec![1.0],
                ..Default::default()
            };
            if let Some(cache) = TemplateMatcher::prepare_region_cache(img, TREE_REGION) {
                let hits = matcher.find_all_region_cached_nms(&cache, &tmpl);
                let top: Vec<String> = hits
                    .iter()
                    .take(3)
                    .map(|m| {
                        let c = m.center();
                        format!("{:.3}@({},{})", m.confidence, c.0, c.1)
                    })
                    .collect();
                lines.push(format!("Tree crop self-NCC in TREE_REGION: {:?}", top));
            }
        }
        let (vs, enemy_diag) = xbemod_core::village::size::inspect_enemy_base_size_detail(img);
        self.last_vision = Some(vs);
        lines.push(enemy_diag);
        lines.join("\n")
    }

    pub fn save_and_update(&mut self, img: &Image) -> Result<String, String> {
        let sc = self
            .selected_entry()
            .cloned()
            .ok_or_else(|| "Select a scenery first.".to_string())?;
        if img.width() != 1080 || img.height() != 760 {
            return Err(format!(
                "Image must be 1080x760 (got {}x{}).",
                img.width(),
                img.height()
            ));
        }
        let (sx, sy) = self
            .stone
            .ok_or_else(|| "Stone point is required.".to_string())?;
        let (tx, ty) = self
            .tree
            .ok_or_else(|| "Tree point is required.".to_string())?;
        let (dl, dr, dt, db) = self
            .diamond()
            .ok_or_else(|| "All 4 Diamond points (Top/Right/Bottom/Left) are required.".to_string())?;

        if sx < STONE_REGION.0 || sx > STONE_REGION.2 || sy < STONE_REGION.1 || sy > STONE_REGION.3 {
            return Err(format!(
                "Stone ({},{}) outside STONE_REGION {:?}",
                sx, sy, STONE_REGION
            ));
        }
        if tx < TREE_REGION.0 || tx > TREE_REGION.2 || ty < TREE_REGION.1 || ty > TREE_REGION.3 {
            return Err(format!(
                "Tree ({},{}) outside TREE_REGION {:?}",
                tx, ty, TREE_REGION
            ));
        }
        if dl >= dr || dt >= db || dr < 860 {
            return Err("Invalid Diamond (need L < R, T < B, R >= 860).".to_string());
        }

        let stone_dir = PathBuf::from("assets/templates/villagesize/stone");
        let tree_dir = PathBuf::from("assets/templates/villagesize/tree");
        let raw_dir = PathBuf::from("Logs/scenery_raw");
        let _ = std::fs::create_dir_all(&stone_dir);
        let _ = std::fs::create_dir_all(&tree_dir);
        let _ = std::fs::create_dir_all(&raw_dir);

        let prefix_s = format!("stone{}-", sc.code);
        remove_matching_pngs(&stone_dir, &prefix_s)?;
        let prefix_t = format!("tree{}-", sc.code);
        remove_matching_pngs(&tree_dir, &prefix_t)?;

        let s_crop = crop_centered(img, sx, sy, self.stone_w, self.stone_h);
        let t_crop = crop_centered(img, tx, ty, self.tree_w, self.tree_h);
        let s_path = stone_dir.join(format!("stone{}-{}-{}_0_{}.png", sc.code, sx, sy, self.conf));
        let t_path = tree_dir.join(format!("tree{}-{}-{}_0_{}.png", sc.code, tx, ty, self.conf));
        s_crop.save(&s_path).map_err(|e| e.to_string())?;
        t_crop.save(&t_path).map_err(|e| e.to_string())?;

        let raw_path = raw_dir.join(format!("{}.png", sc.code));
        img.save(&raw_path).map_err(|e| e.to_string())?;

        let dx = (tx - sx) as f32;
        let dy = (ty - sy) as f32;
        let dist = (dx * dx + dy * dy).sqrt();
        let updated_line = format!(
            "    SceneryRef {{ code: \"{}\", name: \"{}\", stone2tree_dist: {:.2}, diamond_left: {}, diamond_right: {}, diamond_top: {}, diamond_bottom: {}, calibrated_1080: true }},",
            sc.code, sc.name, dist, dl, dr, dt, db
        );

        let rs_path = Self::scenery_rs_path();
        update_scenery_rs_line(&rs_path, &sc.code, &updated_line)?;
        self.entries = parse_scenery_rs(&rs_path).unwrap_or_default();
        self.rebuild_filter(None);

        Ok(format!(
            "SAVED [{}] ({}): dist={:.2} | stone=({},{}) | tree=({},{}) | D=({},{},{},{})",
            sc.code, sc.name, dist, sx, sy, tx, ty, dl, dr, dt, db
        ))
    }
}

pub fn crop_centered(src: &Image, cx: i32, cy: i32, w: u32, h: u32) -> Image {
    let cw = w.min(src.width()).max(1);
    let ch = h.min(src.height()).max(1);
    let max_x = (src.width() - cw) as i32;
    let max_y = (src.height() - ch) as i32;
    let x0 = (cx - (cw as i32) / 2).clamp(0, max_x) as u32;
    let y0 = (cy - (ch as i32) / 2).clamp(0, max_y) as u32;
    image::imageops::crop_imm(src, x0, y0, cw, ch).to_image()
}

fn remove_matching_pngs(dir: &Path, prefix: &str) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.starts_with(prefix) && name.ends_with(".png") {
                std::fs::remove_file(&p).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn extract_str_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{}: \"", key);
    let start = line.find(&pat)? + pat.len();
    let end = start + line[start..].find('"')?;
    Some(&line[start..end])
}

fn extract_val_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{}: ", key);
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    Some(rest[..end].trim())
}

pub fn parse_scenery_rs(path: &Path) -> Result<Vec<SceneryEntry>, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if !t.starts_with("SceneryRef {") {
            continue;
        }
        let Some(code) = extract_str_field(t, "code") else { continue; };
        let Some(name) = extract_str_field(t, "name") else { continue; };
        let dist = extract_val_field(t, "stone2tree_dist")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(675.36);
        let left = extract_val_field(t, "diamond_left")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(119);
        let right = extract_val_field(t, "diamond_right")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(961);
        let top = extract_val_field(t, "diamond_top")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(43);
        let bottom = extract_val_field(t, "diamond_bottom")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(669);
        let calibrated_1080 = extract_val_field(t, "calibrated_1080")
            .map(|v| v == "true")
            .unwrap_or(false);

        out.push(SceneryEntry {
            code: code.to_string(),
            name: name.to_string(),
            dist,
            left,
            right,
            top,
            bottom,
            calibrated_1080,
        });
    }
    Ok(out)
}

fn update_scenery_rs_line(path: &Path, code: &str, new_line: &str) -> Result<(), String> {
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let needle = format!("code: \"{}\"", code);
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        if !replaced && line.trim_start().starts_with("SceneryRef {") && line.contains(&needle) {
            lines.push(new_line.to_string());
            replaced = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        return Err(format!("Row for code '{}' not found in {}", code, path.display()));
    }
    let mut out = lines.join(nl);
    if raw.ends_with('\n') {
        out.push_str(nl);
    }
    std::fs::write(path, out.as_bytes()).map_err(|e| e.to_string())
}