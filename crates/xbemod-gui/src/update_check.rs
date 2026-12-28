//! Lightweight, non-blocking GitHub Releases update checker (uses Windows built-in `curl.exe`).

use eframe::egui;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/xbebenk/xbemod-rust/releases/latest";
const REPO_URL_PREFIX: &str = "https://github.com/xbebenk/xbemod-rust/";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckStatus {
    Idle,
    Checking,
    UpToDate(String),
    Available(ReleaseInfo),
    Error(String),
}

/// Parse a version tag like `"v0.5.4"`, `"0.5.10"`, or `"v1.2.3-rc1"` into `(major, minor, patch)`.
pub fn parse_semver(tag: &str) -> Option<(u32, u32, u32)> {
    let trimmed = tag.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

/// Returns `true` when `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Fetch latest published GitHub release synchronously via `curl.exe`.
pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let mut cmd = Command::new("curl.exe");
    cmd.args([
        "-sS",
        "-L",
        "--max-time",
        "8",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        &format!("User-Agent: xbemod/{}", env!("CARGO_PKG_VERSION")),
        LATEST_RELEASE_API,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to run curl.exe: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("curl.exe exited with {}", output.status)
        } else {
            stderr
        });
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Invalid GitHub API JSON: {e}"))?;
    let tag_name = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing tag_name in release response".to_string())?
        .to_string();
    let html_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|u| u.starts_with(REPO_URL_PREFIX))
        .ok_or_else(|| "Missing or unexpected html_url in release response".to_string())?
        .to_string();
    let body = val
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    Ok(ReleaseInfo {
        tag_name,
        html_url,
        body,
    })
}

pub struct UpdateCheckerState {
    pub status: UpdateCheckStatus,
    auto_started: bool,
    rx: Option<Receiver<Result<ReleaseInfo, String>>>,
}

impl Default for UpdateCheckerState {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdateCheckerState {
    pub fn new() -> Self {
        Self {
            status: UpdateCheckStatus::Idle,
            auto_started: false,
            rx: None,
        }
    }

    pub fn maybe_start_initial(&mut self, ctx: &egui::Context) {
        if !self.auto_started {
            self.auto_started = true;
            self.start_check(ctx);
        }
    }

    pub fn start_check(&mut self, ctx: &egui::Context) {
        if matches!(self.status, UpdateCheckStatus::Checking) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let repaint_ctx = ctx.clone();
        self.status = UpdateCheckStatus::Checking;
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let res = fetch_latest_release();
            let _ = tx.send(res);
            repaint_ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(info)) => {
                self.rx = None;
                let current = env!("CARGO_PKG_VERSION");
                if is_newer_version(current, &info.tag_name) {
                    tracing::info!(
                        "Update available: v{} -> {} ({})",
                        current,
                        info.tag_name,
                        info.html_url
                    );
                    self.status = UpdateCheckStatus::Available(info);
                } else {
                    tracing::debug!(
                        "Update check: up to date (current=v{}, latest={})",
                        current,
                        info.tag_name
                    );
                    self.status = UpdateCheckStatus::UpToDate(info.tag_name);
                }
            }
            Ok(Err(err)) => {
                self.rx = None;
                tracing::debug!("Update check failed: {}", err);
                self.status = UpdateCheckStatus::Error(err);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                self.status = UpdateCheckStatus::Error("Update check worker exited".to_string());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub fn available_badge(&self) -> Option<&str> {
        match &self.status {
            UpdateCheckStatus::Available(info) => Some(info.tag_name.as_str()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semver_handles_v_prefix_and_suffix() {
        assert_eq!(parse_semver("v0.5.4"), Some((0, 5, 4)));
        assert_eq!(parse_semver("0.5.10"), Some((0, 5, 10)));
        assert_eq!(parse_semver("V1.2.3-rc1+build4"), Some((1, 2, 3)));
        assert_eq!(parse_semver("invalid"), None);
    }

    #[test]
    fn is_newer_version_compares_numeric_segments() {
        assert!(is_newer_version("0.5.4", "v0.5.5"));
        assert!(is_newer_version("0.5.4", "v0.5.10"));
        assert!(is_newer_version("0.5.9", "v0.6.0"));
        assert!(is_newer_version("0.9.9", "v1.0.0"));
        assert!(!is_newer_version("0.5.4", "v0.5.4"));
        assert!(!is_newer_version("0.5.4", "v0.5.3"));
        assert!(!is_newer_version("0.5.4", "bad-tag"));
    }
}