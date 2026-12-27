use atiratolo_core::backends::{
    estimate_gemini_cost, fake::FakeBackend, gemini_api::GeminiApiBackend,
    vertex_ai::VertexAiBackend, RemoteModelInfo, TranscriptionBackend,
};
use atiratolo_core::diarize::{check_diarization_model, DiarizationModelStatus};
use atiratolo_core::exporters::{
    export_to_file, integrations, text, ExportFormat,
};
use atiratolo_core::extras::{
    clip_exporter, dictation, forced_aligner, recorder, url_ingest,
};
use atiratolo_core::models::*;
use atiratolo_core::secrets::SecretStore;
use atiratolo_core::{AppConfig, Database, JobEngine};
use chrono::Utc;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, State};
use tokio::sync::Mutex;
use uuid::Uuid;

pub struct AppState {
    pub db: Database,
    pub cfg: Mutex<AppConfig>,
    pub engine: Mutex<JobEngine>,
    pub active_recording: Mutex<Option<recorder::ActiveRecording>>,
}

impl AppState {
    async fn resolve_backend(&self, use_fake: bool) -> Result<Arc<dyn TranscriptionBackend>, String> {
        let cfg = self.cfg.lock().await.clone();
        if use_fake {
            return Ok(Arc::new(FakeBackend::new()));
        }
        let secrets = SecretStore::new();
        if cfg.api_tier == ApiTier::VertexEu {
            let project = cfg
                .vertex_project_id
                .clone()
                .ok_or("Vertex AI projekt ID nincs beállítva.")?;
            let token = secrets
                .get_vertex_token()
                .map_err(|e| e.to_string())?
                .ok_or("Vertex AI OAuth/ADC token nincs beállítva.")?;
            return Ok(Arc::new(VertexAiBackend::new(
                project,
                cfg.vertex_region.clone(),
                token,
                cfg,
            )));
        }
        let key = secrets
            .get_gemini_api_key()
            .map_err(|e| e.to_string())?
            .ok_or("Nincs beállítva Gemini API-kulcs! Add meg a Beállításokban vagy az Onboarding varázslóban.")?;
        Ok(Arc::new(GeminiApiBackend::new(key, cfg)))
    }
}

#[derive(serde::Serialize)]
struct AuthStatus {
    has_api_key: bool,
    has_vertex_token: bool,
    has_notion_token: bool,
    api_tier: ApiTier,
    monthly_cost_usd: f64,
    monthly_cap_usd: Option<f64>,
    diarization_model: DiarizationModelStatus,
}

#[tauri::command]
async fn get_auth_status(state: State<'_, AppState>) -> Result<AuthStatus, String> {
    let secrets = SecretStore::new();
    let cfg = state.cfg.lock().await.clone();
    let monthly = state
        .db
        .monthly_actual_cost_usd()
        .map_err(|e| e.to_string())?;
    Ok(AuthStatus {
        has_api_key: secrets.has_gemini_api_key(),
        has_vertex_token: secrets.get_vertex_token().ok().flatten().is_some(),
        has_notion_token: secrets.get_notion_token().ok().flatten().is_some(),
        api_tier: cfg.api_tier,
        monthly_cost_usd: monthly,
        monthly_cap_usd: cfg.monthly_cost_cap_usd,
        diarization_model: check_diarization_model(&cfg),
    })
}

