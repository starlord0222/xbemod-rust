//! Lightweight per-instance localhost HTTP server for real-time telemetry & preview thumbnails.
//!
//! Binds `127.0.0.1:0` so multiple `xbemod.exe` instances can run side-by-side without
//! port collisions. Writes a discovery manifest to `%LOCALAPPDATA%\xbemod-stats\instances\`
//! and deletes it cleanly when dropped. Zero external web framework dependencies.

use crate::bot::{BotTelemetry, RunState};
use image::codecs::jpeg::JpegEncoder;
use image::ExtendedColorType;
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Static/control metadata shared between `Bot` and the live HTTP endpoint.
#[derive(Debug, Clone, Default, Serialize)]
pub struct LiveBotMeta {
    pub id: String,
    pub profile: String,
    pub pid: u32,
    pub emulator: String,
    pub instance: String,
    pub run_state: String,
    pub session_id: Option<i64>,
    pub switch_accounts: Vec<u32>,
    pub account_names: BTreeMap<String, String>,
    pub account_th_levels: BTreeMap<String, u8>,
    pub db_path: String,
    pub started_at: String,
    pub started_at_ms: u64,
}

#[derive(Serialize)]
struct DiscoveryManifest<'a> {
    id: &'a str,
    profile: &'a str,
    pid: u32,
    port: u16,
    emulator: &'a str,
    instance: &'a str,
    adb_serial: &'a str,
    started_at: &'a str,
    db_path: &'a str,
}

/// RAII guard owning the background telemetry HTTP thread and discovery manifest.
pub struct StatsServerGuard {
    shutdown: Arc<AtomicBool>,
    manifest_path: Option<PathBuf>,
    port: u16,
    handle: Option<JoinHandle<()>>,
}

impl StatsServerGuard {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn start(
        telemetry: Arc<Mutex<BotTelemetry>>,
        meta: Arc<Mutex<LiveBotMeta>>,
        control: Arc<Mutex<RunState>>,
        user_stop: Option<Arc<AtomicBool>>,
        adb_serial: &str,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;

        let manifest_path = write_manifest(&meta, port, adb_serial);
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&shutdown);

        let handle = thread::Builder::new()
            .name("xbemod-stats-http".to_string())
            .spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            handle_connection(
                                stream,
                                port,
                                &telemetry,
                                &meta,
                                &control,
                                user_stop.as_ref(),
                            );
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(50));
                        }
                        Err(e) => {
                            tracing::debug!("stats_server accept error: {}", e);
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })?;

        tracing::info!("Live stats server listening on http://127.0.0.1:{}", port);
        Ok(Self {
            shutdown,
            manifest_path,
            port,
            handle: Some(handle),
        })
    }
}

impl Drop for StatsServerGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(ref path) = self.manifest_path {
            let _ = std::fs::remove_file(path);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn instances_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("xbemod-stats").join("instances")
}

fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "profile".to_string()
    } else {
        cleaned
    }
}

fn write_manifest(meta: &Arc<Mutex<LiveBotMeta>>, port: u16, adb_serial: &str) -> Option<PathBuf> {
    let m = meta.lock().ok()?.clone();
    let dir = instances_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("Failed to create stats instances dir: {}", e);
        return None;
    }
    let path = dir.join(format!("{}-{}.json", sanitize_filename(&m.profile), m.pid));
    let manifest = DiscoveryManifest {
        id: &m.id,
        profile: &m.profile,
        pid: m.pid,
        port,
        emulator: &m.emulator,
        instance: &m.instance,
        adb_serial,
        started_at: &m.started_at,
        db_path: &m.db_path,
    };
    match serde_json::to_vec_pretty(&manifest) {
        Ok(bytes) => {
            if let Err(e) = std::fs::write(&path, bytes) {
                tracing::warn!("Failed to write stats manifest {}: {}", path.display(), e);
                return None;
            }
            Some(path)
        }
        Err(_) => None,
    }
}

