//! SQLite persistence for Clash of Clans account, attack, village, and event stats.
//!
//! Designed for Google Drive safety (`journal_mode = DELETE`, `synchronous = FULL`)
//! and safe concurrent writes from multiple `xbemod.exe` instances on the same PC
//! (`busy_timeout = 5000` + bounded retry on transient busy/locked errors).
//! Every write is non-fatal: failures log a warning and never abort the bot loop.

use crate::attack::report::AttackReportEntry;
use crate::auto_upgrade::models::ResourceType;
use crate::capital::CapitalReport;
use crate::village::report::VillageReport;
use rusqlite::{params, Connection, ErrorCode};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const RETRY_DELAYS_MS: [u64; 4] = [50, 150, 300, 600];

pub(crate) fn local_now_timestamp() -> String {
    crate::attack::report::local_time_strings().1
}

/// Thread-safe handle to the shared SQLite stats database.
#[derive(Clone)]
pub struct StatsStore {
    db_path: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for StatsStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatsStore")
            .field("db_path", &self.db_path)
            .finish()
    }
}

fn is_retryable(err: &rusqlite::Error) -> bool {
    match err {
        rusqlite::Error::SqliteFailure(e, _) => {
            matches!(e.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        }
        _ => false,
    }
}

fn with_retry<T>(mut op: impl FnMut() -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    let mut last_err = None;
    for attempt in 0..=RETRY_DELAYS_MS.len() {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if is_retryable(&e) && attempt < RETRY_DELAYS_MS.len() => {
                thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt]));
                last_err = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.expect("retry loop exhausted without error"))
}

fn configure_and_migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    // Google Drive sync safe: classic rollback journal avoids -wal/-shm sidecar drift.
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = DELETE;
        PRAGMA synchronous = FULL;
        PRAGMA foreign_keys = ON;

        CREATE TABLE IF NOT EXISTS accounts (
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            display_name TEXT,
            town_hall_level INTEGER,
            is_excluded INTEGER NOT NULL DEFAULT 0,
            exclude_reason TEXT,
            last_gold INTEGER,
            last_elixir INTEGER,
            last_dark INTEGER,
            last_gems INTEGER,
            free_builders INTEGER,
            total_builders INTEGER,
            last_cc_gold INTEGER,
            last_cc_medal INTEGER,
            last_cc_trophy INTEGER,
            last_cc_remain_attacks INTEGER,
            last_cc_status TEXT,
            last_cg_score INTEGER,
            last_cg_limit INTEGER,
            last_cg_status TEXT,
            cg_reward_claimed INTEGER NOT NULL DEFAULT 0,
            total_spent_gold INTEGER NOT NULL DEFAULT 0,
            total_spent_elixir INTEGER NOT NULL DEFAULT 0,
            total_spent_dark INTEGER NOT NULL DEFAULT 0,
            total_upgrades_started INTEGER NOT NULL DEFAULT 0,
            total_donated_items INTEGER NOT NULL DEFAULT 0,
            last_seen_at TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (profile_name, slot)
        );

        CREATE TABLE IF NOT EXISTS account_meta (
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            alias TEXT,
            notes TEXT,
            color_tag TEXT,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (profile_name, slot)
        );

        CREATE TABLE IF NOT EXISTS sessions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            profile_name TEXT NOT NULL,
            emulator TEXT NOT NULL,
            instance TEXT NOT NULL,
            adb_serial TEXT NOT NULL DEFAULT '',
            started_at TEXT NOT NULL,
            ended_at TEXT,
            elapsed_secs INTEGER NOT NULL DEFAULT 0,
            stop_reason TEXT,
            is_fatal INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'running'
        );

        CREATE TABLE IF NOT EXISTS attacks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            attack_index INTEGER NOT NULL,
            timestamp TEXT NOT NULL,
            duration_secs INTEGER NOT NULL,
            searches INTEGER NOT NULL,
            mode TEXT NOT NULL,
            units_deployed INTEGER NOT NULL,
            target_gold INTEGER NOT NULL,
            target_elixir INTEGER NOT NULL,
            target_dark INTEGER NOT NULL,
            gained_gold INTEGER NOT NULL,
            gained_elixir INTEGER NOT NULL,
            gained_dark INTEGER NOT NULL,
            bonus_gold INTEGER NOT NULL,
            bonus_elixir INTEGER NOT NULL,
            bonus_dark INTEGER NOT NULL,
            stars INTEGER NOT NULL,
            destruction_pct INTEGER,
            won INTEGER,
            end_reason TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT 'live'
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_attacks_dedupe
            ON attacks(profile_name, slot, timestamp, duration_secs, gained_gold, gained_elixir, gained_dark);
        CREATE INDEX IF NOT EXISTS idx_attacks_profile_ts
            ON attacks(profile_name, slot, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_attacks_ts
            ON attacks(timestamp DESC);

        CREATE TABLE IF NOT EXISTS village_snapshots (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            gold INTEGER NOT NULL,
            elixir INTEGER NOT NULL,
            dark INTEGER NOT NULL,
            gems INTEGER NOT NULL,
            free_builders INTEGER NOT NULL,
            total_builders INTEGER NOT NULL,
            town_hall_level INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_village_profile_ts
            ON village_snapshots(profile_name, slot, recorded_at DESC);

        CREATE TABLE IF NOT EXISTS upgrade_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            resource_type TEXT NOT NULL,
            cost INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_upgrades_profile_ts
            ON upgrade_events(profile_name, slot, recorded_at DESC);

        CREATE TABLE IF NOT EXISTS donation_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            items_count INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_donations_profile_ts
            ON donation_events(profile_name, slot, recorded_at DESC);

        CREATE TABLE IF NOT EXISTS capital_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            event_type TEXT NOT NULL,
            cc_gold INTEGER,
            cc_medal INTEGER,
            cc_trophy INTEGER,
            cc_gold_gain INTEGER NOT NULL DEFAULT 0,
            miners_deployed INTEGER NOT NULL DEFAULT 0,
            frosts_cast INTEGER NOT NULL DEFAULT 0,
            remain_attacks INTEGER,
            status TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_capital_profile_ts
            ON capital_events(profile_name, slot, recorded_at DESC);

        CREATE TABLE IF NOT EXISTS clan_games_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
            profile_name TEXT NOT NULL,
            slot INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            score INTEGER,
            score_limit INTEGER,
            status TEXT,
            reward_claimed INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_cg_profile_ts
            ON clan_games_events(profile_name, slot, recorded_at DESC);
        "#,
    )?;
    Ok(())
}

