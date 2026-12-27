use crate::audio;
use crate::backends::{ChunkContext, TranscriptionBackend};
use crate::config::AppConfig;
use crate::db::Database;
use crate::diarize;
use crate::error::{CoreError, Result};
use crate::merge;
use crate::models::*;
use chrono::Utc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex, Semaphore};
use uuid::Uuid;

#[derive(Clone)]
pub struct JobEngine {
    pub db: Database,
    pub cfg: AppConfig,
    events: broadcast::Sender<JobProgressEvent>,
    control_flags: Arc<Mutex<HashMap<String, ControlSignal>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlSignal {
    Run,
    Pause,
    Cancel,
}

impl JobEngine {
    pub fn new(db: Database, cfg: AppConfig) -> Self {
        let (tx, _) = broadcast::channel(256);
        Self {
            db,
            cfg,
            events: tx,
            control_flags: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<JobProgressEvent> {
        self.events.subscribe()
    }

    fn emit(&self, ev: JobProgressEvent) {
        let _ = self.events.send(ev);
    }

    pub async fn request_pause(&self, job_id: &str) {
        self.control_flags
            .lock()
            .await
            .insert(job_id.to_string(), ControlSignal::Pause);
        let _ = self.db.set_job_status(job_id, JobStatus::Paused, None);
    }

    pub async fn request_cancel(&self, job_id: &str) {
        self.control_flags
            .lock()
            .await
            .insert(job_id.to_string(), ControlSignal::Cancel);
        let _ = self.db.set_job_status(job_id, JobStatus::Cancelling, None);
    }

    async fn check_signal(&self, job_id: &str) -> Result<()> {
        let sig = self
            .control_flags
            .lock()
            .await
            .get(job_id)
            .copied()
            .unwrap_or(ControlSignal::Run);
        match sig {
            ControlSignal::Run => Ok(()),
            ControlSignal::Pause => Err(CoreError::Paused("Felhasználó által szüneteltetve".into())),
            ControlSignal::Cancel => Err(CoreError::Cancelled),
        }
    }

    pub fn create_job(&self, source_path: &Path, options: JobOptions) -> Result<Job> {
        if !source_path.exists() {
            return Err(CoreError::NotFound(format!(
                "A forrásfájl nem található: {}",
                source_path.display()
            )));
        }
        let fingerprint = audio::compute_fingerprint(source_path)?;
        let title = source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Névtelen felvétel")
            .to_string();

        let now = Utc::now();
        let job = Job {
            id: Uuid::new_v4().to_string(),
            title,
            source_path: source_path.to_string_lossy().to_string(),
            proxy_path: None,
            fingerprint,
            duration_ms: 0,
            mode: options.mode,
            status: JobStatus::Queued,
            lang_hint: options.lang_hint.clone(),
            model: options.model.clone(),
            cost_usd_est: 0.0,
            cost_usd_actual: 0.0,
            incognito: options.incognito,
            tags: options.tags.clone(),
            project_name: options.project_name.clone(),
            waveform_peaks: Vec::new(),
            options,
            created_at: now,
            updated_at: now,
            error: None,
        };
        self.db.insert_job(&job)?;
        Ok(job)
    }

    /// Runs (or resumes) a job end-to-end: probe -> extract -> VAD chunking -> transcribe -> diarize -> merge -> done.
    pub async fn run_job(
        &self,
        job_id: &str,
        backend: Arc<dyn TranscriptionBackend>,
    ) -> Result<JobDetails> {
        self.cfg.ensure_dirs()?;
        self.control_flags
            .lock()
            .await
            .insert(job_id.to_string(), ControlSignal::Run);

        let mut job = self.db.get_job(job_id)?;
        let source = PathBuf::from(&job.source_path);

        // 1. Probe & Extract (skip if chunks already exist from a paused run)
        let mut existing_chunks = self.db.list_chunks(job_id)?;
        let mut speech_intervals = Vec::new();
        let mut channel_mode = false;

        if existing_chunks.is_empty() {
            self.db.set_job_status(job_id, JobStatus::Probing, None)?;
            self.emit(JobProgressEvent {
                job_id: job_id.into(),
                status: JobStatus::Probing,
                completed_chunks: 0,
                total_chunks: 0,
                progress_pct: 2.0,
                cost_usd_actual: job.cost_usd_actual,
                message: "Médiafájl elemzése (ffprobe)...".into(),
            });

            let probe = audio::probe_media(&self.cfg, &source).await?;
            job.duration_ms = probe.duration_ms;
            let est = backend.estimate_cost(&self.cfg, probe.duration_ms as f64 / 1000.0, &job.options);
            job.cost_usd_est = est.estimated_usd;
            self.db.update_job(&job)?;

            self.check_signal(job_id).await?;

            // 2. Extract unified .m4a proxy (and optional stereo split)
            self.db.set_job_status(job_id, JobStatus::Extracting, None)?;
            self.emit(JobProgressEvent {
                job_id: job_id.into(),
                status: JobStatus::Extracting,
                completed_chunks: 0,
                total_chunks: 0,
                progress_pct: 8.0,
                cost_usd_actual: job.cost_usd_actual,
                message: "Hang kinyerése és normalizálása (.m4a proxy)...".into(),
            });

            let proxy_path = self.cfg.cache_dir.join("proxies").join(format!("{job_id}.m4a"));
            audio::extract_audio_proxy(&self.cfg, &source, &proxy_path, None).await?;
            job.proxy_path = Some(proxy_path.to_string_lossy().to_string());

            // 3. Streamed VAD + waveform
            self.db.set_job_status(job_id, JobStatus::Chunking, None)?;
            let (intervals, peaks) =
                audio::analyze_speech_and_waveform(&self.cfg, &proxy_path, probe.duration_ms).await?;
            speech_intervals = intervals;
            job.waveform_peaks = peaks;
            self.db.update_job(&job)?;

            channel_mode = job.options.split_stereo_channels && probe.distinct_stereo_channels;
            let mut channel_files: Vec<(u32, PathBuf)> = Vec::new();
            if channel_mode {
                let left_p = self.cfg.cache_dir.join("proxies").join(format!("{job_id}_ch0.m4a"));
                let right_p = self.cfg.cache_dir.join("proxies").join(format!("{job_id}_ch1.m4a"));
                audio::extract_audio_proxy(&self.cfg, &source, &left_p, Some("c0")).await?;
                audio::extract_audio_proxy(&self.cfg, &source, &right_p, Some("c1")).await?;
                channel_files.push((0, left_p));
                channel_files.push((1, right_p));
            } else {
                channel_files.push((0, proxy_path.clone()));
            }

            let chunk_dir = self.cfg.cache_dir.join("chunks").join(job_id);
            for (ch_idx, ch_audio) in channel_files {
                let planned = audio::plan_chunks_with_timemap(
                    &speech_intervals,
                    ch_idx,
                    job.options.target_chunk_secs,
                    job.options.max_chunk_secs,
                    job.options.overlap_secs,
                );
                for p in planned {
                    let dest = chunk_dir.join(format!("chunk_ch{}_idx{:04}.m4a", ch_idx, p.idx));
                    let cut_path = audio::cut_chunk_audio(&self.cfg, &ch_audio, &p, &dest).await?;
                    let rec = ChunkRecord {
                        id: Uuid::new_v4().to_string(),
                        job_id: job_id.to_string(),
                        idx: p.idx,
                        channel_idx: ch_idx,
                        offset_ms: p.offset_ms,
                        dur_ms: p.compressed_dur_ms,
                        speech_ms: p.speech_ms,
                        time_map: p.time_map,
                        audio_path: Some(cut_path.to_string_lossy().to_string()),
                        status: ChunkStatus::Pending,
                        attempts: 0,
                        raw_json: None,
                        tokens_in: 0,
                        tokens_out: 0,
                        cost_usd: 0.0,
                        suspect_reason: None,
                        error: None,
                    };
                    self.db.upsert_chunk(&rec)?;
                }
            }
            existing_chunks = self.db.list_chunks(job_id)?;
        }

        // Collect glossary terms
        let mut glossary_terms = job.options.custom_terms.clone();
        if let Some(gid) = &job.options.glossary_id {
            if let Ok(all) = self.db.list_glossaries() {
                if let Some(g) = all.into_iter().find(|x| &x.id == gid) {
                    glossary_terms.extend(g.terms);
                }
            }
        }

        // 4. Transcribe pending/failed chunks with concurrency semaphore + hard cost caps
        self.db.set_job_status(job_id, JobStatus::Transcribing, None)?;
        let total_chunks = existing_chunks.len() as u32;
        let sem = Arc::new(Semaphore::new(self.cfg.max_concurrency.max(1)));
        let pending: Vec<ChunkRecord> = existing_chunks
            .into_iter()
            .filter(|c| matches!(c.status, ChunkStatus::Pending | ChunkStatus::Failed))
            .collect();

        let completed_initial = total_chunks.saturating_sub(pending.len() as u32);
        let completed_counter = Arc::new(std::sync::atomic::AtomicU32::new(completed_initial));

        let mut handles = Vec::new();
        for chunk in pending {
            let permit = sem.clone().acquire_owned().await.unwrap();
            let engine = self.clone();
            let backend = backend.clone();
            let job_clone = job.clone();
            let glossary_clone = glossary_terms.clone();
            let counter = completed_counter.clone();
            let jid = job_id.to_string();

            handles.push(tokio::spawn(async move {
                let _permit = permit;
                engine.check_signal(&jid).await?;
                engine.check_cost_caps(&job_clone)?;

                let mut rec = chunk;
                rec.status = ChunkStatus::Running;
                rec.attempts += 1;
                engine.db.upsert_chunk(&rec)?;

                let audio_path = PathBuf::from(rec.audio_path.as_deref().unwrap_or(""));
                let mut ctx = ChunkContext {
                    chunk_idx: rec.idx,
                    total_chunks,
                    lang_hint: job_clone.lang_hint.clone(),
                    model: job_clone.model.clone(),
                    mode: job_clone.mode,
                    glossary_terms: glossary_clone,
                    enable_diarization: job_clone.options.enable_diarization && !channel_mode,
                    strip_fillers: job_clone.options.strip_fillers_during_transcription,
                    strict_retry: false,
                };

                let res = match backend.transcribe_chunk(&audio_path, &ctx).await {
                    Ok(r) => Ok(r),
                    Err(CoreError::InvalidModelOutput(_)) => {
                        ctx.strict_retry = true;
                        rec.attempts += 1;
                        backend.transcribe_chunk(&audio_path, &ctx).await
                    }
                    Err(e) => Err(e),
                };

                match res {
                    Ok(tr) => {
                        let suspect = merge::evaluate_chunk_suspect(&rec, &tr.transcript);
                        rec.raw_json = Some(tr.raw_json);
                        rec.tokens_in = tr.tokens_in;
                        rec.tokens_out = tr.tokens_out;
                        rec.cost_usd = tr.cost_usd;
                        rec.suspect_reason = suspect.clone();
                        rec.status = if suspect.is_some() {
                            ChunkStatus::Suspect
                        } else {
                            ChunkStatus::Done
                        };
                        rec.error = None;
                        engine.db.upsert_chunk(&rec)?;

                        let new_cost = engine.db.add_job_cost(&jid, tr.cost_usd)?;
                        let done = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        let pct = 15.0 + (done as f32 / total_chunks.max(1) as f32) * 75.0;
                        engine.emit(JobProgressEvent {
                            job_id: jid.clone(),
                            status: JobStatus::Transcribing,
                            completed_chunks: done,
                            total_chunks,
                            progress_pct: pct,
                            cost_usd_actual: new_cost,
                            message: format!("Átírás: {done}/{total_chunks} darab kész"),
                        });
                        Ok(())
                    }
                    Err(e) => {
                        rec.status = ChunkStatus::Failed;
                        rec.error = Some(e.to_string());
                        engine.db.upsert_chunk(&rec)?;
                        Err(e)
                    }
                }
            }));
        }

        let mut first_err: Option<CoreError> = None;
        for h in handles {
            match h.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                Err(join_err) => {
                    if first_err.is_none() {
                        first_err = Some(CoreError::Audio(format!("Worker hiba: {join_err}")));
                    }
                }
            }
        }

        if let Some(err) = first_err {
            match &err {
                CoreError::Paused(msg) => {
                    self.db.set_job_status(job_id, JobStatus::Paused, Some(msg))?;
                }
                CoreError::Cancelled => {
                    self.db.set_job_status(job_id, JobStatus::Cancelled, None)?;
                }
                CoreError::CostCapExceeded(msg) => {
                    self.db.set_job_status(job_id, JobStatus::Paused, Some(msg))?;
                }
                _ => {
                    self.db
                        .set_job_status(job_id, JobStatus::Failed, Some(&err.to_string()))?;
                }
            }
            return Err(err);
        }

        // 5. Merge + Diarization reconciliation
        self.db.set_job_status(job_id, JobStatus::Merging, None)?;
        let chunks = self.db.list_chunks(job_id)?;
        let (mut segments, hints) =
            merge::merge_chunks_to_segments(job_id, &chunks, &speech_intervals, channel_mode);
        let speakers = diarize::reconcile_speakers(job_id, &mut segments, &hints, channel_mode);

        self.db.replace_speakers(job_id, &speakers)?;
        self.db.save_segments(job_id, &segments, true)?;

        // Clean up temporary chunk audio files (keep unified .m4a proxy if configured)
        let chunk_dir = self.cfg.cache_dir.join("chunks").join(job_id);
        let _ = std::fs::remove_dir_all(&chunk_dir);
        if !job.options.keep_audio_proxy {
            if let Some(p) = &job.proxy_path {
                let _ = std::fs::remove_file(p);
            }
        }

        self.db.set_job_status(job_id, JobStatus::Done, None)?;
        let details = self.db.get_job_details(job_id)?;
        self.emit(JobProgressEvent {
            job_id: job_id.into(),
            status: JobStatus::Done,
            completed_chunks: total_chunks,
            total_chunks,
            progress_pct: 100.0,
            cost_usd_actual: details.job.cost_usd_actual,
            message: "Átírás elkészült!".into(),
        });

        Ok(details)
    }

    /// Re-runs a single suspect/failed chunk (optionally with a stronger model like Pro).
    pub async fn retry_chunk(
        &self,
        job_id: &str,
        chunk_id: &str,
        override_model: Option<String>,
        backend: Arc<dyn TranscriptionBackend>,
    ) -> Result<JobDetails> {
        let mut job = self.db.get_job(job_id)?;
        if let Some(m) = override_model {
            job.model = m.clone();
            job.options.model = m;
            self.db.update_job(&job)?;
        }
        let chunks = self.db.list_chunks(job_id)?;
        let mut target = chunks
            .into_iter()
            .find(|c| c.id == chunk_id)
            .ok_or_else(|| CoreError::NotFound(format!("Chunk {chunk_id}")))?;

        // Re-cut chunk from proxy if temp file was cleaned up
        let need_recut = target
            .audio_path
            .as_deref()
            .map(|p| !Path::new(p).exists())
            .unwrap_or(true);
        if need_recut {
            let proxy = job
                .proxy_path
                .as_deref()
                .ok_or_else(|| CoreError::NotFound("A hang-proxy fájl már törlődött.".into()))?;
            let planned = audio::PlannedChunk {
                idx: target.idx,
                channel_idx: target.channel_idx,
                offset_ms: target.offset_ms,
                compressed_dur_ms: target.dur_ms,
                speech_ms: target.speech_ms,
                time_map: target.time_map.clone(),
            };
            let dest = self
                .cfg
                .cache_dir
                .join("chunks")
                .join(job_id)
                .join(format!("retry_{}.m4a", target.id));
            let p = audio::cut_chunk_audio(&self.cfg, Path::new(proxy), &planned, &dest).await?;
            target.audio_path = Some(p.to_string_lossy().to_string());
        }

        target.status = ChunkStatus::Pending;
        target.suspect_reason = None;
        target.error = None;
        self.db.upsert_chunk(&target)?;

        self.run_job(job_id, backend).await
    }

    fn check_cost_caps(&self, job: &Job) -> Result<()> {
        let fresh = self.db.get_job(&job.id)?;
        if let Some(cap) = fresh.options.job_cost_cap_usd {
            if fresh.cost_usd_actual >= cap {
                return Err(CoreError::CostCapExceeded(format!(
                    "Job költségplafon elérve (${:.3} / ${:.2}).",
                    fresh.cost_usd_actual, cap
                )));
            }
        }
        if fresh.cost_usd_est > 0.05 && fresh.cost_usd_actual > fresh.cost_usd_est * 1.5 {
            return Err(CoreError::CostCapExceeded(format!(
                "A tényleges költség (${:.3}) meghaladta a becslés 1,5×-esét (${:.3}).",
                fresh.cost_usd_actual, fresh.cost_usd_est
            )));
        }
        if let Some(mcap) = self.cfg.monthly_cost_cap_usd {
            let monthly = self.db.monthly_actual_cost_usd()?;
            if monthly >= mcap {
                return Err(CoreError::CostCapExceeded(format!(
                    "Havi költségplafon elérve (${:.2} / ${:.2}).",
                    monthly, mcap
                )));
            }
        }
        Ok(())
    }

    /// Runs AI post-processing (Summary, Template, Q&A, Clean Read, Translation) on a completed job.
    pub async fn run_ai_post_process(
        &self,
        job_id: &str,
        kind: &str,
        title: &str,
        prompt: &str,
        model: Option<&str>,
        backend: Arc<dyn TranscriptionBackend>,
    ) -> Result<AiOutput> {
        let details = self.db.get_job_details(job_id)?;
        let transcript_text = crate::exporters::text::render_markdown(&details, false);
        let use_model = model.unwrap_or(&details.job.options.ai_model);

        let sys = "Te egy magyar nyelvű szakértő átirat-elemző asszisztens vagy. Mindig pontosan az átirat tartalmára támaszkodj, ne találj ki tényeket, és használj [MM:SS] időbélyeg-hivatkozásokat.";
        let full_prompt = format!("{prompt}\n\n---\nÁTIRAT:\n{transcript_text}");

        let res = backend.run_text_prompt(use_model, sys, &full_prompt).await?;
        let output = AiOutput {
            id: Uuid::new_v4().to_string(),
            job_id: job_id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            prompt: prompt.to_string(),
            content_md: res.content,
            model: use_model.to_string(),
            tokens_in: res.tokens_in,
            tokens_out: res.tokens_out,
            cost_usd: res.cost_usd,
            created_at: Utc::now(),
        };
        self.db.insert_ai_output(&output)?;
        Ok(output)
    }

    /// Generates "Clean Read" or Translated layer for all segments in a job.
    pub async fn generate_segment_layer(
        &self,
        job_id: &str,
        target_lang: Option<&str>,
        backend: Arc<dyn TranscriptionBackend>,
    ) -> Result<usize> {
        let details = self.db.get_job_details(job_id)?;
        if details.segments.is_empty() {
            return Ok(0);
        }
        let mut updated = 0usize;
        for batch in details.segments.chunks(40) {
            let payload: Vec<serde_json::Value> = batch
                .iter()
                .map(|s| serde_json::json!({ "id": s.id, "text": s.text }))
                .collect();
            let sys = if let Some(lang) = target_lang {
                format!("Fordítsd le az alábbi JSON tömb minden `text` mezőjét {lang} nyelvre. Csak érvényes JSON tömböt adj vissza `[{{ \"id\": \"...\", \"text\": \"...\" }}]` formátumban.")
            } else {
                "Tisztítsd meg az alábbi JSON tömb minden `text` mezőjét: távolítsd el a töltelékszavakat (ööö, hát, ugye, ismétlések), javítsd a központozást, de tartsd meg a jelentést. Csak érvényes JSON tömböt adj vissza `[{\"id\":\"...\",\"text\":\"...\"}]` formátumban.".to_string()
            };
            let res = backend
                .run_text_prompt(
                    &details.job.options.ai_model,
                    &sys,
                    &serde_json::to_string(&payload)?,
                )
                .await?;
            let clean_json = res
                .content
                .trim()
                .trim_start_matches("```json")
                .trim_start_matches("```")
                .trim_end_matches("```")
                .trim();
            if let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(clean_json) {
                for item in items {
                    if let (Some(id), Some(txt)) = (item["id"].as_str(), item["text"].as_str()) {
                        if target_lang.is_some() {
                            self.db
                                .update_segment_clean_or_translated(id, None, Some(txt))?;
                        } else {
                            self.db
                                .update_segment_clean_or_translated(id, Some(txt), None)?;
                        }
                        updated += 1;
                    }
                }
            }
        }
        Ok(updated)
    }

    /// Incognito cleanup: deletes audio proxy, chunks, and DB record completely.
    pub fn purge_job_completely(&self, job_id: &str) -> Result<()> {
        if let Ok(job) = self.db.get_job(job_id) {
            if let Some(p) = job.proxy_path {
                let _ = std::fs::remove_file(p);
            }
        }
        let _ = std::fs::remove_dir_all(self.cfg.cache_dir.join("chunks").join(job_id));
        self.db.delete_job(job_id)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backends::fake::FakeBackend;

    #[tokio::test]
    async fn engine_enforces_hard_cost_cap_and_pauses_job() {
        let db = Database::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = AppConfig::default();
        cfg.data_dir = tmp.path().join("data");
        cfg.cache_dir = tmp.path().join("cache");
        cfg.ensure_dirs().unwrap();

        let engine = JobEngine::new(db.clone(), cfg);
        let dummy_src = tmp.path().join("sample.m4a");
        std::fs::write(&dummy_src, b"dummy").unwrap();

        let mut opts = JobOptions::default();
        opts.job_cost_cap_usd = Some(0.05);
        let job = engine.create_job(&dummy_src, opts).unwrap();

        // Pre-populate 3 chunks so we don't need ffmpeg in this unit test
        for idx in 0..3u32 {
            db.upsert_chunk(&ChunkRecord {
                id: format!("c{idx}"),
                job_id: job.id.clone(),
                idx,
                channel_idx: 0,
                offset_ms: idx as u64 * 60_000,
                dur_ms: 60_000,
                speech_ms: 60_000,
                time_map: vec![],
                audio_path: Some(dummy_src.to_string_lossy().to_string()),
                status: ChunkStatus::Pending,
                attempts: 0,
                raw_json: None,
                tokens_in: 0,
                tokens_out: 0,
                cost_usd: 0.0,
                suspect_reason: None,
                error: None,
            })
            .unwrap();
        }

        // First chunk costs $0.06 -> exceeds $0.05 cap on next chunk!
        let backend = Arc::new(FakeBackend::with_cost(0.06));
        let mut cfg_single = engine.cfg.clone();
        cfg_single.max_concurrency = 1;
        let engine_seq = JobEngine::new(db.clone(), cfg_single);
        let res = engine_seq.run_job(&job.id, backend).await;
        assert!(matches!(res, Err(CoreError::CostCapExceeded(_))));
        assert_eq!(db.get_job(&job.id).unwrap().status, JobStatus::Paused);
    }
}