#[tauri::command]
async fn set_api_key(key: String) -> Result<(), String> {
    SecretStore::new()
        .set_gemini_api_key(&key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_vertex_token(token: String) -> Result<(), String> {
    SecretStore::new()
        .set_vertex_token(&token)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_notion_token(token: String) -> Result<(), String> {
    SecretStore::new()
        .set_notion_token(&token)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_api_connection(state: State<'_, AppState>) -> Result<Vec<RemoteModelInfo>, String> {
    let backend = state.resolve_backend(false).await?;
    let models = backend.list_models().await.map_err(|e| e.to_string())?;
    let _ = backend.cleanup_orphaned_uploads().await;
    Ok(models)
}

#[tauri::command]
async fn get_config(state: State<'_, AppState>) -> Result<AppConfig, String> {
    Ok(state.cfg.lock().await.clone())
}

#[tauri::command]
async fn update_config(state: State<'_, AppState>, config: AppConfig) -> Result<(), String> {
    config.ensure_dirs().map_err(|e| e.to_string())?;
    let json = serde_json::to_string(&config).map_err(|e| e.to_string())?;
    state
        .db
        .set_setting("app_config", &json)
        .map_err(|e| e.to_string())?;
    *state.cfg.lock().await = config.clone();
    *state.engine.lock().await = JobEngine::new(state.db.clone(), config);
    Ok(())
}

#[tauri::command]
async fn estimate_file_cost(
    state: State<'_, AppState>,
    source_path: String,
    options: JobOptions,
) -> Result<(MediaProbe, CostEstimate), String> {
    let cfg = state.cfg.lock().await.clone();
    let probe = atiratolo_core::audio::probe_media(&cfg, &PathBuf::from(source_path))
        .await
        .map_err(|e| e.to_string())?;
    let est = estimate_gemini_cost(&cfg, probe.duration_ms as f64 / 1000.0, &options);
    Ok((probe, est))
}

#[tauri::command]
async fn create_and_start_job(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    source_path: String,
    options: JobOptions,
    use_fake: Option<bool>,
) -> Result<Job, String> {
    let engine = state.engine.lock().await.clone();
    let job = engine
        .create_job(&PathBuf::from(&source_path), options)
        .map_err(|e| e.to_string())?;
    let backend = state.resolve_backend(use_fake.unwrap_or(false)).await?;
    let jid = job.id.clone();

    let mut rx = engine.subscribe();
    let app_ev = app.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            let _ = app_ev.emit("job-progress", &ev);
        }
    });

    let cfg_webhook = state.cfg.lock().await.webhook_url.clone();
    let app_done = app.clone();
    tokio::spawn(async move {
        match engine.run_job(&jid, backend).await {
            Ok(details) => {
                if let Some(url) = cfg_webhook {
                    if !url.trim().is_empty() {
                        let _ = integrations::send_webhook(&url, &details).await;
                    }
                }
            }
            Err(e) => {
                let st = engine
                    .db
                    .get_job(&jid)
                    .map(|j| j.status)
                    .unwrap_or(JobStatus::Failed);
                let _ = app_done.emit(
                    "job-progress",
                    &JobProgressEvent {
                        job_id: jid,
                        status: st,
                        completed_chunks: 0,
                        total_chunks: 0,
                        progress_pct: 0.0,
                        cost_usd_actual: 0.0,
                        message: e.to_string(),
                    },
                );
            }
        }
    });

    Ok(job)
}

#[tauri::command]
async fn ingest_url_and_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    url: String,
    options: JobOptions,
) -> Result<Job, String> {
    let cfg = state.cfg.lock().await.clone();
    let path = url_ingest::download_audio_from_url(&cfg, &url)
        .await
        .map_err(|e| e.to_string())?;
    create_and_start_job(
        app,
        state,
        path.to_string_lossy().to_string(),
        options,
        Some(false),
    )
    .await
}

#[tauri::command]
async fn list_jobs(state: State<'_, AppState>) -> Result<Vec<Job>, String> {
    state.db.list_jobs().map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_job_details(state: State<'_, AppState>, job_id: String) -> Result<JobDetails, String> {
    state.db.get_job_details(&job_id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn pause_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state.engine.lock().await.request_pause(&job_id).await;
    Ok(())
}

#[tauri::command]
async fn cancel_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state.engine.lock().await.request_cancel(&job_id).await;
    Ok(())
}

#[tauri::command]
async fn resume_job(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<(), String> {
    let engine = state.engine.lock().await.clone();
    let backend = state.resolve_backend(false).await?;
    let mut rx = engine.subscribe();
    let app_ev = app.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            let _ = app_ev.emit("job-progress", &ev);
        }
    });
    tokio::spawn(async move {
        let _ = engine.run_job(&job_id, backend).await;
    });
    Ok(())
}