fn build_live_json(
    port: u16,
    telemetry: &Arc<Mutex<BotTelemetry>>,
    meta: &Arc<Mutex<LiveBotMeta>>,
) -> String {
    let m = meta.lock().map(|g| g.clone()).unwrap_or_default();
    let t = telemetry.lock().map(|g| g.clone()).unwrap_or_default();

    let (rg, re, rd) = t.attack_report.hourly_rates(t.session_elapsed_secs);
    let (ag, ae, ad) = t.attack_report.avg_loot();

    let recent_entries: Vec<_> = t
        .attack_report
        .entries
        .iter()
        .rev()
        .take(20)
        .map(|e| {
            json!({
                "index": e.index,
                "account": e.account,
                "time_hhmm": e.time_hhmm,
                "timestamp": e.timestamp,
                "duration_secs": e.duration_secs,
                "searches": e.searches,
                "mode": e.strategy,
                "units_deployed": e.units_deployed,
                "gained_gold": e.gained_loot.gold,
                "gained_elixir": e.gained_loot.elixir,
                "gained_dark": e.gained_loot.dark,
                "bonus_gold": e.bonus_loot.gold,
                "bonus_elixir": e.bonus_loot.elixir,
                "bonus_dark": e.bonus_loot.dark,
                "stars": e.stars,
                "destruction_pct": e.destruction_pct,
                "won": e.won,
                "end_reason": e.end_reason,
            })
        })
        .collect();

    let accounts_json: Vec<_> = t
        .accounts
        .iter()
        .map(|a| {
            let vr = a.village_report.as_ref().map(|r| {
                json!({
                    "gold": r.gold,
                    "elixir": r.elixir,
                    "dark": r.dark,
                    "gems": r.gems,
                    "free_builders": r.free_builders,
                    "total_builders": r.total_builders,
                    "ok": r.ok,
                })
            });
            json!({
                "slot": a.slot,
                "display_name": m.account_names.get(&a.slot.to_string()),
                "is_excluded": a.is_excluded,
                "exclude_reason": a.exclude_reason,
                "town_hall_level": a.town_hall_level.or_else(|| m.account_th_levels.get(&a.slot.to_string()).copied()),
                "village_report": vr,
                "gain_gold": a.gain_gold,
                "gain_elixir": a.gain_elixir,
                "gain_dark": a.gain_dark,
                "attacks": a.attacks,
                "wins": a.wins,
                "spent_gold": a.spent_gold,
                "spent_elixir": a.spent_elixir,
                "spent_dark": a.spent_dark,
                "upgrades_started": a.upgrades_started,
                "donated_items": a.donated_items,
                "last_seen_epoch_secs": a.last_seen_epoch_secs,
                "capital": {
                    "cc_gold": a.capital.cc_gold,
                    "cc_medal": a.capital.cc_medal,
                    "cc_trophy": a.capital.cc_trophy,
                    "cc_gold_gain": a.capital.cc_gold_gain,
                    "battles_done": a.capital.battles_done,
                    "remain_attacks": a.capital.remain_attacks,
                    "total_miners_deployed": a.capital.total_miners_deployed,
                    "total_frosts_cast": a.capital.total_frosts_cast,
                    "last_status": a.capital.last_status,
                    "last_raid_epoch_secs": a.capital.last_raid_epoch_secs,
                },
                "clan_games": {
                    "last_score": a.clan_games.last_score,
                    "score_limit": a.clan_games.score_limit,
                    "last_status": a.clan_games.last_status,
                    "reward_claimed": a.clan_games.reward_claimed,
                    "last_updated_epoch_secs": a.clan_games.last_updated_epoch_secs,
                },
            })
        })
        .collect();

    let village_json = t.village_report.as_ref().map(|r| {
        json!({
            "gold": r.gold,
            "elixir": r.elixir,
            "dark": r.dark,
            "gems": r.gems,
            "free_builders": r.free_builders,
            "total_builders": r.total_builders,
            "ok": r.ok,
        })
    });

    let updated_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let live_elapsed_secs = if m.started_at_ms > 0 {
        updated_at_ms.saturating_sub(m.started_at_ms) / 1000
    } else {
        t.session_elapsed_secs
    };

    json!({
        "id": m.id,
        "profile": m.profile,
        "pid": m.pid,
        "port": port,
        "emulator": m.emulator,
        "instance": m.instance,
        "adb_serial": t.adb_serial,
        "run_state": m.run_state,
        "session_id": m.session_id,
        "step_label": t.step_label,
        "session_elapsed_secs": live_elapsed_secs,
        "active_account": t.active_account,
        "account_index": t.account_index,
        "account_total": t.account_total,
        "switch_accounts": m.switch_accounts,
        "account_names": m.account_names,
        "account_th_levels": m.account_th_levels,
        "town_hall_level": t.town_hall_level,
        "preview_seq": t.preview_seq,
        "has_preview": t.preview_rgba.is_some(),
        "village_report": village_json,
        "attack_summary": {
            "total_attacks": t.attack_report.total_attacks,
            "total_wins": t.attack_report.total_wins,
            "total_searches": t.attack_report.total_searches,
            "total_gold": t.attack_report.total_gold,
            "total_elixir": t.attack_report.total_elixir,
            "total_dark": t.attack_report.total_dark,
            "total_bonus_gold": t.attack_report.total_bonus_gold,
            "total_bonus_elixir": t.attack_report.total_bonus_elixir,
            "total_bonus_dark": t.attack_report.total_bonus_dark,
            "avg_gold": ag,
            "avg_elixir": ae,
            "avg_dark": ad,
            "avg_stars": t.attack_report.avg_stars(),
            "avg_pct": t.attack_report.avg_pct(),
            "rate_gold_hr": rg,
            "rate_elixir_hr": re,
            "rate_dark_hr": rd,
            "recent_entries": recent_entries,
        },
        "accounts": accounts_json,
        "db_path": m.db_path,
        "started_at": m.started_at,
        "started_at_ms": m.started_at_ms,
        "updated_at_ms": updated_at_ms,
    })
    .to_string()
}