impl StatsStore {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let db_path = path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&db_path)?;
        with_retry(|| configure_and_migrate(&conn))?;
        Ok(Self {
            db_path,
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    fn exec(&self, label: &str, f: impl FnMut(&Connection) -> rusqlite::Result<()>) {
        let mut f = f;
        let Ok(guard) = self.conn.lock() else {
            tracing::warn!("StatsStore mutex poisoned during {}", label);
            return;
        };
        if let Err(e) = with_retry(|| f(&guard)) {
            tracing::warn!("StatsStore {} failed: {}", label, e);
        }
    }

    pub fn start_session(
        &self,
        profile_name: &str,
        emulator: &str,
        instance: &str,
        adb_serial: &str,
    ) -> Option<i64> {
        let now = local_now_timestamp();
        let Ok(guard) = self.conn.lock() else {
            return None;
        };
        match with_retry(|| {
            guard.execute(
                "INSERT INTO sessions (profile_name, emulator, instance, adb_serial, started_at, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'running')",
                params![profile_name, emulator, instance, adb_serial, now],
            )?;
            Ok(guard.last_insert_rowid())
        }) {
            Ok(id) => Some(id),
            Err(e) => {
                tracing::warn!("StatsStore start_session failed: {}", e);
                None
            }
        }
    }

    pub fn finish_session(
        &self,
        session_id: i64,
        elapsed_secs: u64,
        reason: &str,
        is_fatal: bool,
    ) {
        let now = local_now_timestamp();
        let status = if is_fatal { "crashed" } else { "stopped" };
        self.exec("finish_session", |conn| {
            conn.execute(
                "UPDATE sessions
                 SET ended_at = ?1, elapsed_secs = ?2, stop_reason = ?3, is_fatal = ?4, status = ?5
                 WHERE id = ?6",
                params![now, elapsed_secs as i64, reason, is_fatal as i32, status, session_id],
            )?;
            Ok(())
        });
    }

    pub fn upsert_account_metadata(
        &self,
        profile_name: &str,
        slot: u32,
        display_name: Option<&str>,
        town_hall_level: Option<u8>,
        cc_gold: Option<u64>,
    ) {
        let now = local_now_timestamp();
        let name = display_name.map(str::trim).filter(|s| !s.is_empty());
        let th = town_hall_level.filter(|&v| v > 0).map(|v| v as i64);
        let cc = cc_gold.map(|v| v as i64);
        self.exec("upsert_account_metadata", |conn| {
            conn.execute(
                "INSERT INTO accounts (profile_name, slot, display_name, town_hall_level, last_cc_gold, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(profile_name, slot) DO UPDATE SET
                    display_name = COALESCE(excluded.display_name, accounts.display_name),
                    town_hall_level = COALESCE(excluded.town_hall_level, accounts.town_hall_level),
                    last_cc_gold = COALESCE(excluded.last_cc_gold, accounts.last_cc_gold),
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, name, th, cc, now],
            )?;
            Ok(())
        });
    }

    pub fn record_account_exclusion(
        &self,
        profile_name: &str,
        slot: u32,
        is_excluded: bool,
        reason: Option<&str>,
    ) {
        let now = local_now_timestamp();
        self.exec("record_account_exclusion", |conn| {
            conn.execute(
                "INSERT INTO accounts (profile_name, slot, is_excluded, exclude_reason, last_seen_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT(profile_name, slot) DO UPDATE SET
                    is_excluded = excluded.is_excluded,
                    exclude_reason = excluded.exclude_reason,
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, is_excluded as i32, reason, now],
            )?;
            Ok(())
        });
    }

    pub fn record_attack(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        entry: &AttackReportEntry,
    ) {
        let now = local_now_timestamp();
        let won_int: Option<i32> = entry.won.map(|w| if w { 1 } else { 0 });
        let pct_int: Option<i32> = entry.destruction_pct.map(|p| p as i32);
        self.exec("record_attack", |conn| {
            conn.execute(
                "INSERT OR IGNORE INTO attacks (
                    session_id, profile_name, slot, attack_index, timestamp,
                    duration_secs, searches, mode, units_deployed,
                    target_gold, target_elixir, target_dark,
                    gained_gold, gained_elixir, gained_dark,
                    bonus_gold, bonus_elixir, bonus_dark,
                    stars, destruction_pct, won, end_reason, source
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9,
                    ?10, ?11, ?12,
                    ?13, ?14, ?15,
                    ?16, ?17, ?18,
                    ?19, ?20, ?21, ?22, 'live'
                )",
                params![
                    session_id,
                    profile_name,
                    slot as i64,
                    entry.index as i64,
                    entry.timestamp,
                    entry.duration_secs as i64,
                    entry.searches as i64,
                    entry.strategy,
                    entry.units_deployed as i64,
                    entry.target_loot.gold as i64,
                    entry.target_loot.elixir as i64,
                    entry.target_loot.dark as i64,
                    entry.gained_loot.gold as i64,
                    entry.gained_loot.elixir as i64,
                    entry.gained_loot.dark as i64,
                    entry.bonus_loot.gold as i64,
                    entry.bonus_loot.elixir as i64,
                    entry.bonus_loot.dark as i64,
                    entry.stars as i32,
                    pct_int,
                    won_int,
                    entry.end_reason,
                ],
            )?;
            conn.execute(
                "INSERT INTO accounts (profile_name, slot, last_seen_at, updated_at)
                 VALUES (?1, ?2, ?3, ?3)
                 ON CONFLICT(profile_name, slot) DO UPDATE SET
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, now],
            )?;
            Ok(())
        });
    }

    pub fn record_village_snapshot(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        report: &VillageReport,
        town_hall_level: Option<u8>,
    ) {
        let now = local_now_timestamp();
        let th = town_hall_level.filter(|&v| v > 0).map(|v| v as i64);
        self.exec("record_village_snapshot", |conn| {
            conn.execute(
                "INSERT INTO village_snapshots (
                    session_id, profile_name, slot, recorded_at,
                    gold, elixir, dark, gems, free_builders, total_builders, town_hall_level
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    session_id,
                    profile_name,
                    slot as i64,
                    now,
                    report.gold as i64,
                    report.elixir as i64,
                    report.dark as i64,
                    report.gems as i64,
                    report.free_builders as i64,
                    report.total_builders as i64,
                    th,
                ],
            )?;
            conn.execute(
                "INSERT INTO accounts (
                    profile_name, slot, town_hall_level,
                    last_gold, last_elixir, last_dark, last_gems,
                    free_builders, total_builders, last_seen_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
                ON CONFLICT(profile_name, slot) DO UPDATE SET
                    town_hall_level = COALESCE(excluded.town_hall_level, accounts.town_hall_level),
                    last_gold = excluded.last_gold,
                    last_elixir = excluded.last_elixir,
                    last_dark = excluded.last_dark,
                    last_gems = excluded.last_gems,
                    free_builders = excluded.free_builders,
                    total_builders = excluded.total_builders,
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![
                    profile_name,
                    slot as i64,
                    th,
                    report.gold as i64,
                    report.elixir as i64,
                    report.dark as i64,
                    report.gems as i64,
                    report.free_builders as i64,
                    report.total_builders as i64,
                    now,
                ],
            )?;
            Ok(())
        });
    }

    pub fn record_upgrade(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        resource: ResourceType,
        cost: u64,
    ) {
        let now = local_now_timestamp();
        let (res_name, sg, se, sd) = match resource {
            ResourceType::Gold => ("Gold", cost as i64, 0i64, 0i64),
            ResourceType::Elixir => ("Elixir", 0i64, cost as i64, 0i64),
            ResourceType::DarkElixir => ("DarkElixir", 0i64, 0i64, cost as i64),
            ResourceType::Gem => ("Gem", 0i64, 0i64, 0i64),
            ResourceType::Unknown => ("Unknown", 0i64, 0i64, 0i64),
        };
        self.exec("record_upgrade", |conn| {
            conn.execute(
                "INSERT INTO upgrade_events (session_id, profile_name, slot, recorded_at, resource_type, cost)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![session_id, profile_name, slot as i64, now, res_name, cost as i64],
            )?;
            conn.execute(
                "INSERT INTO accounts (
                    profile_name, slot, total_spent_gold, total_spent_elixir, total_spent_dark,
                    total_upgrades_started, last_seen_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)
                ON CONFLICT(profile_name, slot) DO UPDATE SET
                    total_spent_gold = accounts.total_spent_gold + excluded.total_spent_gold,
                    total_spent_elixir = accounts.total_spent_elixir + excluded.total_spent_elixir,
                    total_spent_dark = accounts.total_spent_dark + excluded.total_spent_dark,
                    total_upgrades_started = accounts.total_upgrades_started + 1,
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, sg, se, sd, now],
            )?;
            Ok(())
        });
    }

    pub fn record_donation(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        items: u64,
    ) {
        if items == 0 {
            return;
        }
        let now = local_now_timestamp();
        self.exec("record_donation", |conn| {
            conn.execute(
                "INSERT INTO donation_events (session_id, profile_name, slot, recorded_at, items_count)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![session_id, profile_name, slot as i64, now, items as i64],
            )?;
            conn.execute(
                "INSERT INTO accounts (profile_name, slot, total_donated_items, last_seen_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)
                 ON CONFLICT(profile_name, slot) DO UPDATE SET
                    total_donated_items = accounts.total_donated_items + excluded.total_donated_items,
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, items as i64, now],
            )?;
            Ok(())
        });
    }

    pub fn record_capital_hud(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        cc_gold: Option<u64>,
        cc_medal: Option<u64>,
        cc_trophy: Option<u64>,
    ) {
        if cc_gold.is_none() && cc_medal.is_none() && cc_trophy.is_none() {
            return;
        }
        let now = local_now_timestamp();
        let g = cc_gold.map(|v| v as i64);
        let m = cc_medal.map(|v| v as i64);
        let t = cc_trophy.map(|v| v as i64);
        self.exec("record_capital_hud", |conn| {
            conn.execute(
                "INSERT INTO capital_events (
                    session_id, profile_name, slot, recorded_at, event_type,
                    cc_gold, cc_medal, cc_trophy
                ) VALUES (?1, ?2, ?3, ?4, 'hud', ?5, ?6, ?7)",
                params![session_id, profile_name, slot as i64, now, g, m, t],
            )?;
            conn.execute(
                "INSERT INTO accounts (
                    profile_name, slot, last_cc_gold, last_cc_medal, last_cc_trophy, last_seen_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
                ON CONFLICT(profile_name, slot) DO UPDATE SET
                    last_cc_gold = COALESCE(excluded.last_cc_gold, accounts.last_cc_gold),
                    last_cc_medal = COALESCE(excluded.last_cc_medal, accounts.last_cc_medal),
                    last_cc_trophy = COALESCE(excluded.last_cc_trophy, accounts.last_cc_trophy),
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, g, m, t, now],
            )?;
            Ok(())
        });
    }

    pub fn record_capital_battle(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        miners_deployed: u32,
        frosts_cast: u32,
        remain_after: Option<u8>,
    ) {
        let now = local_now_timestamp();
        let rem = remain_after.map(|r| r as i64);
        self.exec("record_capital_battle", |conn| {
            conn.execute(
                "INSERT INTO capital_events (
                    session_id, profile_name, slot, recorded_at, event_type,
                    miners_deployed, frosts_cast, remain_attacks, status
                ) VALUES (?1, ?2, ?3, ?4, 'battle', ?5, ?6, ?7, 'Raiding')",
                params![
                    session_id,
                    profile_name,
                    slot as i64,
                    now,
                    miners_deployed as i64,
                    frosts_cast as i64,
                    rem,
                ],
            )?;
            conn.execute(
                "INSERT INTO accounts (
                    profile_name, slot, last_cc_remain_attacks, last_cc_status, last_seen_at, updated_at
                ) VALUES (?1, ?2, ?3, 'Raiding', ?4, ?4)
                ON CONFLICT(profile_name, slot) DO UPDATE SET
                    last_cc_remain_attacks = COALESCE(excluded.last_cc_remain_attacks, accounts.last_cc_remain_attacks),
                    last_cc_status = excluded.last_cc_status,
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, rem, now],
            )?;
            Ok(())
        });
    }

    pub fn record_capital_outcome(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        status: &str,
        remain_attacks: Option<u8>,
        cc_gold_gain: u64,
        latest: Option<&CapitalReport>,
    ) {
        let now = local_now_timestamp();
        let g = latest.and_then(|r| r.cc_gold.value).map(|v| v as i64);
        let m = latest.and_then(|r| r.cc_medal.value).map(|v| v as i64);
        let t = latest.and_then(|r| r.cc_trophy.value).map(|v| v as i64);
        let rem = remain_attacks.map(|r| r as i64);
        self.exec("record_capital_outcome", |conn| {
            conn.execute(
                "INSERT INTO capital_events (
                    session_id, profile_name, slot, recorded_at, event_type,
                    cc_gold, cc_medal, cc_trophy, cc_gold_gain, remain_attacks, status
                ) VALUES (?1, ?2, ?3, ?4, 'outcome', ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    session_id,
                    profile_name,
                    slot as i64,
                    now,
                    g,
                    m,
                    t,
                    cc_gold_gain as i64,
                    rem,
                    status,
                ],
            )?;
            conn.execute(
                "INSERT INTO accounts (
                    profile_name, slot, last_cc_gold, last_cc_medal, last_cc_trophy,
                    last_cc_remain_attacks, last_cc_status, last_seen_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
                ON CONFLICT(profile_name, slot) DO UPDATE SET
                    last_cc_gold = COALESCE(excluded.last_cc_gold, accounts.last_cc_gold),
                    last_cc_medal = COALESCE(excluded.last_cc_medal, accounts.last_cc_medal),
                    last_cc_trophy = COALESCE(excluded.last_cc_trophy, accounts.last_cc_trophy),
                    last_cc_remain_attacks = COALESCE(excluded.last_cc_remain_attacks, accounts.last_cc_remain_attacks),
                    last_cc_status = excluded.last_cc_status,
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, g, m, t, rem, status, now],
            )?;
            Ok(())
        });
    }

    pub fn record_clan_games(
        &self,
        session_id: Option<i64>,
        profile_name: &str,
        slot: u32,
        score: Option<u32>,
        limit: Option<u32>,
        status: Option<&str>,
        reward_claimed: Option<bool>,
    ) {
        let now = local_now_timestamp();
        let sc = score.map(|v| v as i64);
        let lim = limit.map(|v| v as i64);
        let rc = reward_claimed.unwrap_or(false) as i32;
        self.exec("record_clan_games", |conn| {
            conn.execute(
                "INSERT INTO clan_games_events (
                    session_id, profile_name, slot, recorded_at,
                    score, score_limit, status, reward_claimed
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![session_id, profile_name, slot as i64, now, sc, lim, status, rc],
            )?;
            conn.execute(
                "INSERT INTO accounts (
                    profile_name, slot, last_cg_score, last_cg_limit, last_cg_status,
                    cg_reward_claimed, last_seen_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
                ON CONFLICT(profile_name, slot) DO UPDATE SET
                    last_cg_score = COALESCE(excluded.last_cg_score, accounts.last_cg_score),
                    last_cg_limit = COALESCE(excluded.last_cg_limit, accounts.last_cg_limit),
                    last_cg_status = COALESCE(excluded.last_cg_status, accounts.last_cg_status),
                    cg_reward_claimed = MAX(accounts.cg_reward_claimed, excluded.cg_reward_claimed),
                    last_seen_at = excluded.last_seen_at,
                    updated_at = excluded.updated_at",
                params![profile_name, slot as i64, sc, lim, status, rc, now],
            )?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attack::models::LootInfo;

    #[test]
    fn schema_uses_delete_journal_and_dedupes_attacks() {
        let dir = std::env::temp_dir().join(format!("xbemod_stats_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db = dir.join("coc-stats.db");
        let store = StatsStore::open(&db).expect("open stats db");

        let mode: String = store
            .conn
            .lock()
            .unwrap()
            .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "delete");

        let sid = store
            .start_session("Liljung", "BlueStacks5", "Pie64", "127.0.0.1:5555")
            .expect("session id");
        store.upsert_account_metadata("Liljung", 1, Some("LilJung"), Some(17), Some(12000));

        let entry = AttackReportEntry {
            index: 1,
            account: Some(1),
            time_hhmm: "16:46".to_string(),
            timestamp: "2026-12-31 16:46:52".to_string(),
            duration_secs: 59,
            searches: 2,
            strategy: "SF".to_string(),
            units_deployed: 12,
            target_loot: LootInfo { gold: 500_000, elixir: 600_000, dark: 5000, ok: true },
            gained_loot: LootInfo { gold: 450_000, elixir: 550_000, dark: 4500, ok: true },
            bonus_loot: LootInfo { gold: 80_000, elixir: 80_000, dark: 900, ok: true },
            stars: 2,
            destruction_pct: Some(74),
            won: Some(true),
            end_reason: "NoChg20s".to_string(),
        };
        store.record_attack(Some(sid), "Liljung", 1, &entry);
        // Duplicate insert should be ignored cleanly.
        store.record_attack(Some(sid), "Liljung", 1, &entry);

        store.record_village_snapshot(
            Some(sid),
            "Liljung",
            1,
            &VillageReport {
                gold: 1_234_567,
                elixir: 2_345_678,
                dark: 55_000,
                gems: 1_500,
                free_builders: 2,
                total_builders: 6,
                ok: true,
            },
            Some(17),
        );
        store.record_upgrade(Some(sid), "Liljung", 1, ResourceType::Gold, 1_000_000);
        store.record_donation(Some(sid), "Liljung", 1, 15);
        store.record_capital_hud(Some(sid), "Liljung", 1, Some(15000), Some(1200), Some(3000));
        store.record_capital_battle(Some(sid), "Liljung", 1, 10, 2, Some(4));
        store.record_clan_games(Some(sid), "Liljung", 1, Some(2500), Some(4000), Some("Active"), Some(false));
        store.finish_session(sid, 120, "manual", false);

        let conn = store.conn.lock().unwrap();
        let atk_count: i64 = conn.query_row("SELECT COUNT(*) FROM attacks", [], |r| r.get(0)).unwrap();
        assert_eq!(atk_count, 1);

        let (spent_g, upgrades, donated, cg_score): (i64, i64, i64, i64) = conn
            .query_row(
                "SELECT total_spent_gold, total_upgrades_started, total_donated_items, last_cg_score
                 FROM accounts WHERE profile_name = 'Liljung' AND slot = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((spent_g, upgrades, donated, cg_score), (1_000_000, 1, 15, 2500));

        let status: String = conn
            .query_row("SELECT status FROM sessions WHERE id = ?1", [sid], |r| r.get(0))
            .unwrap();
        assert_eq!(status, "stopped");

        drop(conn);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
