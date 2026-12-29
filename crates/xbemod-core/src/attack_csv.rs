//! CSV attack script parser (standalone, SmartFarm-independent).
//!
//! Supported directives: NOTE, SIDE, SIDEB, MAKE, DROP, WAIT, RECALC.
//! Legacy directives (TRAIN, CCREQ, REDLN, DRPLN) are gracefully skipped and counted
//! in `ignored_legacy_lines` so older CSV scripts still load cleanly.

use std::path::Path;
use xbemod_common::{Result, XbeModError};

/// Ordered execution step in a CSV attack script.
#[derive(Debug, Clone)]
pub enum CsvStep {
    Make(MakeCommand),
    Drop(DropCommand),
    Wait(WaitCommand),
    Recalc,
}

/// Parsed CSV attack script.
#[derive(Debug, Clone, Default)]
pub struct AttackCsv {
    pub notes: Vec<String>,
    pub side: SideConfig,
    pub sideb: SideBuildingConfig,
    pub make: Vec<MakeCommand>,
    pub drop: Vec<DropCommand>,
    pub wait: Vec<WaitCommand>,
    /// Preserves exact line order across MAKE, DROP, WAIT, and RECALC directives.
    pub steps: Vec<CsvStep>,
    /// Number of skipped legacy lines (TRAIN, CCREQ, REDLN, DRPLN).
    pub ignored_legacy_lines: usize,
    /// Non-fatal parse warnings (malformed rows / unknown tags).
    pub parse_warnings: Vec<String>,
}

/// SIDE: resource scoring weights + forced side keyword.
#[derive(Debug, Clone, Default)]
pub struct SideConfig {
    pub extra_gold: i32,
    pub extra_elixir: i32,
    pub extra_dark: i32,
    pub depo_gold: i32,
    pub depo_elixir: i32,
    pub depo_dark: i32,
    pub townhall_offset: i32,
    pub forced_side: String,
}

/// SIDEB: defense building weights for automatic main-side scoring.
#[derive(Debug, Clone, Default)]
pub struct SideBuildingConfig {
    pub eagle: i32,
    pub inferno: i32,
    pub xbow: i32,
    pub wiztower: i32,
    pub mortar: i32,
    pub airdefense: i32,
    pub scatter: i32,
}

/// MAKE command: drop vector setup over the external village diamond edge.
#[derive(Debug, Clone)]
pub struct MakeCommand {
    pub line_no: usize,
    pub vector: String,
    pub side: String,
    pub drop_points: u32,
    /// Signed tile offset from external diamond edge (`+` outward, `-` inward for spells).
    pub add_tiles: i32,
    pub versus: String,
    pub random_x: u32,
    pub random_y: u32,
    pub target_building: Option<String>,
}

/// DROP command: deploy troops/spells/heroes/siege/REMAIN along vector(s).
#[derive(Debug, Clone)]
pub struct DropCommand {
    pub line_no: usize,
    pub vector: String,
    pub index: String,
    /// Quantity total per vector (single `"8"` or range `"4-8"`), distributed across `index`.
    pub qty_spec: String,
    pub troop_name: String,
    /// Delay between consecutive taps at the same deploy point (ms or `"min-max"`).
    pub delay_drop: String,
    /// Delay when moving to the next deploy index (ms or `"min-max"`).
    pub delay_change: String,
    /// Sleep after this DROP line finishes (ms or `"min-max"`).
    pub sleep_after: String,
    pub target_building: Option<String>,
}

/// WAIT command: delay (single ms or `"min-max"`) with optional early-break condition.
#[derive(Debug, Clone)]
pub struct WaitCommand {
    pub line_no: usize,
    pub ms_spec: String,
    /// Optional condition such as `"TH"`, `"SIEGE"`, `"TH+SIEGE"`, `"50%"`, `"AQ"`, `"BK"`, `"GW"`, `"RC"`, `"AQ+BK"`.
    pub break_cond: Option<String>,
}

/// Default directory for user-editable Attack CSV scripts (relative to executable cwd).
pub const CSV_ATTACK_DIR: &str = "CSV/attack";

/// Filename of the bundled sample Attack CSV script extracted automatically when `CSV/attack/` has no `.csv` files.
pub const SAMPLE_CSV_FILENAME: &str = "xbebenkMod-EdragLoon.csv";

/// Embedded sample Attack CSV script so single-`.exe` users always get a working template.
pub const SAMPLE_CSV_CONTENT: &str = include_str!("../../../CSV/attack/xbebenkMod-EdragLoon.csv");

/// Ensure `CSV/attack/` exists and extract the bundled sample `.csv` if the folder contains no `.csv` files yet.
pub fn ensure_csv_attack_dir_and_sample() -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(CSV_ATTACK_DIR);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("attack_csv: failed to create {}: {}", dir.display(), e);
        return dir;
    }

    let has_any_csv = std::fs::read_dir(&dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let p = entry.path();
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map_or(false, |ext| ext.eq_ignore_ascii_case("csv"))
        });

    if !has_any_csv {
        let sample_path = dir.join(SAMPLE_CSV_FILENAME);
        match std::fs::write(&sample_path, SAMPLE_CSV_CONTENT) {
            Ok(()) => {
                tracing::info!(
                    "attack_csv: auto-seeded sample script -> {}",
                    sample_path.display()
                );
            }
            Err(e) => {
                tracing::warn!(
                    "attack_csv: failed to seed {}: {}",
                    sample_path.display(),
                    e
                );
            }
        }
    }

    dir
}