fn encode_preview_jpeg(telemetry: &Arc<Mutex<BotTelemetry>>) -> Option<(u64, Vec<u8>)> {
    let (seq, w, h, rgba) = {
        let g = telemetry.lock().ok()?;
        let (w, h, bytes) = g.preview_rgba.as_ref()?;
        (g.preview_seq, *w, *h, bytes.clone())
    };
    let expected = (w as usize) * (h as usize) * 4;
    if w == 0 || h == 0 || rgba.len() < expected {
        return None;
    }
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in rgba[..expected].chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Vec::with_capacity(256 * 1024);
    let mut enc = JpegEncoder::new_with_quality(&mut out, 88);
    enc.encode(&rgb, w, h, ExtendedColorType::Rgb8).ok()?;
    Some((seq, out))
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, String)],
) {
    let mut header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        status,
        content_type,
        body.len()
    );
    for (k, v) in extra_headers {
        header.push_str(&format!("{}: {}\r\n", k, v));
    }
    header.push_str("\r\n");
    let _ = stream.write_all(header.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() >= 16 * 1024 {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let mut parts = header_text.lines().next().unwrap_or_default().split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let raw_path = parts.next().unwrap_or_default();
    let path = raw_path.split('?').next().unwrap_or(raw_path).to_string();

    let content_length = header_text
        .lines()
        .skip(1)
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0)
        .min(64 * 1024);

    let body_start = header_end + 4;
    while buf.len().saturating_sub(body_start) < content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body = buf[body_start..buf.len().min(body_start + content_length)].to_vec();
    Some((method, path, body))
}

fn handle_control(
    stream: &mut TcpStream,
    body: &[u8],
    meta: &Arc<Mutex<LiveBotMeta>>,
    control: &Arc<Mutex<RunState>>,
    user_stop: Option<&Arc<AtomicBool>>,
) {
    let parsed: serde_json::Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => {
            write_response(
                stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false,"error":"Invalid JSON body"}"#,
                &[],
            );
            return;
        }
    };
    let action = parsed.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let next_state = match action {
        "pause" => (RunState::Paused, "paused"),
        "resume" => (RunState::Running, "running"),
        "stop" => (RunState::Stopped, "stopping"),
        _ => {
            write_response(
                stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false,"error":"action must be pause, resume, or stop"}"#,
                &[],
            );
            return;
        }
    };

    {
        let mut ctrl = match control.lock() {
            Ok(g) => g,
            Err(_) => {
                write_response(
                    stream,
                    "500 Internal Server Error",
                    "application/json",
                    br#"{"ok":false,"error":"Control lock poisoned"}"#,
                    &[],
                );
                return;
            }
        };
        if *ctrl == RunState::Stopped && next_state.0 != RunState::Stopped {
            write_response(
                stream,
                "409 Conflict",
                "application/json",
                br#"{"ok":false,"error":"Bot is already stopped"}"#,
                &[],
            );
            return;
        }
        if next_state.0 == RunState::Stopped {
            if let Some(flag) = user_stop {
                flag.store(true, Ordering::SeqCst);
            }
        }
        *ctrl = next_state.0;
    }

    if let Ok(mut m) = meta.lock() {
        m.run_state = next_state.1.to_string();
    }
    tracing::info!("Remote control action received: {}", action);
    let resp = json!({
        "ok": true,
        "action": action,
        "run_state": next_state.1,
    })
    .to_string();
    write_response(stream, "200 OK", "application/json", resp.as_bytes(), &[]);
}

