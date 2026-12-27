use allaganeye_core::{
    AllianceLetter, CollectionMode, FinalizedMatch, GrandCompany, JobId, MatchWarning,
    ParticipantStats, RuleId, TeamBreakdown, TeamScore, ValidationStatus, WarningCode,
};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("DB_IO_ERROR: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("DB_SERDE_ERROR: {0}")]
    Json(#[from] serde_json::Error),
    #[error("DB_MIGRATION_FAILED: {0}")]
    Migration(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxStatus {
    Pending,
    Sending,
    Sent,
    Deduplicated,
    HeldUpgrade,
    FailedPermanent,
}

impl OutboxStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Deduplicated => "deduplicated",
            Self::HeldUpgrade => "held_upgrade",
            Self::FailedPermanent => "failed_permanent",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "sending" => Self::Sending,
            "sent" => Self::Sent,
            "deduplicated" => Self::Deduplicated,
            "held_upgrade" => Self::HeldUpgrade,
            "failed_permanent" => Self::FailedPermanent,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchFilter {
    pub patch_version: Option<String>,
    pub rule_id: Option<String>,
    pub job_id: Option<String>,
    pub collection_mode: Option<String>,
    pub validation_status: Option<String>,
    pub tag: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchListItem {
    pub match_id: String,
    pub recorded_at: String,
    pub duration_sec: Option<u32>,
    pub patch_version: Option<String>,
    pub rule_id: RuleId,
    pub collection_mode: CollectionMode,
    pub validation_status: ValidationStatus,
    pub own_gc: GrandCompany,
    pub own_rank: u8,
    pub is_draw: bool,
    pub participant_count: u32,
    pub self_job_id: JobId,
    pub self_kills: u32,
    pub self_deaths: u32,
    pub self_assists: u32,
    pub self_damage_to_players: u64,
    pub self_damage_to_objects: Option<u64>,
    pub self_damage_taken: u64,
    pub self_healing: u64,
    pub warning_count: u32,
    pub upload_status: Option<OutboxStatus>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchDetail {
    pub match_record: FinalizedMatch,
    pub memo: String,
    pub tags: Vec<String>,
    pub upload_status: Option<OutboxStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalSummary {
    pub total_matches: u32,
    pub full_matches: u32,
    pub lite_matches: u32,
    pub warning_matches: u32,
    pub win_rate: f64,
    pub avg_kills: f64,
    pub avg_deaths: f64,
    pub avg_assists: f64,
    pub avg_damage_to_players: f64,
    pub avg_damage_to_objects: Option<f64>,
    pub avg_damage_taken: f64,
    pub avg_healing: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxEntry {
    pub match_id: String,
    pub status: OutboxStatus,
    pub payload_json: String,
    pub attempt_count: u32,
    pub next_retry_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicCacheEntry {
    pub cache_key: String,
    pub etag: Option<String>,
    pub payload_json: String,
    pub fetched_at: String,
}

/// Local SQLite storage.
/// INVARIANT: `match_participants` has NO columns for other players' character names or home worlds.
/// INVARIANT: Provides NO method to overwrite OCR numeric stats (anti-tamper).
pub struct Storage {
    conn: Connection,
}

impl Storage {
    pub fn open(db_path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path)?;
        let mut s = Self { conn };
        s.init()?;
        Ok(s)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        let mut s = Self { conn };
        s.init()?;
        Ok(s)
    }

    fn init(&mut self) -> Result<(), StorageError> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS schema_migrations (
                 version INTEGER PRIMARY KEY,
                 applied_at TEXT NOT NULL
             );",
        )?;

        let current: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )?;

        if current < 1 {
            self.conn.execute_batch(
                "CREATE TABLE matches (
                    match_id TEXT PRIMARY KEY,
                    recorded_at TEXT NOT NULL,
                    started_at TEXT,
                    ended_at TEXT,
                    duration_sec INTEGER,
                    patch_version TEXT,
                    rule_id TEXT NOT NULL,
                    map_id TEXT NOT NULL,
                    collection_mode TEXT NOT NULL,
                    validation_status TEXT NOT NULL,
                    own_gc TEXT NOT NULL,
                    own_rank INTEGER NOT NULL,
                    is_draw INTEGER NOT NULL,
                    participant_count INTEGER NOT NULL,
                    self_character_name TEXT,
                    self_home_world TEXT,
                    memo TEXT NOT NULL DEFAULT '',
                    fingerprint TEXT
                );
                CREATE TABLE match_teams (
                    match_id TEXT NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE,
                    gc TEXT NOT NULL,
                    rank INTEGER NOT NULL,
                    score INTEGER NOT NULL,
                    score_max INTEGER NOT NULL,
                    pts_occupation INTEGER,
                    pts_kills INTEGER,
                    pts_objectives INTEGER,
                    pts_ko_loss INTEGER,
                    PRIMARY KEY (match_id, gc)
                );
                CREATE TABLE match_participants (
                    match_id TEXT NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE,
                    participant_idx INTEGER NOT NULL,
                    is_self INTEGER NOT NULL,
                    gc TEXT NOT NULL,
                    alliance TEXT,
                    job_id TEXT NOT NULL,
                    kills INTEGER NOT NULL,
                    deaths INTEGER NOT NULL,
                    assists INTEGER NOT NULL,
                    damage_to_players INTEGER NOT NULL,
                    damage_to_objects INTEGER,
                    damage_taken INTEGER NOT NULL,
                    healing INTEGER NOT NULL,
                    occupations INTEGER,
                    hold_time_sec INTEGER,
                    PRIMARY KEY (match_id, participant_idx)
                );
                CREATE TABLE match_warnings (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    match_id TEXT NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE,
                    code TEXT NOT NULL,
                    detail TEXT NOT NULL
                );
                CREATE TABLE match_tags (
                    match_id TEXT NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE,
                    tag TEXT NOT NULL,
                    PRIMARY KEY (match_id, tag)
                );
                CREATE TABLE upload_outbox (
                    match_id TEXT PRIMARY KEY REFERENCES matches(match_id) ON DELETE CASCADE,
                    status TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    attempt_count INTEGER NOT NULL DEFAULT 0,
                    next_retry_at TEXT,
                    last_error TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE public_stats_cache (
                    cache_key TEXT PRIMARY KEY,
                    etag TEXT,
                    payload_json TEXT NOT NULL,
                    fetched_at TEXT NOT NULL
                );",
            )?;
            self.conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
                params![Utc::now().to_rfc3339()],
            )?;
        }
        Ok(())
    }

    /// Save a finalized match. Optionally enqueues an anonymized Outbox payload ONLY if
    /// `enqueue_upload == true` AND the match is Full + Verified (enforced structurally).
    pub fn save_match(
        &mut self,
        m: &FinalizedMatch,
        enqueue_upload: bool,
        client_version: &str,
    ) -> Result<bool, StorageError> {
        let tx = self.conn.transaction()?;
        let mid = m.match_id.clone();
        tx.execute(
            "INSERT OR REPLACE INTO matches (
                match_id, recorded_at, started_at, ended_at, duration_sec, patch_version,
                rule_id, map_id, collection_mode, validation_status, own_gc, own_rank,
                is_draw, participant_count, self_character_name, self_home_world, memo, fingerprint
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, '', ?17)",
            params![
                mid,
                m.recorded_at.to_rfc3339(),
                m.started_at.map(|t| t.to_rfc3339()),
                m.ended_at.map(|t| t.to_rfc3339()),
                m.duration_sec.map(|v| v as i64),
                m.patch_version,
                m.rule_id.as_str(),
                m.map_id,
                serde_json::to_value(m.collection_mode)?.as_str().unwrap_or("lite"),
                serde_json::to_value(m.validation_status)?.as_str().unwrap_or("lite_only"),
                m.own_gc.as_str(),
                m.own_rank as i64,
                i64::from(m.is_draw),
                m.participants.len() as i64,
                m.self_character_name,
                m.self_home_world,
                m.fingerprint,
            ],
        )?;

        for t in &m.teams {
            tx.execute(
                "INSERT INTO match_teams (
                    match_id, gc, rank, score, score_max,
                    pts_occupation, pts_kills, pts_objectives, pts_ko_loss
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    mid,
                    t.gc.as_str(),
                    t.rank as i64,
                    t.score as i64,
                    t.score_max as i64,
                    t.breakdown.as_ref().map(|b| b.pts_occupation),
                    t.breakdown.as_ref().map(|b| b.pts_kills),
                    t.breakdown.as_ref().and_then(|b| b.pts_objectives),
                    t.breakdown.as_ref().map(|b| b.pts_ko_loss),
                ],
            )?;
        }

        for p in &m.participants {
            tx.execute(
                "INSERT INTO match_participants (
                    match_id, participant_idx, is_self, gc, alliance, job_id,
                    kills, deaths, assists, damage_to_players, damage_to_objects,
                    damage_taken, healing, occupations, hold_time_sec
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    mid,
                    p.participant_idx as i64,
                    i64::from(p.is_self),
                    p.gc.as_str(),
                    p.alliance.map(|a| a.as_str()),
                    p.job_id.as_str(),
                    p.kills as i64,
                    p.deaths as i64,
                    p.assists as i64,
                    p.damage_to_players as i64,
                    p.damage_to_objects.map(|v| v as i64),
                    p.damage_taken as i64,
                    p.healing as i64,
                    p.occupations.map(|v| v as i64),
                    p.hold_time_sec.map(|v| v as i64),
                ],
            )?;
        }

        for w in &m.warnings {
            tx.execute(
                "INSERT INTO match_warnings (match_id, code, detail) VALUES (?1, ?2, ?3)",
                params![
                    mid,
                    serde_json::to_value(w.code)?.as_str().unwrap_or("UNKNOWN"),
                    w.detail,
                ],
            )?;
        }

        let mut enqueued = false;
        if enqueue_upload {
            if let Some(payload) = m.to_anonymous_upload_payload(client_version) {
                let now = Utc::now().to_rfc3339();
                let payload_json = serde_json::to_string(&payload)?;
                tx.execute(
                    "INSERT OR IGNORE INTO upload_outbox (
                        match_id, status, payload_json, attempt_count, next_retry_at, last_error, created_at, updated_at
                    ) VALUES (?1, 'pending', ?2, 0, NULL, NULL, ?3, ?3)",
                    params![mid, payload_json, now],
                )?;
                enqueued = true;
            }
        }

        tx.commit()?;
        Ok(enqueued)
    }

    pub fn update_match_tags_memo(
        &mut self,
        match_id: &str,
        memo: &str,
        tags: &[String],
    ) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE matches SET memo = ?1 WHERE match_id = ?2",
            params![memo, match_id],
        )?;
        tx.execute(
            "DELETE FROM match_tags WHERE match_id = ?1",
            params![match_id],
        )?;
        for t in tags {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                tx.execute(
                    "INSERT OR IGNORE INTO match_tags (match_id, tag) VALUES (?1, ?2)",
                    params![match_id, trimmed],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_matches(&self, filter: &MatchFilter) -> Result<Vec<MatchListItem>, StorageError> {
        let limit = filter.limit.unwrap_or(200) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT
                m.match_id, m.recorded_at, m.duration_sec, m.patch_version, m.rule_id,
                m.collection_mode, m.validation_status, m.own_gc, m.own_rank, m.is_draw,
                m.participant_count,
                COALESCE(p.job_id, 'UNKNOWN'), COALESCE(p.kills, 0), COALESCE(p.deaths, 0),
                COALESCE(p.assists, 0), COALESCE(p.damage_to_players, 0),
                p.damage_to_objects, COALESCE(p.damage_taken, 0), COALESCE(p.healing, 0),
                (SELECT COUNT(*) FROM match_warnings w WHERE w.match_id = m.match_id),
                o.status
             FROM matches m
             LEFT JOIN match_participants p ON p.match_id = m.match_id AND p.is_self = 1
             LEFT JOIN upload_outbox o ON o.match_id = m.match_id
             WHERE (?1 IS NULL OR m.patch_version = ?1)
               AND (?2 IS NULL OR m.rule_id = ?2)
               AND (?3 IS NULL OR p.job_id = ?3)
               AND (?4 IS NULL OR m.collection_mode = ?4)
               AND (?5 IS NULL OR m.validation_status = ?5)
               AND (?6 IS NULL OR EXISTS (SELECT 1 FROM match_tags t WHERE t.match_id = m.match_id AND t.tag = ?6))
             ORDER BY m.recorded_at DESC
             LIMIT ?7",
        )?;

        let rows = stmt.query_map(
            params![
                filter.patch_version,
                filter.rule_id,
                filter.job_id,
                filter.collection_mode,
                filter.validation_status,
                filter.tag,
                limit
            ],
            |r| {
                let mid: String = r.get(0)?;
                let rule_s: String = r.get(4)?;
                let mode_s: String = r.get(5)?;
                let val_s: String = r.get(6)?;
                let gc_s: String = r.get(7)?;
                let job_s: String = r.get(11)?;
                let outbox_s: Option<String> = r.get(20)?;
                Ok(MatchListItem {
                    match_id: mid,
                    recorded_at: r.get(1)?,
                    duration_sec: r.get::<_, Option<i64>>(2)?.map(|v| v as u32),
                    patch_version: r.get(3)?,
                    rule_id: serde_json::from_value(serde_json::Value::String(rule_s))
                        .unwrap_or(RuleId::Triumph),
                    collection_mode: serde_json::from_value(serde_json::Value::String(mode_s))
                        .unwrap_or(CollectionMode::Lite),
                    validation_status: serde_json::from_value(serde_json::Value::String(val_s))
                        .unwrap_or(ValidationStatus::LiteOnly),
                    own_gc: serde_json::from_value(serde_json::Value::String(gc_s))
                        .unwrap_or(GrandCompany::Maelstrom),
                    own_rank: r.get::<_, i64>(8)? as u8,
                    is_draw: r.get::<_, i64>(9)? != 0,
                    participant_count: r.get::<_, i64>(10)? as u32,
                    self_job_id: serde_json::from_value(serde_json::Value::String(job_s))
                        .unwrap_or(JobId::Unknown),
                    self_kills: r.get::<_, i64>(12)? as u32,
                    self_deaths: r.get::<_, i64>(13)? as u32,
                    self_assists: r.get::<_, i64>(14)? as u32,
                    self_damage_to_players: r.get::<_, i64>(15)? as u64,
                    self_damage_to_objects: r.get::<_, Option<i64>>(16)?.map(|v| v as u64),
                    self_damage_taken: r.get::<_, i64>(17)? as u64,
                    self_healing: r.get::<_, i64>(18)? as u64,
                    warning_count: r.get::<_, i64>(19)? as u32,
                    upload_status: outbox_s.map(|s| OutboxStatus::parse(&s)),
                    tags: Vec::new(),
                })
            },
        )?;

        let mut list = Vec::new();
        for item in rows {
            let mut it = item?;
            it.tags = self.load_tags(&it.match_id)?;
            list.push(it);
        }
        Ok(list)
    }

    fn load_tags(&self, match_id: &str) -> Result<Vec<String>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT tag FROM match_tags WHERE match_id = ?1 ORDER BY tag")?;
        let rows = stmt.query_map(params![match_id], |r| r.get(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_match_detail(&self, match_id: &str) -> Result<Option<MatchDetail>, StorageError> {
        let row = self
            .conn
            .query_row(
                "SELECT
                    m.match_id, m.recorded_at, m.started_at, m.ended_at, m.duration_sec,
                    m.patch_version, m.rule_id, m.map_id, m.collection_mode, m.validation_status,
                    m.own_gc, m.own_rank, m.is_draw, m.self_character_name, m.self_home_world,
                    m.memo, m.fingerprint, o.status
                 FROM matches m
                 LEFT JOIN upload_outbox o ON o.match_id = m.match_id
                 WHERE m.match_id = ?1",
                params![match_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                        r.get::<_, String>(10)?,
                        r.get::<_, i64>(11)?,
                        r.get::<_, i64>(12)?,
                        r.get::<_, Option<String>>(13)?,
                        r.get::<_, Option<String>>(14)?,
                        r.get::<_, String>(15)?,
                        r.get::<_, Option<String>>(16)?,
                        r.get::<_, Option<String>>(17)?,
                    ))
                },
            )
            .optional()?;

        let Some(row) = row else {
            return Ok(None);
        };

        let mut t_stmt = self.conn.prepare(
            "SELECT gc, rank, score, score_max, pts_occupation, pts_kills, pts_objectives, pts_ko_loss
             FROM match_teams WHERE match_id = ?1",
        )?;
        let teams: Vec<TeamScore> = t_stmt
            .query_map(params![match_id], |r| {
                let gc_s: String = r.get(0)?;
                let score = r.get::<_, i64>(2)? as u32;
                let occ: Option<i32> = r.get(4)?;
                let kills: Option<i32> = r.get(5)?;
                let obj: Option<i32> = r.get(6)?;
                let ko: Option<i32> = r.get(7)?;
                let breakdown = match (occ, kills, ko) {
                    (Some(o), Some(k), Some(loss)) => Some(TeamBreakdown {
                        pts_occupation: o,
                        pts_kills: k,
                        pts_objectives: obj,
                        pts_ko_loss: loss,
                        breakdown_total: score as i32,
                    }),
                    _ => None,
                };
                Ok(TeamScore {
                    gc: serde_json::from_value(serde_json::Value::String(gc_s))
                        .unwrap_or(GrandCompany::Maelstrom),
                    rank: r.get::<_, i64>(1)? as u8,
                    score,
                    score_max: r.get::<_, i64>(3)? as u32,
                    breakdown,
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut p_stmt = self.conn.prepare(
            "SELECT participant_idx, is_self, gc, alliance, job_id, kills, deaths, assists,
                    damage_to_players, damage_to_objects, damage_taken, healing,
                    occupations, hold_time_sec
             FROM match_participants WHERE match_id = ?1 ORDER BY participant_idx",
        )?;
        let participants: Vec<ParticipantStats> = p_stmt
            .query_map(params![match_id], |r| {
                let gc_s: String = r.get(2)?;
                let al_s: Option<String> = r.get(3)?;
                let job_s: String = r.get(4)?;
                Ok(ParticipantStats {
                    participant_idx: r.get::<_, i64>(0)? as u32,
                    is_self: r.get::<_, i64>(1)? != 0,
                    gc: serde_json::from_value(serde_json::Value::String(gc_s))
                        .unwrap_or(GrandCompany::Maelstrom),
                    alliance: al_s.and_then(|a| {
                        serde_json::from_value::<AllianceLetter>(serde_json::Value::String(a)).ok()
                    }),
                    job_id: serde_json::from_value(serde_json::Value::String(job_s))
                        .unwrap_or(JobId::Unknown),
                    kills: r.get::<_, i64>(5)? as u32,
                    deaths: r.get::<_, i64>(6)? as u32,
                    assists: r.get::<_, i64>(7)? as u32,
                    damage_to_players: r.get::<_, i64>(8)? as u64,
                    damage_to_objects: r.get::<_, Option<i64>>(9)?.map(|v| v as u64),
                    damage_taken: r.get::<_, i64>(10)? as u64,
                    healing: r.get::<_, i64>(11)? as u64,
                    occupations: r.get::<_, Option<i64>>(12)?.map(|v| v as u32),
                    hold_time_sec: r.get::<_, Option<i64>>(13)?.map(|v| v as u32),
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut w_stmt = self
            .conn
            .prepare("SELECT code, detail FROM match_warnings WHERE match_id = ?1 ORDER BY id")?;
        let warnings: Vec<MatchWarning> = w_stmt
            .query_map(params![match_id], |r| {
                let code_s: String = r.get(0)?;
                Ok(MatchWarning {
                    code: serde_json::from_value(serde_json::Value::String(code_s))
                        .unwrap_or(WarningCode::LowOcrConfidence),
                    detail: r.get(1)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        let tags = self.load_tags(match_id)?;
        let parse_dt = |s: &str| {
            DateTime::parse_from_rfc3339(s)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now())
        };

        Ok(Some(MatchDetail {
            match_record: FinalizedMatch {
                match_id: row.0,
                recorded_at: parse_dt(&row.1),
                started_at: row.2.as_deref().map(parse_dt),
                ended_at: row.3.as_deref().map(parse_dt),
                duration_sec: row.4.map(|v| v as u32),
                patch_version: row.5,
                rule_id: serde_json::from_value(serde_json::Value::String(row.6))
                    .unwrap_or(RuleId::Triumph),
                map_id: row.7,
                collection_mode: serde_json::from_value(serde_json::Value::String(row.8))
                    .unwrap_or(CollectionMode::Lite),
                validation_status: serde_json::from_value(serde_json::Value::String(row.9))
                    .unwrap_or(ValidationStatus::LiteOnly),
                own_gc: serde_json::from_value(serde_json::Value::String(row.10))
                    .unwrap_or(GrandCompany::Maelstrom),
                own_rank: row.11 as u8,
                is_draw: row.12 != 0,
                teams,
                participants,
                warnings,
                self_character_name: row.13,
                self_home_world: row.14,
                fingerprint: row.16,
            },
            memo: row.15,
            tags,
            upload_status: row.17.map(|s| OutboxStatus::parse(&s)),
        }))
    }

    pub fn get_personal_summary(
        &self,
        patch_version: Option<&str>,
        rule_id: Option<&str>,
        job_id: Option<&str>,
    ) -> Result<PersonalSummary, StorageError> {
        let items = self.list_matches(&MatchFilter {
            patch_version: patch_version.map(String::from),
            rule_id: rule_id.map(String::from),
            job_id: job_id.map(String::from),
            limit: Some(10_000),
            ..Default::default()
        })?;
        let n = items.len() as f64;
        if items.is_empty() {
            return Ok(PersonalSummary {
                total_matches: 0,
                full_matches: 0,
                lite_matches: 0,
                warning_matches: 0,
                win_rate: 0.0,
                avg_kills: 0.0,
                avg_deaths: 0.0,
                avg_assists: 0.0,
                avg_damage_to_players: 0.0,
                avg_damage_to_objects: None,
                avg_damage_taken: 0.0,
                avg_healing: 0.0,
            });
        }
        let wins = items.iter().filter(|m| m.own_rank == 1).count() as f64;
        let obj_vals: Vec<f64> = items
            .iter()
            .filter_map(|m| m.self_damage_to_objects.map(|v| v as f64))
            .collect();
        let avg_damage_to_objects = if obj_vals.is_empty() {
            None
        } else {
            Some(obj_vals.iter().sum::<f64>() / obj_vals.len() as f64)
        };
        Ok(PersonalSummary {
            total_matches: items.len() as u32,
            full_matches: items
                .iter()
                .filter(|m| m.collection_mode == CollectionMode::Full)
                .count() as u32,
            lite_matches: items
                .iter()
                .filter(|m| m.collection_mode == CollectionMode::Lite)
                .count() as u32,
            warning_matches: items
                .iter()
                .filter(|m| m.validation_status == ValidationStatus::Warning)
                .count() as u32,
            win_rate: wins / n,
            avg_kills: items.iter().map(|m| m.self_kills as f64).sum::<f64>() / n,
            avg_deaths: items.iter().map(|m| m.self_deaths as f64).sum::<f64>() / n,
            avg_assists: items.iter().map(|m| m.self_assists as f64).sum::<f64>() / n,
            avg_damage_to_players: items
                .iter()
                .map(|m| m.self_damage_to_players as f64)
                .sum::<f64>()
                / n,
            avg_damage_to_objects,
            avg_damage_taken: items
                .iter()
                .map(|m| m.self_damage_taken as f64)
                .sum::<f64>()
                / n,
            avg_healing: items.iter().map(|m| m.self_healing as f64).sum::<f64>() / n,
        })
    }

    pub fn list_due_outbox(&self, now_iso: &str) -> Result<Vec<OutboxEntry>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT match_id, status, payload_json, attempt_count, next_retry_at, last_error
             FROM upload_outbox
             WHERE status = 'pending' AND (next_retry_at IS NULL OR next_retry_at <= ?1)
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![now_iso], |r| {
            let st: String = r.get(1)?;
            Ok(OutboxEntry {
                match_id: r.get(0)?,
                status: OutboxStatus::parse(&st),
                payload_json: r.get(2)?,
                attempt_count: r.get::<_, i64>(3)? as u32,
                next_retry_at: r.get(4)?,
                last_error: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn count_outbox_by_status(&self, status: OutboxStatus) -> Result<u32, StorageError> {
        let c: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM upload_outbox WHERE status = ?1",
            params![status.as_str()],
            |r| r.get(0),
        )?;
        Ok(c as u32)
    }

    pub fn update_outbox_status(
        &self,
        match_id: &str,
        status: OutboxStatus,
        attempt_count: u32,
        next_retry_at: Option<&str>,
        last_error: Option<&str>,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "UPDATE upload_outbox
             SET status = ?1, attempt_count = ?2, next_retry_at = ?3, last_error = ?4, updated_at = ?5
             WHERE match_id = ?6",
            params![
                status.as_str(),
                attempt_count as i64,
                next_retry_at,
                last_error,
                Utc::now().to_rfc3339(),
                match_id
            ],
        )?;
        Ok(())
    }

    pub fn get_public_cache(&self, key: &str) -> Result<Option<PublicCacheEntry>, StorageError> {
        self.conn
            .query_row(
                "SELECT cache_key, etag, payload_json, fetched_at FROM public_stats_cache WHERE cache_key = ?1",
                params![key],
                |r| {
                    Ok(PublicCacheEntry {
                        cache_key: r.get(0)?,
                        etag: r.get(1)?,
                        payload_json: r.get(2)?,
                        fetched_at: r.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn upsert_public_cache(
        &self,
        key: &str,
        etag: Option<&str>,
        payload_json: &str,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO public_stats_cache (cache_key, etag, payload_json, fetched_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![key, etag, payload_json, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use allaganeye_core::generate_ulid;

    fn sample_match(mode: CollectionMode, status: ValidationStatus) -> FinalizedMatch {
        FinalizedMatch {
            match_id: generate_ulid(),
            recorded_at: Utc::now(),
            started_at: None,
            ended_at: Some(Utc::now()),
            duration_sec: Some(868),
            patch_version: Some("7.4".to_string()),
            rule_id: RuleId::Secure,
            map_id: "borderland_ruins".to_string(),
            collection_mode: mode,
            validation_status: status,
            own_gc: GrandCompany::Maelstrom,
            own_rank: 1,
            is_draw: false,
            teams: vec![
                TeamScore {
                    gc: GrandCompany::Maelstrom,
                    rank: 1,
                    score: 2400,
                    score_max: 2400,
                    breakdown: Some(TeamBreakdown {
                        pts_occupation: 2093,
                        pts_kills: 550,
                        pts_objectives: Some(627),
                        pts_ko_loss: -870,
                        breakdown_total: 2400,
                    }),
                },
                TeamScore {
                    gc: GrandCompany::Adder,
                    rank: 2,
                    score: 2344,
                    score_max: 2400,
                    breakdown: Some(TeamBreakdown {
                        pts_occupation: 1436,
                        pts_kills: 1230,
                        pts_objectives: Some(338),
                        pts_ko_loss: -660,
                        breakdown_total: 2344,
                    }),
                },
                TeamScore {
                    gc: GrandCompany::Flames,
                    rank: 3,
                    score: 1999,
                    score_max: 2400,
                    breakdown: Some(TeamBreakdown {
                        pts_occupation: 1510,
                        pts_kills: 520,
                        pts_objectives: Some(779),
                        pts_ko_loss: -810,
                        breakdown_total: 1999,
                    }),
                },
            ],
            participants: vec![ParticipantStats {
                participant_idx: 0,
                is_self: true,
                gc: GrandCompany::Maelstrom,
                alliance: Some(AllianceLetter::A),
                job_id: JobId::GNB,
                kills: 4,
                deaths: 1,
                assists: 25,
                damage_to_players: 1_400_000,
                damage_to_objects: None,
                damage_taken: 800_000,
                healing: 600_000,
                occupations: Some(3),
                hold_time_sec: None,
            }],
            warnings: if status == ValidationStatus::Warning {
                vec![MatchWarning {
                    code: WarningCode::ScrollGapDetected,
                    detail: "gap".to_string(),
                }]
            } else {
                vec![]
            },
            self_character_name: Some("Self Only".to_string()),
            self_home_world: Some("Belias".to_string()),
            fingerprint: if status == ValidationStatus::Verified {
                Some("abc123".to_string())
            } else {
                None
            },
        }
    }

    #[test]
    fn test_storage_schema_blocks_warning_upload_and_has_no_other_name_column() {
        let mut st = Storage::open_in_memory().unwrap();
        let warn_m = sample_match(CollectionMode::Full, ValidationStatus::Warning);
        let enq_warn = st.save_match(&warn_m, true, "0.1.0").unwrap();
        assert!(!enq_warn);
        assert_eq!(st.count_outbox_by_status(OutboxStatus::Pending).unwrap(), 0);

        let ok_m = sample_match(CollectionMode::Full, ValidationStatus::Verified);
        let enq_ok = st.save_match(&ok_m, true, "0.1.0").unwrap();
        assert!(enq_ok);
        assert_eq!(st.count_outbox_by_status(OutboxStatus::Pending).unwrap(), 1);

        let due = st.list_due_outbox(&Utc::now().to_rfc3339()).unwrap();
        assert_eq!(due.len(), 1);
        assert!(!due[0].payload_json.contains("Self Only"));
        assert!(!due[0].payload_json.contains("Belias"));

        st.update_match_tags_memo(&ok_m.match_id, "good game", &["party".into()])
            .unwrap();
        let detail = st.get_match_detail(&ok_m.match_id).unwrap().unwrap();
        assert_eq!(detail.memo, "good game");
        assert_eq!(detail.tags, vec!["party".to_string()]);
    }
}