/// Strip inline `;` comments without touching valid `|` fields.
fn strip_inline_comment(line: &str) -> &str {
    line.split_once(';').map(|(before, _)| before).unwrap_or(line)
}

/// Parse a CSV attack file from a Path.
pub fn parse_attack_csv(path: &Path) -> Result<AttackCsv> {
    let contents = std::fs::read_to_string(path).map_err(XbeModError::Io)?;
    parse_attack_csv_str(&contents)
}

/// Parse a CSV attack string.
pub fn parse_attack_csv_str(contents: &str) -> Result<AttackCsv> {
    let mut csv = AttackCsv::default();

    for (idx, raw_line) in contents.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
            || trimmed.starts_with('\'')
            || trimmed.starts_with('|')
        {
            continue;
        }

        let no_comment = strip_inline_comment(trimmed).trim();
        if no_comment.is_empty() {
            continue;
        }

        let parts: Vec<&str> = no_comment.splitn(2, '|').collect();
        if parts.len() < 2 {
            csv.parse_warnings
                .push(format!("line {}: missing '|' delimiter", line_no));
            continue;
        }
        let tag = parts[0].trim().to_ascii_uppercase();
        if tag.is_empty() {
            continue;
        }
        let rest = parts[1];

        match tag.as_str() {
            "NOTE" => {
                csv.notes.push(rest.trim().to_string());
            }
            "TRAIN" | "CCREQ" | "REDLN" | "DRPLN" => {
                csv.ignored_legacy_lines += 1;
            }
            "SIDE" => parse_side_line(rest, &mut csv.side),
            "SIDEB" => parse_sideb_line(rest, &mut csv.sideb),
            "MAKE" => {
                let cmd = parse_make_line(line_no, rest);
                csv.make.push(cmd.clone());
                csv.steps.push(CsvStep::Make(cmd));
            }
            "DROP" => {
                let cmd = parse_drop_line(line_no, rest);
                csv.drop.push(cmd.clone());
                csv.steps.push(CsvStep::Drop(cmd));
            }
            "WAIT" => {
                let cmd = parse_wait_line(line_no, rest);
                csv.wait.push(cmd.clone());
                csv.steps.push(CsvStep::Wait(cmd));
            }
            "RECALC" => {
                csv.steps.push(CsvStep::Recalc);
            }
            other => {
                csv.parse_warnings
                    .push(format!("line {}: unknown directive '{}'", line_no, other));
            }
        }
    }

    Ok(csv)
}

