use crate::error::{CoreError, Result};
use crate::models::*;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const CURRENT_SCHEMA_VERSION: i32 = 1;

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < CURRENT_SCHEMA_VERSION {
            Self::migrate_v1(&conn)?;
        }
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn migrate_v1(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                source_path TEXT NOT NULL,
                proxy_path TEXT,
                fingerprint TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                mode TEXT NOT NULL DEFAULT 'standard',
                status TEXT NOT NULL DEFAULT 'queued',
                lang_hint TEXT,
                model TEXT NOT NULL,
                options_json TEXT NOT NULL,
                cost_usd_est REAL NOT NULL DEFAULT 0.0,
                cost_usd_actual REAL NOT NULL DEFAULT 0.0,
                incognito INTEGER NOT NULL DEFAULT 0,
                tags_json TEXT NOT NULL DEFAULT '[]',
                project_name TEXT,
                waveform_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                error TEXT
            );

            CREATE TABLE IF NOT EXISTS chunks (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                idx INTEGER NOT NULL,
                channel_idx INTEGER NOT NULL DEFAULT 0,
                offset_ms INTEGER NOT NULL DEFAULT 0,
                dur_ms INTEGER NOT NULL DEFAULT 0,
                speech_ms INTEGER NOT NULL DEFAULT 0,
                time_map_json TEXT NOT NULL DEFAULT '[]',
                audio_path TEXT,
                status TEXT NOT NULL DEFAULT 'pending',
                attempts INTEGER NOT NULL DEFAULT 0,
                raw_json TEXT,
                tokens_in INTEGER NOT NULL DEFAULT 0,
                tokens_out INTEGER NOT NULL DEFAULT 0,
                cost_usd REAL NOT NULL DEFAULT 0.0,
                suspect_reason TEXT,
                error TEXT,
                UNIQUE(job_id, channel_idx, idx)
            );

            CREATE TABLE IF NOT EXISTS speakers (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                label TEXT NOT NULL,
                display_name TEXT NOT NULL,
                suggested_name TEXT,
                color TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS segments (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                chunk_id TEXT,
                start_ms INTEGER NOT NULL,
                end_ms INTEGER NOT NULL,
                speaker_id TEXT REFERENCES speakers(id) ON DELETE SET NULL,
                speaker_label TEXT,
                text TEXT NOT NULL,
                clean_text TEXT,
                translated_text TEXT,
                edited INTEGER NOT NULL DEFAULT 0,
                suspect INTEGER NOT NULL DEFAULT 0,
                bookmarked INTEGER NOT NULL DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_segments_job_start ON segments(job_id, start_ms);
            CREATE INDEX IF NOT EXISTS idx_chunks_job_idx ON chunks(job_id, channel_idx, idx);

            CREATE VIRTUAL TABLE IF NOT EXISTS segments_fts USING fts5(
                segment_id UNINDEXED,
                job_id UNINDEXED,
                text,
                clean_text,
                tokenize = 'unicode61 remove_diacritics 2'
            );

            CREATE TRIGGER IF NOT EXISTS segments_ai AFTER INSERT ON segments BEGIN
                INSERT INTO segments_fts(segment_id, job_id, text, clean_text)
                VALUES (new.id, new.job_id, new.text, COALESCE(new.clean_text, ''));
            END;

            CREATE TRIGGER IF NOT EXISTS segments_ad AFTER DELETE ON segments BEGIN
                DELETE FROM segments_fts WHERE segment_id = old.id;
            END;

            CREATE TRIGGER IF NOT EXISTS segments_au AFTER UPDATE ON segments BEGIN
                DELETE FROM segments_fts WHERE segment_id = old.id;
                INSERT INTO segments_fts(segment_id, job_id, text, clean_text)
                VALUES (new.id, new.job_id, new.text, COALESCE(new.clean_text, ''));
            END;

            CREATE TABLE IF NOT EXISTS ai_outputs (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                prompt TEXT NOT NULL,
                content_md TEXT NOT NULL,
                model TEXT NOT NULL,
                tokens_in INTEGER NOT NULL DEFAULT 0,
                tokens_out INTEGER NOT NULL DEFAULT 0,
                cost_usd REAL NOT NULL DEFAULT 0.0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS glossaries (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                terms_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            PRAGMA user_version = 1;
            ",
        )?;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("database mutex poisoned")
    }

    /// Startup crash reconciliation: any in-flight job becomes paused/cancelled cleanly.
    pub fn reconcile_in_flight_jobs(&self) -> Result<usize> {
        let conn = self.lock();
        let now = Utc::now().to_rfc3339();
        let paused = conn.execute(
            "UPDATE jobs
             SET status = 'paused',
                 error = COALESCE(error, 'Félbeszakadt futás újraindítás miatt – folytatható.'),
                 updated_at = ?1
             WHERE status IN ('probing','extracting','chunking','transcribing','diarizing','merging')",
            params![now],
        )?;
        let cancelled = conn.execute(
            "UPDATE jobs SET status = 'cancelled', updated_at = ?1 WHERE status = 'cancelling'",
            params![now],
        )?;
        conn.execute(
            "UPDATE chunks SET status = 'pending' WHERE status = 'running'",
            [],
        )?;
        Ok(paused + cancelled)
    }

    pub fn insert_job(&self, job: &Job) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO jobs (
                id, title, source_path, proxy_path, fingerprint, duration_ms, mode, status,
                lang_hint, model, options_json, cost_usd_est, cost_usd_actual, incognito,
                tags_json, project_name, waveform_json, created_at, updated_at, error
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                job.id,
                job.title,
                job.source_path,
                job.proxy_path,
                job.fingerprint,
                job.duration_ms as i64,
                job.mode.as_str(),
                job.status.as_str(),
                job.lang_hint,
                job.model,
                serde_json::to_string(&job.options)?,
                job.cost_usd_est,
                job.cost_usd_actual,
                job.incognito as i32,
                serde_json::to_string(&job.tags)?,
                job.project_name,
                serde_json::to_string(&job.waveform_peaks)?,
                job.created_at.to_rfc3339(),
                job.updated_at.to_rfc3339(),
                job.error,
            ],
        )?;
        Ok(())
    }

    pub fn update_job(&self, job: &Job) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET
                title=?2, proxy_path=?3, fingerprint=?4, duration_ms=?5, mode=?6, status=?7,
                lang_hint=?8, model=?9, options_json=?10, cost_usd_est=?11, cost_usd_actual=?12,
                incognito=?13, tags_json=?14, project_name=?15, waveform_json=?16,
                updated_at=?17, error=?18
             WHERE id=?1",
            params![
                job.id,
                job.title,
                job.proxy_path,
                job.fingerprint,
                job.duration_ms as i64,
                job.mode.as_str(),
                job.status.as_str(),
                job.lang_hint,
                job.model,
                serde_json::to_string(&job.options)?,
                job.cost_usd_est,
                job.cost_usd_actual,
                job.incognito as i32,
                serde_json::to_string(&job.tags)?,
                job.project_name,
                serde_json::to_string(&job.waveform_peaks)?,
                Utc::now().to_rfc3339(),
                job.error,
            ],
        )?;
        Ok(())
    }

    pub fn set_job_status(&self, job_id: &str, status: JobStatus, error: Option<&str>) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET status=?2, error=?3, updated_at=?4 WHERE id=?1",
            params![job_id, status.as_str(), error, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn add_job_cost(&self, job_id: &str, delta_usd: f64) -> Result<f64> {
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET cost_usd_actual = cost_usd_actual + ?2, updated_at = ?3 WHERE id = ?1",
            params![job_id, delta_usd, Utc::now().to_rfc3339()],
        )?;
        let total: f64 = conn.query_row(
            "SELECT cost_usd_actual FROM jobs WHERE id = ?1",
            params![job_id],
            |r| r.get(0),
        )?;
        Ok(total)
    }

    pub fn monthly_actual_cost_usd(&self) -> Result<f64> {
        let conn = self.lock();
        let month_prefix = Utc::now().format("%Y-%m").to_string();
        let pattern = format!("{month_prefix}%");
        let jobs_sum: f64 = conn.query_row(
            "SELECT COALESCE(SUM(cost_usd_actual), 0.0) FROM jobs WHERE created_at LIKE ?1",
            params![pattern],
            |r| r.get(0),
        )?;
        let ai_sum: f64 = conn.query_row(
            "SELECT COALESCE(SUM(cost_usd), 0.0) FROM ai_outputs WHERE created_at LIKE ?1",
            params![pattern],
            |r| r.get(0),
        )?;
        Ok(jobs_sum + ai_sum)
    }

    pub fn get_job(&self, job_id: &str) -> Result<Job> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, title, source_path, proxy_path, fingerprint, duration_ms, mode, status,
                    lang_hint, model, options_json, cost_usd_est, cost_usd_actual, incognito,
                    tags_json, project_name, waveform_json, created_at, updated_at, error
             FROM jobs WHERE id = ?1",
            params![job_id],
            Self::row_to_job,
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("Job {job_id}")))
    }

    pub fn list_jobs(&self) -> Result<Vec<Job>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, title, source_path, proxy_path, fingerprint, duration_ms, mode, status,
                    lang_hint, model, options_json, cost_usd_est, cost_usd_actual, incognito,
                    tags_json, project_name, waveform_json, created_at, updated_at, error
             FROM jobs ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], Self::row_to_job)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn delete_job(&self, job_id: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM jobs WHERE id = ?1", params![job_id])?;
        Ok(())
    }

    fn row_to_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
        let options_json: String = row.get(10)?;
        let tags_json: String = row.get(14)?;
        let waveform_json: String = row.get(16)?;
        let created_str: String = row.get(17)?;
        let updated_str: String = row.get(18)?;
        let mode_str: String = row.get(6)?;
        let status_str: String = row.get(7)?;

        Ok(Job {
            id: row.get(0)?,
            title: row.get(1)?,
            source_path: row.get(2)?,
            proxy_path: row.get(3)?,
            fingerprint: row.get(4)?,
            duration_ms: row.get::<_, i64>(5)? as u64,
            mode: ProcessingMode::from_str_lossy(&mode_str),
            status: JobStatus::from_str_lossy(&status_str),
            lang_hint: row.get(8)?,
            model: row.get(9)?,
            options: serde_json::from_str(&options_json).unwrap_or_default(),
            cost_usd_est: row.get(11)?,
            cost_usd_actual: row.get(12)?,
            incognito: row.get::<_, i32>(13)? != 0,
            tags: serde_json::from_str(&tags_json).unwrap_or_default(),
            project_name: row.get(15)?,
            waveform_peaks: serde_json::from_str(&waveform_json).unwrap_or_default(),
            created_at: DateTime::parse_from_rfc3339(&created_str)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now()),
            updated_at: DateTime::parse_from_rfc3339(&updated_str)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now()),
            error: row.get(19)?,
        })
    }

    pub fn upsert_chunk(&self, chunk: &ChunkRecord) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO chunks (
                id, job_id, idx, channel_idx, offset_ms, dur_ms, speech_ms, time_map_json,
                audio_path, status, attempts, raw_json, tokens_in, tokens_out, cost_usd,
                suspect_reason, error
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
             ON CONFLICT(job_id, channel_idx, idx) DO UPDATE SET
                offset_ms=excluded.offset_ms,
                dur_ms=excluded.dur_ms,
                speech_ms=excluded.speech_ms,
                time_map_json=excluded.time_map_json,
                audio_path=excluded.audio_path,
                status=excluded.status,
                attempts=excluded.attempts,
                raw_json=excluded.raw_json,
                tokens_in=excluded.tokens_in,
                tokens_out=excluded.tokens_out,
                cost_usd=excluded.cost_usd,
                suspect_reason=excluded.suspect_reason,
                error=excluded.error",
            params![
                chunk.id,
                chunk.job_id,
                chunk.idx as i64,
                chunk.channel_idx as i64,
                chunk.offset_ms as i64,
                chunk.dur_ms as i64,
                chunk.speech_ms as i64,
                serde_json::to_string(&chunk.time_map)?,
                chunk.audio_path,
                chunk.status.as_str(),
                chunk.attempts as i64,
                chunk.raw_json,
                chunk.tokens_in as i64,
                chunk.tokens_out as i64,
                chunk.cost_usd,
                chunk.suspect_reason,
                chunk.error,
            ],
        )?;
        Ok(())
    }

    pub fn list_chunks(&self, job_id: &str) -> Result<Vec<ChunkRecord>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, idx, channel_idx, offset_ms, dur_ms, speech_ms, time_map_json,
                    audio_path, status, attempts, raw_json, tokens_in, tokens_out, cost_usd,
                    suspect_reason, error
             FROM chunks WHERE job_id = ?1 ORDER BY channel_idx ASC, idx ASC",
        )?;
        let rows = stmt.query_map(params![job_id], |r| {
            let tm_json: String = r.get(7)?;
            let status_s: String = r.get(9)?;
            Ok(ChunkRecord {
                id: r.get(0)?,
                job_id: r.get(1)?,
                idx: r.get::<_, i64>(2)? as u32,
                channel_idx: r.get::<_, i64>(3)? as u32,
                offset_ms: r.get::<_, i64>(4)? as u64,
                dur_ms: r.get::<_, i64>(5)? as u64,
                speech_ms: r.get::<_, i64>(6)? as u64,
                time_map: serde_json::from_str(&tm_json).unwrap_or_default(),
                audio_path: r.get(8)?,
                status: ChunkStatus::from_str_lossy(&status_s),
                attempts: r.get::<_, i64>(10)? as u32,
                raw_json: r.get(11)?,
                tokens_in: r.get::<_, i64>(12)? as u64,
                tokens_out: r.get::<_, i64>(13)? as u64,
                cost_usd: r.get(14)?,
                suspect_reason: r.get(15)?,
                error: r.get(16)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn replace_speakers(&self, job_id: &str, speakers: &[Speaker]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM speakers WHERE job_id = ?1", params![job_id])?;
        for s in speakers {
            tx.execute(
                "INSERT INTO speakers (id, job_id, label, display_name, suggested_name, color)
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![s.id, s.job_id, s.label, s.display_name, s.suggested_name, s.color],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_speakers(&self, job_id: &str) -> Result<Vec<Speaker>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, label, display_name, suggested_name, color
             FROM speakers WHERE job_id = ?1 ORDER BY label ASC",
        )?;
        let rows = stmt.query_map(params![job_id], |r| {
            Ok(Speaker {
                id: r.get(0)?,
                job_id: r.get(1)?,
                label: r.get(2)?,
                display_name: r.get(3)?,
                suggested_name: r.get(4)?,
                color: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn rename_speaker(&self, speaker_id: &str, display_name: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE speakers SET display_name = ?2, suggested_name = NULL WHERE id = ?1",
            params![speaker_id, display_name.trim()],
        )?;
        conn.execute(
            "UPDATE segments SET speaker_label = ?2 WHERE speaker_id = ?1",
            params![speaker_id, display_name.trim()],
        )?;
        Ok(())
    }

    pub fn merge_speakers(&self, source_speaker_id: &str, target_speaker_id: &str) -> Result<()> {
        if source_speaker_id == target_speaker_id {
            return Ok(());
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let target_name: String = tx.query_row(
            "SELECT display_name FROM speakers WHERE id = ?1",
            params![target_speaker_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "UPDATE segments SET speaker_id = ?2, speaker_label = ?3 WHERE speaker_id = ?1",
            params![source_speaker_id, target_speaker_id, target_name],
        )?;
        tx.execute(
            "DELETE FROM speakers WHERE id = ?1",
            params![source_speaker_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces unedited segments (or all segments if `preserve_edited == false`) for a job.
    pub fn save_segments(
        &self,
        job_id: &str,
        segments: &[Segment],
        preserve_edited: bool,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        if preserve_edited {
            tx.execute(
                "DELETE FROM segments WHERE job_id = ?1 AND edited = 0",
                params![job_id],
            )?;
        } else {
            tx.execute("DELETE FROM segments WHERE job_id = ?1", params![job_id])?;
        }
        for s in segments {
            tx.execute(
                "INSERT OR REPLACE INTO segments (
                    id, job_id, chunk_id, start_ms, end_ms, speaker_id, speaker_label,
                    text, clean_text, translated_text, edited, suspect, bookmarked
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    s.id,
                    s.job_id,
                    s.chunk_id,
                    s.start_ms as i64,
                    s.end_ms as i64,
                    s.speaker_id,
                    s.speaker_label,
                    s.text,
                    s.clean_text,
                    s.translated_text,
                    s.edited as i32,
                    s.suspect as i32,
                    s.bookmarked as i32,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_segments(&self, job_id: &str) -> Result<Vec<Segment>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, chunk_id, start_ms, end_ms, speaker_id, speaker_label,
                    text, clean_text, translated_text, edited, suspect, bookmarked
             FROM segments WHERE job_id = ?1 ORDER BY start_ms ASC, end_ms ASC",
        )?;
        let rows = stmt.query_map(params![job_id], |r| {
            Ok(Segment {
                id: r.get(0)?,
                job_id: r.get(1)?,
                chunk_id: r.get(2)?,
                start_ms: r.get::<_, i64>(3)? as u64,
                end_ms: r.get::<_, i64>(4)? as u64,
                speaker_id: r.get(5)?,
                speaker_label: r.get(6)?,
                text: r.get(7)?,
                clean_text: r.get(8)?,
                translated_text: r.get(9)?,
                edited: r.get::<_, i32>(10)? != 0,
                suspect: r.get::<_, i32>(11)? != 0,
                bookmarked: r.get::<_, i32>(12)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn update_segment(
        &self,
        segment_id: &str,
        text: Option<&str>,
        speaker_id: Option<&str>,
        bookmarked: Option<bool>,
    ) -> Result<()> {
        let conn = self.lock();
        if let Some(t) = text {
            conn.execute(
                "UPDATE segments SET text = ?2, edited = 1, suspect = 0 WHERE id = ?1",
                params![segment_id, t],
            )?;
        }
        if let Some(sp_id) = speaker_id {
            let sp_name: Option<String> = conn
                .query_row(
                    "SELECT display_name FROM speakers WHERE id = ?1",
                    params![sp_id],
                    |r| r.get(0),
                )
                .optional()?;
            conn.execute(
                "UPDATE segments SET speaker_id = ?2, speaker_label = ?3, edited = 1 WHERE id = ?1",
                params![segment_id, sp_id, sp_name],
            )?;
        }
        if let Some(bm) = bookmarked {
            conn.execute(
                "UPDATE segments SET bookmarked = ?2 WHERE id = ?1",
                params![segment_id, bm as i32],
            )?;
        }
        Ok(())
    }

    pub fn update_segment_clean_or_translated(
        &self,
        segment_id: &str,
        clean_text: Option<&str>,
        translated_text: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock();
        if let Some(ct) = clean_text {
            conn.execute(
                "UPDATE segments SET clean_text = ?2 WHERE id = ?1",
                params![segment_id, ct],
            )?;
        }
        if let Some(tr) = translated_text {
            conn.execute(
                "UPDATE segments SET translated_text = ?2 WHERE id = ?1",
                params![segment_id, tr],
            )?;
        }
        Ok(())
    }

    pub fn split_segment(&self, segment_id: &str, split_char_idx: usize) -> Result<Vec<Segment>> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let seg: Segment = tx
            .query_row(
                "SELECT id, job_id, chunk_id, start_ms, end_ms, speaker_id, speaker_label,
                        text, clean_text, translated_text, edited, suspect, bookmarked
                 FROM segments WHERE id = ?1",
                params![segment_id],
                |r| {
                    Ok(Segment {
                        id: r.get(0)?,
                        job_id: r.get(1)?,
                        chunk_id: r.get(2)?,
                        start_ms: r.get::<_, i64>(3)? as u64,
                        end_ms: r.get::<_, i64>(4)? as u64,
                        speaker_id: r.get(5)?,
                        speaker_label: r.get(6)?,
                        text: r.get(7)?,
                        clean_text: r.get(8)?,
                        translated_text: r.get(9)?,
                        edited: r.get::<_, i32>(10)? != 0,
                        suspect: r.get::<_, i32>(11)? != 0,
                        bookmarked: r.get::<_, i32>(12)? != 0,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound(format!("Segment {segment_id}")))?;

        let chars: Vec<char> = seg.text.chars().collect();
        if split_char_idx == 0 || split_char_idx >= chars.len() {
            return Err(CoreError::InvalidInput(
                "Érvénytelen felosztási pozíció.".into(),
            ));
        }
        let left: String = chars[..split_char_idx].iter().collect();
        let right: String = chars[split_char_idx..].iter().collect();
        let ratio = split_char_idx as f64 / chars.len() as f64;
        let mid_ms = seg.start_ms + ((seg.end_ms.saturating_sub(seg.start_ms)) as f64 * ratio) as u64;

        let new_id = Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE segments SET end_ms = ?2, text = ?3, edited = 1 WHERE id = ?1",
            params![seg.id, mid_ms as i64, left.trim()],
        )?;
        tx.execute(
            "INSERT INTO segments (id, job_id, chunk_id, start_ms, end_ms, speaker_id, speaker_label, text, edited, suspect, bookmarked)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,1,0,0)",
            params![
                new_id,
                seg.job_id,
                seg.chunk_id,
                mid_ms as i64,
                seg.end_ms as i64,
                seg.speaker_id,
                seg.speaker_label,
                right.trim()
            ],
        )?;
        tx.commit()?;
        drop(conn);
        self.list_segments(&seg.job_id)
    }

    pub fn merge_adjacent_segments(&self, first_id: &str, second_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (t1, s1): (String, i64) = tx.query_row(
            "SELECT text, start_ms FROM segments WHERE id = ?1",
            params![first_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (t2, e2): (String, i64) = tx.query_row(
            "SELECT text, end_ms FROM segments WHERE id = ?1",
            params![second_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let combined = format!("{} {}", t1.trim(), t2.trim());
        tx.execute(
            "UPDATE segments SET start_ms = ?2, end_ms = ?3, text = ?4, edited = 1 WHERE id = ?1",
            params![first_id, s1, e2, combined],
        )?;
        tx.execute("DELETE FROM segments WHERE id = ?1", params![second_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn find_and_replace(&self, job_id: &str, find: &str, replace: &str) -> Result<usize> {
        if find.is_empty() {
            return Ok(0);
        }
        let segs = self.list_segments(job_id)?;
        let mut count = 0usize;
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for s in segs {
            if s.text.contains(find) {
                let updated = s.text.replace(find, replace);
                tx.execute(
                    "UPDATE segments SET text = ?2, edited = 1 WHERE id = ?1",
                    params![s.id, updated],
                )?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn search_library(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        // Quote each whitespace token for safe FTS5 prefix search
        let fts_query = trimmed
            .split_whitespace()
            .map(|tok| format!("\"{}\"*", tok.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");

        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT f.job_id, j.title, f.segment_id, s.start_ms, s.end_ms, s.speaker_label,
                    snippet(segments_fts, 2, '[', ']', '…', 14)
             FROM segments_fts f
             JOIN segments s ON s.id = f.segment_id
             JOIN jobs j ON j.id = f.job_id
             WHERE segments_fts MATCH ?1
             ORDER BY bm25(segments_fts)
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts_query, limit as i64], |r| {
            Ok(SearchHit {
                job_id: r.get(0)?,
                job_title: r.get(1)?,
                segment_id: r.get(2)?,
                start_ms: r.get::<_, i64>(3)? as u64,
                end_ms: r.get::<_, i64>(4)? as u64,
                speaker_label: r.get(5)?,
                snippet: r.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn insert_ai_output(&self, output: &AiOutput) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO ai_outputs (id, job_id, kind, title, prompt, content_md, model, tokens_in, tokens_out, cost_usd, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                output.id,
                output.job_id,
                output.kind,
                output.title,
                output.prompt,
                output.content_md,
                output.model,
                output.tokens_in as i64,
                output.tokens_out as i64,
                output.cost_usd,
                output.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_ai_outputs(&self, job_id: &str) -> Result<Vec<AiOutput>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, job_id, kind, title, prompt, content_md, model, tokens_in, tokens_out, cost_usd, created_at
             FROM ai_outputs WHERE job_id = ?1 ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![job_id], |r| {
            let dt_s: String = r.get(10)?;
            Ok(AiOutput {
                id: r.get(0)?,
                job_id: r.get(1)?,
                kind: r.get(2)?,
                title: r.get(3)?,
                prompt: r.get(4)?,
                content_md: r.get(5)?,
                model: r.get(6)?,
                tokens_in: r.get::<_, i64>(7)? as u64,
                tokens_out: r.get::<_, i64>(8)? as u64,
                cost_usd: r.get(9)?,
                created_at: DateTime::parse_from_rfc3339(&dt_s)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_job_details(&self, job_id: &str) -> Result<JobDetails> {
        Ok(JobDetails {
            job: self.get_job(job_id)?,
            chunks: self.list_chunks(job_id)?,
            speakers: self.list_speakers(job_id)?,
            segments: self.list_segments(job_id)?,
            ai_outputs: self.list_ai_outputs(job_id)?,
        })
    }

    pub fn save_glossary(&self, glossary: &Glossary) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO glossaries (id, name, terms_json, created_at) VALUES (?1,?2,?3,?4)",
            params![
                glossary.id,
                glossary.name,
                serde_json::to_string(&glossary.terms)?,
                glossary.created_at.to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn list_glossaries(&self) -> Result<Vec<Glossary>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, terms_json, created_at FROM glossaries ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let tj: String = r.get(2)?;
            let dt: String = r.get(3)?;
            Ok(Glossary {
                id: r.get(0)?,
                name: r.get(1)?,
                terms: serde_json::from_str(&tj).unwrap_or_default(),
                created_at: DateTime::parse_from_rfc3339(&dt)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn delete_glossary(&self, id: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM glossaries WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_job(id: &str, status: JobStatus) -> Job {
        Job {
            id: id.into(),
            title: "Magyar interjú".into(),
            source_path: "C:/audio/interju.mp3".into(),
            proxy_path: None,
            fingerprint: "abc123".into(),
            duration_ms: 120_000,
            mode: ProcessingMode::Standard,
            status,
            lang_hint: Some("hu".into()),
            model: "gemini-2.5-flash".into(),
            options: JobOptions::default(),
            cost_usd_est: 0.05,
            cost_usd_actual: 0.04,
            incognito: false,
            tags: vec!["interjú".into()],
            project_name: None,
            waveform_peaks: vec![0.1, 0.5, 0.9],
            created_at: Utc::now(),
            updated_at: Utc::now(),
            error: None,
        }
    }

    #[test]
    fn fts5_hungarian_diacritic_insensitive_search() {
        let db = Database::open_in_memory().unwrap();
        let job = sample_job("j1", JobStatus::Done);
        db.insert_job(&job).unwrap();

        let seg = Segment {
            id: "s1".into(),
            job_id: "j1".into(),
            chunk_id: None,
            start_ms: 1000,
            end_ms: 4000,
            speaker_id: None,
            speaker_label: Some("Beszélő 1".into()),
            text: "Árvíztűrő tükörfúrógép és mesterséges intelligencia.".into(),
            clean_text: None,
            translated_text: None,
            edited: false,
            suspect: false,
            bookmarked: false,
        };
        db.save_segments("j1", &[seg], false).unwrap();

        let hits = db.search_library("arvizturo tukorfurogep", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].segment_id, "s1");
    }

    #[test]
    fn startup_reconciliation_pauses_in_flight_jobs() {
        let db = Database::open_in_memory().unwrap();
        db.insert_job(&sample_job("j1", JobStatus::Transcribing)).unwrap();
        db.insert_job(&sample_job("j2", JobStatus::Done)).unwrap();
        db.insert_job(&sample_job("j3", JobStatus::Cancelling)).unwrap();

        let count = db.reconcile_in_flight_jobs().unwrap();
        assert_eq!(count, 2);
        assert_eq!(db.get_job("j1").unwrap().status, JobStatus::Paused);
        assert_eq!(db.get_job("j2").unwrap().status, JobStatus::Done);
        assert_eq!(db.get_job("j3").unwrap().status, JobStatus::Cancelled);
    }

    #[test]
    fn split_and_merge_segments_work() {
        let db = Database::open_in_memory().unwrap();
        db.insert_job(&sample_job("j1", JobStatus::Done)).unwrap();
        let seg = Segment {
            id: "s1".into(),
            job_id: "j1".into(),
            chunk_id: None,
            start_ms: 0,
            end_ms: 10_000,
            speaker_id: None,
            speaker_label: None,
            text: "Első mondat. Második mondat.".into(),
            clean_text: None,
            translated_text: None,
            edited: false,
            suspect: false,
            bookmarked: false,
        };
        db.save_segments("j1", &[seg], false).unwrap();

        let after_split = db.split_segment("s1", 12).unwrap();
        assert_eq!(after_split.len(), 2);
        assert_eq!(after_split[0].text, "Első mondat.");
        assert_eq!(after_split[1].text, "Második mondat.");

        db.merge_adjacent_segments(&after_split[0].id, &after_split[1].id)
            .unwrap();
        let after_merge = db.list_segments("j1").unwrap();
        assert_eq!(after_merge.len(), 1);
        assert_eq!(after_merge[0].text, "Első mondat. Második mondat.");
    }
}