fn handle_connection(
    mut stream: TcpStream,
    port: u16,
    telemetry: &Arc<Mutex<BotTelemetry>>,
    meta: &Arc<Mutex<LiveBotMeta>>,
    control: &Arc<Mutex<RunState>>,
    user_stop: Option<&Arc<AtomicBool>>,
) {
    let Some((method, path, body)) = read_http_request(&mut stream) else {
        return;
    };

    if method == "POST" && path == "/api/control" {
        handle_control(&mut stream, &body, meta, control, user_stop);
        return;
    }

    if method != "GET" {
        write_response(&mut stream, "405 Method Not Allowed", "text/plain", b"Method Not Allowed", &[]);
        return;
    }

    match path.as_str() {
        "/api/live" => {
            let body = build_live_json(port, telemetry, meta);
            write_response(&mut stream, "200 OK", "application/json", body.as_bytes(), &[]);
        }
        "/api/preview" => match encode_preview_jpeg(telemetry) {
            Some((seq, jpeg)) => {
                write_response(
                    &mut stream,
                    "200 OK",
                    "image/jpeg",
                    &jpeg,
                    &[("X-Preview-Seq", seq.to_string())],
                );
            }
            None => {
                write_response(&mut stream, "204 No Content", "text/plain", b"", &[]);
            }
        },
        "/health" => {
            write_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#, &[]);
        }
        "/api/control" => {
            write_response(&mut stream, "405 Method Not Allowed", "text/plain", b"Method Not Allowed", &[]);
        }
        _ => {
            write_response(&mut stream, "404 Not Found", "text/plain", b"Not Found", &[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_get(port: u16, path: &str) -> Vec<u8> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let req = format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", path);
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        out
    }

    fn http_post(port: u16, path: &str, body: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let req = format!(
            "POST {} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            path,
            body.len(),
            body
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn live_and_preview_endpoints_work_and_cleanup_manifest() {
        let telemetry = Arc::new(Mutex::new(BotTelemetry {
            step_label: "Attacking".to_string(),
            session_elapsed_secs: 42,
            preview_seq: 3,
            ..Default::default()
        }));
        let meta = Arc::new(Mutex::new(LiveBotMeta {
            id: format!("test-{}", std::process::id()),
            profile: "test_profile".to_string(),
            pid: std::process::id(),
            emulator: "BlueStacks5".to_string(),
            instance: "Pie64".to_string(),
            run_state: "running".to_string(),
            started_at: "2026-12-31 22:00:00".to_string(),
            ..Default::default()
        }));
        let control = Arc::new(Mutex::new(RunState::Running));
        let user_stop = Arc::new(AtomicBool::new(false));

        let guard = StatsServerGuard::start(
            Arc::clone(&telemetry),
            Arc::clone(&meta),
            Arc::clone(&control),
            Some(Arc::clone(&user_stop)),
            "127.0.0.1:5555",
        )
        .expect("start stats server");
        let port = guard.port();
        let manifest_path = guard.manifest_path.clone().expect("manifest path");
        assert!(manifest_path.exists());

        let live_raw = String::from_utf8(http_get(port, "/api/live")).unwrap();
        assert!(live_raw.contains("200 OK"));
        assert!(live_raw.contains("\"step_label\":\"Attacking\""));

        let no_preview = String::from_utf8(http_get(port, "/api/preview")).unwrap();
        assert!(no_preview.contains("204 No Content"));

        {
            let mut t = telemetry.lock().unwrap();
            t.preview_rgba = Some((2, 2, vec![255u8; 2 * 2 * 4]));
        }
        let preview_raw = http_get(port, "/api/preview");
        let head = String::from_utf8_lossy(&preview_raw[..preview_raw.len().min(160)]);
        assert!(head.contains("200 OK"));
        assert!(head.contains("image/jpeg"));
        assert!(head.contains("X-Preview-Seq: 3"));

        let bad = http_post(port, "/api/control", r#"{"action":"bogus"}"#);
        assert!(bad.contains("400 Bad Request"));

        let paused = http_post(port, "/api/control", r#"{"action":"pause"}"#);
        assert!(paused.contains("200 OK"));
        assert_eq!(*control.lock().unwrap(), RunState::Paused);
        assert_eq!(meta.lock().unwrap().run_state, "paused");
        assert!(!user_stop.load(Ordering::SeqCst));

        let resumed = http_post(port, "/api/control", r#"{"action":"resume"}"#);
        assert!(resumed.contains("200 OK"));
        assert_eq!(*control.lock().unwrap(), RunState::Running);
        assert_eq!(meta.lock().unwrap().run_state, "running");

        let stopped = http_post(port, "/api/control", r#"{"action":"stop"}"#);
        assert!(stopped.contains("200 OK"));
        assert_eq!(*control.lock().unwrap(), RunState::Stopped);
        assert_eq!(meta.lock().unwrap().run_state, "stopping");
        assert!(user_stop.load(Ordering::SeqCst));

        let conflict = http_post(port, "/api/control", r#"{"action":"resume"}"#);
        assert!(conflict.contains("409 Conflict"));

        drop(guard);
        assert!(!manifest_path.exists());
    }
}