fn parse_i32(fields: &[&str], idx: usize) -> i32 {
    fields
        .get(idx)
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

fn parse_u32(fields: &[&str], idx: usize) -> u32 {
    fields
        .get(idx)
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

fn opt_field(fields: &[&str], idx: usize) -> Option<String> {
    fields
        .get(idx)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_side_line(rest: &str, side: &mut SideConfig) {
    let fields: Vec<&str> = rest.split('|').collect();
    if fields.len() >= 8 {
        side.extra_gold = parse_i32(&fields, 0);
        side.extra_elixir = parse_i32(&fields, 1);
        side.extra_dark = parse_i32(&fields, 2);
        side.depo_gold = parse_i32(&fields, 3);
        side.depo_elixir = parse_i32(&fields, 4);
        side.depo_dark = parse_i32(&fields, 5);
        side.townhall_offset = parse_i32(&fields, 6);
        side.forced_side = fields[7].trim().to_string();
    }
}

fn parse_sideb_line(rest: &str, sideb: &mut SideBuildingConfig) {
    let fields: Vec<&str> = rest.split('|').collect();
    sideb.eagle = parse_i32(&fields, 0);
    sideb.inferno = parse_i32(&fields, 1);
    sideb.xbow = parse_i32(&fields, 2);
    sideb.wiztower = parse_i32(&fields, 3);
    sideb.mortar = parse_i32(&fields, 4);
    sideb.airdefense = parse_i32(&fields, 5);
    sideb.scatter = parse_i32(&fields, 6);
}

fn parse_make_line(line_no: usize, rest: &str) -> MakeCommand {
    let fields: Vec<&str> = rest.split('|').collect();
    let vector = fields
        .first()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Q".to_string());
    MakeCommand {
        line_no,
        vector,
        side: fields.get(1).unwrap_or(&"").trim().to_string(),
        drop_points: parse_u32(&fields, 2),
        add_tiles: parse_i32(&fields, 3),
        versus: fields.get(4).unwrap_or(&"").trim().to_string(),
        random_x: parse_u32(&fields, 5),
        random_y: parse_u32(&fields, 6),
        target_building: opt_field(&fields, 7),
    }
}

fn parse_drop_line(line_no: usize, rest: &str) -> DropCommand {
    let fields: Vec<&str> = rest.split('|').collect();
    let qty_spec = fields
        .get(2)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "1".to_string());
    DropCommand {
        line_no,
        vector: fields.first().unwrap_or(&"").trim().to_string(),
        index: fields.get(1).unwrap_or(&"1").trim().to_string(),
        qty_spec,
        troop_name: fields.get(3).unwrap_or(&"").trim().to_string(),
        delay_drop: fields.get(4).unwrap_or(&"0").trim().to_string(),
        delay_change: fields.get(5).unwrap_or(&"0").trim().to_string(),
        sleep_after: fields.get(6).unwrap_or(&"0").trim().to_string(),
        target_building: opt_field(&fields, 7),
    }
}

fn parse_wait_line(line_no: usize, rest: &str) -> WaitCommand {
    let fields: Vec<&str> = rest.split('|').collect();
    let ms_spec = fields.first().unwrap_or(&"0").trim().to_string();
    let break_cond = opt_field(&fields, 1);
    WaitCommand {
        line_no,
        ms_spec,
        break_cond,
    }
}

/// Parse a numeric range string like `"500-600"` or `"200"` into `(min, max)`.
pub fn parse_u64_range(spec: &str) -> (u64, u64) {
    let s = spec.trim();
    if s.is_empty() {
        return (0, 0);
    }
    if let Some((a, b)) = s.split_once('-') {
        let lo = a.trim().parse::<u64>().unwrap_or(0);
        let hi = b.trim().parse::<u64>().unwrap_or(lo);
        return (lo.min(hi), lo.max(hi));
    }
    let v = s.parse::<u64>().unwrap_or(0);
    (v, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple_csv_preserves_order_and_ranges() {
        let contents = "\
NOTE  |Test note
TRAIN |EDrag|0|0|0|0|0|0|0|7|7|8|
CCREQ | | | | | | | | |balloons|
REDLN |0|0|1|1|1|1|1|4|4|4|4|
DRPLN |0|0|2|2|2|2|2|4|4|4|4|
      |HEADER|IGNORED|
SIDE  |0|0|0|0|0|8|-15|TOP-RAND| ; inline comment
SIDEB |5|0|0|0|0|8|0|
MAKE  |O|FRONT-LEFT|10|-12|INT-EXT|3|2||
DROP  |M-N|4-7|6-8|REMAIN|50-70|27-50|15-20||
WAIT  |500-600|TH|
RECALC|
";
        let csv = parse_attack_csv_str(contents).unwrap();
        assert_eq!(csv.notes.len(), 1);
        assert_eq!(csv.ignored_legacy_lines, 4);
        assert!(csv.parse_warnings.is_empty(), "{:?}", csv.parse_warnings);
        assert_eq!(csv.side.depo_dark, 8);
        assert_eq!(csv.side.townhall_offset, -15);
        assert_eq!(csv.side.forced_side, "TOP-RAND");
        assert_eq!(csv.sideb.eagle, 5);
        assert_eq!(csv.sideb.airdefense, 8);
        assert_eq!(csv.make[0].vector, "O");
        assert_eq!(csv.make[0].add_tiles, -12);
        assert_eq!(csv.drop[0].qty_spec, "6-8");
        assert_eq!(csv.drop[0].troop_name, "REMAIN");
        assert_eq!(csv.wait[0].ms_spec, "500-600");
        assert_eq!(csv.wait[0].break_cond.as_deref(), Some("TH"));
        assert_eq!(parse_u64_range(&csv.wait[0].ms_spec), (500, 600));
        assert_eq!(csv.steps.len(), 4);
        assert!(matches!(csv.steps[0], CsvStep::Make(_)));
        assert!(matches!(csv.steps[1], CsvStep::Drop(_)));
        assert!(matches!(csv.steps[2], CsvStep::Wait(_)));
        assert!(matches!(csv.steps[3], CsvStep::Recalc));
    }

    #[test]
    fn embedded_sample_csv_parses_cleanly() {
        let csv = parse_attack_csv_str(SAMPLE_CSV_CONTENT).unwrap();
        assert_eq!(csv.ignored_legacy_lines, 0);
        assert!(csv.parse_warnings.is_empty());
        assert!(!csv.make.is_empty());
        assert!(!csv.drop.is_empty());
    }

    #[test]
    fn parse_real_edrag_loon_csv_if_present() {
        let path = Path::new("../../CSV/attack/xbebenkMod-EdragLoon.csv");
        if !path.exists() {
            return;
        }
        let csv = parse_attack_csv(path).unwrap();
        assert_eq!(csv.side.forced_side, "TOP-RAND");
        assert!(csv.make.len() >= 10);
        assert!(csv.drop.len() >= 20);
        assert!(!csv.wait.is_empty());
        assert_eq!(csv.ignored_legacy_lines, 0);
        assert!(csv.parse_warnings.is_empty(), "{:?}", csv.parse_warnings);
    }
}