#[tauri::command]
async fn retry_chunk(
    state: State<'_, AppState>,
    job_id: String,
    chunk_id: String,
    override_model: Option<String>,
) -> Result<JobDetails, String> {
    let engine = state.engine.lock().await.clone();
    let backend = state.resolve_backend(false).await?;
    engine
        .retry_chunk(&job_id, &chunk_id, override_model, backend)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state
        .engine
        .lock()
        .await
        .purge_job_completely(&job_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_segment(
    state: State<'_, AppState>,
    segment_id: String,
    text: Option<String>,
    speaker_id: Option<String>,
    bookmarked: Option<bool>,
) -> Result<(), String> {
    state
        .db
        .update_segment(
            &segment_id,
            text.as_deref(),
            speaker_id.as_deref(),
            bookmarked,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn split_segment(
    state: State<'_, AppState>,
    segment_id: String,
    split_char_idx: usize,
) -> Result<Vec<Segment>, String> {
    state
        .db
        .split_segment(&segment_id, split_char_idx)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn merge_segments(
    state: State<'_, AppState>,
    first_id: String,
    second_id: String,
) -> Result<(), String> {
    state
        .db
        .merge_adjacent_segments(&first_id, &second_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn find_and_replace(
    state: State<'_, AppState>,
    job_id: String,
    find: String,
    replace: String,
) -> Result<usize, String> {
    state
        .db
        .find_and_replace(&job_id, &find, &replace)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn rename_speaker(
    state: State<'_, AppState>,
    speaker_id: String,
    display_name: String,
) -> Result<(), String> {
    state
        .db
        .rename_speaker(&speaker_id, &display_name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn merge_speakers(
    state: State<'_, AppState>,
    source_speaker_id: String,
    target_speaker_id: String,
) -> Result<(), String> {
    state
        .db
        .merge_speakers(&source_speaker_id, &target_speaker_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn search_library(state: State<'_, AppState>, query: String) -> Result<Vec<SearchHit>, String> {
    state
        .db
        .search_library(&query, 40)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_prompt_templates() -> Vec<PromptTemplate> {
    default_prompt_templates()
}

#[tauri::command]
async fn run_ai_post_process(
    state: State<'_, AppState>,
    job_id: String,
    kind: String,
    title: String,
    prompt: String,
    model: Option<String>,
) -> Result<AiOutput, String> {
    let engine = state.engine.lock().await.clone();
    let backend = state.resolve_backend(false).await?;
    engine
        .run_ai_post_process(&job_id, &kind, &title, &prompt, model.as_deref(), backend)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn generate_segment_layer(
    state: State<'_, AppState>,
    job_id: String,
    target_lang: Option<String>,
) -> Result<usize, String> {
    let engine = state.engine.lock().await.clone();
    let backend = state.resolve_backend(false).await?;
    engine
        .generate_segment_layer(&job_id, target_lang.as_deref(), backend)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_job_file(
    state: State<'_, AppState>,
    job_id: String,
    format: String,
    dest_path: String,
    use_clean_text: bool,
) -> Result<(), String> {
    let details = state.db.get_job_details(&job_id).map_err(|e| e.to_string())?;
    let fmt = ExportFormat::from_str_lossy(&format).map_err(|e| e.to_string())?;
    export_to_file(&details, fmt, &PathBuf::from(dest_path), use_clean_text)
        .map_err(|e| e.to_string())?;
    if details.job.incognito {
        let _ = state.engine.lock().await.purge_job_completely(&job_id);
    }
    Ok(())
}

#[tauri::command]
async fn render_clipboard_text(
    state: State<'_, AppState>,
    job_id: String,
    preset: String,
    use_clean_text: bool,
) -> Result<String, String> {
    let details = state.db.get_job_details(&job_id).map_err(|e| e.to_string())?;
    Ok(match preset.as_str() {
        "plain" => text::render_plain_no_timestamps(&details, use_clean_text),
        "markdown" => text::render_markdown(&details, use_clean_text),
        _ => text::render_txt(&details, use_clean_text),
    })
}

#[tauri::command]
async fn export_obsidian(
    state: State<'_, AppState>,
    job_id: String,
    use_clean_text: bool,
) -> Result<String, String> {
    let cfg = state.cfg.lock().await.clone();
    let vault = cfg
        .obsidian_vault_path
        .ok_or("Obsidian vault mappa nincs beállítva a Beállításokban.")?;
    let details = state.db.get_job_details(&job_id).map_err(|e| e.to_string())?;
    let path = integrations::export_to_obsidian_vault(&details, &vault, use_clean_text)
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn export_notion(
    state: State<'_, AppState>,
    job_id: String,
    parent_page_id: String,
    use_clean_text: bool,
) -> Result<String, String> {
    let token = SecretStore::new()
        .get_notion_token()
        .map_err(|e| e.to_string())?
        .ok_or("Notion API token nincs beállítva.")?;
    let details = state.db.get_job_details(&job_id).map_err(|e| e.to_string())?;
    integrations::export_to_notion(&details, &token, &parent_page_id, use_clean_text)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_clip(
    state: State<'_, AppState>,
    job_id: String,
    start_ms: u64,
    end_ms: u64,
    dest_path: String,
) -> Result<String, String> {
    let cfg = state.cfg.lock().await.clone();
    let job = state.db.get_job(&job_id).map_err(|e| e.to_string())?;
    let src = job.proxy_path.unwrap_or(job.source_path);
    let out = clip_exporter::export_highlight_clip(
        &cfg,
        &PathBuf::from(src),
        start_ms,
        end_ms,
        &PathBuf::from(dest_path),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(out.to_string_lossy().to_string())
}

#[tauri::command]
async fn get_word_timings(
    state: State<'_, AppState>,
    job_id: String,
    segment_id: String,
) -> Result<Vec<forced_aligner::WordTiming>, String> {
    let segs = state.db.list_segments(&job_id).map_err(|e| e.to_string())?;
    let seg = segs
        .into_iter()
        .find(|s| s.id == segment_id)
        .ok_or("Szegmens nem található.")?;
    Ok(forced_aligner::align_segment_words(&seg))
}

#[tauri::command]
async fn start_recording(
    state: State<'_, AppState>,
    source: recorder::RecordingSource,
    device_name: Option<String>,
) -> Result<String, String> {
    let mut guard = state.active_recording.lock().await;
    if guard.is_some() {
        return Err("Már fut egy felvétel.".into());
    }
    let cfg = state.cfg.lock().await.clone();
    let rec = recorder::ActiveRecording::start(&cfg, source, device_name.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let path = rec.output_path.to_string_lossy().to_string();
    *guard = Some(rec);
    Ok(path)
}

#[tauri::command]
async fn stop_recording(state: State<'_, AppState>) -> Result<String, String> {
    let rec = state
        .active_recording
        .lock()
        .await
        .take()
        .ok_or("Nincs aktív felvétel.")?;
    let path = rec.stop().await.map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn run_dictation_clip(
    state: State<'_, AppState>,
    audio_path: String,
    tone: dictation::DictationTone,
) -> Result<String, String> {
    let cfg = state.cfg.lock().await.clone();
    let backend = state.resolve_backend(false).await?;
    dictation::dictate_clip(
        &PathBuf::from(audio_path),
        &cfg.default_model,
        tone,
        vec![],
        backend.as_ref(),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_glossaries(state: State<'_, AppState>) -> Result<Vec<Glossary>, String> {
    state.db.list_glossaries().map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_glossary(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    terms: Vec<String>,
) -> Result<Glossary, String> {
    let g = Glossary {
        id: id.unwrap_or_else(|| Uuid::new_v4().to_string()),
        name,
        terms,
        created_at: Utc::now(),
    };
    state.db.save_glossary(&g).map_err(|e| e.to_string())?;
    Ok(g)
}

#[tauri::command]
async fn delete_glossary(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_glossary(&id).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut cfg = AppConfig::default();
    let _ = cfg.ensure_dirs();
    let db = Database::open(&cfg.db_path()).expect("Failed to open SQLite database");
    let _ = db.reconcile_in_flight_jobs();

    if let Ok(Some(saved_cfg)) = db.get_setting("app_config") {
        if let Ok(parsed) = serde_json::from_str::<AppConfig>(&saved_cfg) {
            cfg = parsed;
            let _ = cfg.ensure_dirs();
        }
    }

    let engine = JobEngine::new(db.clone(), cfg.clone());

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            db,
            cfg: Mutex::new(cfg),
            engine: Mutex::new(engine),
            active_recording: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            get_auth_status,
            set_api_key,
            set_vertex_token,
            set_notion_token,
            test_api_connection,
            get_config,
            update_config,
            estimate_file_cost,
            create_and_start_job,
            ingest_url_and_start,
            list_jobs,
            get_job_details,
            pause_job,
            cancel_job,
            resume_job,
            retry_chunk,
            delete_job,
            update_segment,
            split_segment,
            merge_segments,
            find_and_replace,
            rename_speaker,
            merge_speakers,
            search_library,
            get_prompt_templates,
            run_ai_post_process,
            generate_segment_layer,
            export_job_file,
            render_clipboard_text,
            export_obsidian,
            export_notion,
            export_clip,
            get_word_timings,
            start_recording,
            stop_recording,
            run_dictation_clip,
            list_glossaries,
            save_glossary,
            delete_glossary,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
