use std::path::{Path, PathBuf};
use xbemod_core::attack::spells::scan_static_heavy_defenses;
use xbemod_core::village::scenery::{is_inside_diamond, ScanScope};
use xbemod_core::village::size::get_village_size_with_scope;
use xbemod_core::village::townhall::detect_enemy_th_from_image;
use xbemod_vision::{Image, Template, TemplateMatcher};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPreset {
    HeavyAll,
    AirDef,
    Freeze,
    Collector,
    Storage,
    TownHall,
    Custom,
}

impl ScanPreset {
    pub const ALL: [Self; 7] = [
        Self::HeavyAll,
        Self::AirDef,
        Self::Freeze,
        Self::Collector,
        Self::Storage,
        Self::TownHall,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::HeavyAll => "Heavy Defenses (airdef + freeze)",
            Self::AirDef => "spells/airdef",
            Self::Freeze => "spells/freeze (Eagle/Inferno/Mono/Scatter)",
            Self::Collector => "smartfarm/collector",
            Self::Storage => "smartfarm/storage",
            Self::TownHall => "townhall",
            Self::Custom => "Custom folder...",
        }
    }

    pub fn dirs(self, custom_dir: &str) -> Vec<PathBuf> {
        match self {
            Self::HeavyAll => vec![
                PathBuf::from("assets/templates/spells/airdef"),
                PathBuf::from("assets/templates/spells/freeze"),
            ],
            Self::AirDef => vec![PathBuf::from("assets/templates/spells/airdef")],
            Self::Freeze => vec![PathBuf::from("assets/templates/spells/freeze")],
            Self::Collector => vec![PathBuf::from("assets/templates/smartfarm/collector")],
            Self::Storage => vec![PathBuf::from("assets/templates/smartfarm/storage")],
            Self::TownHall => vec![PathBuf::from("assets/templates/townhall")],
            Self::Custom => vec![PathBuf::from(custom_dir.trim())],
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScanHit {
    pub label: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub confidence: f32,
    pub color: [u8; 3],
}

pub struct ScannerState {
    pub preset: ScanPreset,
    pub custom_dir: String,
    pub min_conf: f32,
    pub multi_scale: bool,
    pub inside_diamond_only: bool,
    pub dedup_px: i32,
    pub diamond: Option<(i32, i32, i32, i32)>,
    pub hits: Vec<ScanHit>,
    pub last_scenery: String,
}

impl Default for ScannerState {
    fn default() -> Self {
        Self {
            preset: ScanPreset::HeavyAll,
            custom_dir: "assets/templates/spells/freeze".to_string(),
            min_conf: 0.78,
            multi_scale: false,
            inside_diamond_only: true,
            dedup_px: 30,
            diamond: None,
            hits: Vec::new(),
            last_scenery: String::new(),
        }
    }
}

impl ScannerState {
    pub fn clear(&mut self) {
        self.hits.clear();
        self.diamond = None;
        self.last_scenery.clear();
    }

    /// Scan fresh PNG templates directly from disk (no stale cache), so newly saved templates work immediately.
    pub fn scan_folders(&mut self, img: &Image) -> String {
        let t0 = std::time::Instant::now();
        let vs = get_village_size_with_scope(img, ScanScope::AllSceneries);
        self.diamond = vs.diamond;
        self.last_scenery = vs.scenery.clone();

        let diamond_opt = if self.inside_diamond_only {
            vs.diamond
        } else {
            None
        };
        let region = match diamond_opt {
            Some((l, r, t, b)) => (
                l.max(0),
                t.max(0),
                r.min(img.width() as i32),
                b.min(img.height() as i32),
            ),
            None => (0, 0, img.width() as i32, img.height() as i32),
        };
        let Some(cache) = TemplateMatcher::prepare_region_cache(img, region) else {
            self.hits.clear();
            return "Invalid scan region.".to_string();
        };

        let scales = if self.multi_scale {
            vec![0.9, 1.0, 1.1]
        } else {
            vec![1.0]
        };
        let matcher = TemplateMatcher {
            min_confidence: self.min_conf,
            scales,
            ..Default::default()
        };

        let dirs = self.preset.dirs(&self.custom_dir);
        let mut loaded = 0usize;
        let mut raw_hits: Vec<ScanHit> = Vec::new();
        for dir in &dirs {
            let color = color_for_dir(dir);
            let files = collect_pngs_sorted(dir);
            for path in files {
                let Ok(dyn_img) = image::open(&path) else {
                    continue;
                };
                loaded += 1;
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("tmpl")
                    .to_string();
                let tmpl = Template::from_image(dyn_img.to_rgba8());
                for m in matcher.find_all_region_cached_nms(&cache, &tmpl) {
                    let (cx, cy) = m.center();
                    if let Some(d) = diamond_opt {
                        if !is_inside_diamond(cx, cy, d) {
                            continue;
                        }
                    }
                    let hit = ScanHit {
                        label: stem.clone(),
                        x: m.x,
                        y: m.y,
                        w: m.w,
                        h: m.h,
                        confidence: m.confidence,
                        color,
                    };
                    if self.dedup_px > 0 {
                        if let Some(existing) = raw_hits.iter_mut().find(|h| {
                            let ecx = h.x + (h.w as i32) / 2;
                            let ecy = h.y + (h.h as i32) / 2;
                            (ecx - cx).abs() < self.dedup_px && (ecy - cy).abs() < self.dedup_px
                        }) {
                            if hit.confidence > existing.confidence {
                                *existing = hit;
                            }
                            continue;
                        }
                    }
                    raw_hits.push(hit);
                }
            }
        }

        raw_hits.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        let ms = t0.elapsed().as_millis();
        self.hits = raw_hits;

        let mut lines = vec![format!(
            "Scan finished in {}ms | scenery={} diamond={:?} | templates={} hits={} (conf>={:.2})",
            ms, self.last_scenery, self.diamond, loaded, self.hits.len(), self.min_conf
        )];
        for h in self.hits.iter().take(25) {
            let cx = h.x + (h.w as i32) / 2;
            let cy = h.y + (h.h as i32) / 2;
            lines.push(format!("  {} {:.3} @ ({},{})", h.label, h.confidence, cx, cy));
        }
        lines.join("\n")
    }

    /// Run the exact live bot detectors (`scan_static_heavy_defenses` + `detect_enemy_th_from_image`).
    pub fn scan_live_bot_defenses(&mut self, img: &Image) -> String {
        let t0 = std::time::Instant::now();
        let vs = get_village_size_with_scope(img, ScanScope::AllSceneries);
        let diamond = vs.diamond.unwrap_or((131, 953, 54, 677));
        self.diamond = Some(diamond);
        self.last_scenery = vs.scenery.clone();

        let mut hits = Vec::new();
        for (dir_str, col) in [
            ("assets/templates/spells/airdef", [0, 220, 255]),
            ("assets/templates/spells/freeze", [255, 110, 200]),
        ] {
            for t in scan_static_heavy_defenses(img, diamond, Path::new(dir_str)) {
                hits.push(ScanHit {
                    label: t.label,
                    x: t.x - 16,
                    y: t.y - 16,
                    w: 32,
                    h: 32,
                    confidence: 1.0,
                    color: col,
                });
            }
        }
        let th_res = detect_enemy_th_from_image(img, Some(diamond), false);
        let th_txt = match &th_res {
            Some(m) => format!("{:?}", m),
            None => "None".to_string(),
        };
        let ms = t0.elapsed().as_millis();
        self.hits = hits;

        let mut lines = vec![format!(
            "Live Bot Defenses ({}ms) | scenery={} diamond={:?} | count={}",
            ms,
            self.last_scenery,
            self.diamond,
            self.hits.len()
        )];
        lines.push(format!("TH: {}", th_txt));
        for h in &self.hits {
            lines.push(format!("  {} @ ({},{})", h.label, h.x + 16, h.y + 16));
        }
        lines.push("(Note: bot uses cached templates; restart bot after adding new PNGs)".to_string());
        lines.join("\n")
    }
}

fn collect_pngs_sorted(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map_or(false, |e| e.eq_ignore_ascii_case("png"))
        })
        .collect();
    out.sort();
    out
}

fn color_for_dir(dir: &Path) -> [u8; 3] {
    let s = dir.to_string_lossy().to_ascii_lowercase();
    if s.contains("airdef") {
        [0, 220, 255]
    } else if s.contains("freeze") {
        [255, 110, 200]
    } else if s.contains("collector") {
        [80, 255, 120]
    } else if s.contains("storage") {
        [255, 220, 60]
    } else if s.contains("townhall") {
        [255, 165, 0]
    } else {
        [140, 255, 160]
    }
}