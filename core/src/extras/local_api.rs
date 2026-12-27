use crate::backends::TranscriptionBackend;
use crate::engine::JobEngine;
use crate::exporters::ExportFormat;
use crate::models::JobOptions;
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub struct LocalApiState {
    pub engine: JobEngine,
    pub backend: Arc<dyn TranscriptionBackend>,
    pub bearer_token: String,
}

fn verify_auth(headers: &HeaderMap, expected: &str) -> std::result::Result<(), StatusCode> {
    // DNS rebinding guard
    if let Some(host) = headers.get("host").and_then(|v| v.to_str().ok()) {
        if !(host.starts_with("127.0.0.1") || host.starts_with("localhost")) {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if auth == format!("Bearer {expected}") {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

#[derive(Deserialize)]
struct CreateJobReq {
    source_path: String,
    #[serde(default)]
    options: JobOptions,
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct ExportQuery {
    fmt: String,
}

pub fn build_local_api_router(state: LocalApiState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/jobs", get(list_jobs).post(create_and_run_job))
        .route("/v1/jobs/:id", get(get_job))
        .route("/v1/jobs/:id/export", get(export_job))
        .route("/v1/search", get(search_library))
        .with_state(state)
}

async fn list_jobs(
    State(st): State<LocalApiState>,
    headers: HeaderMap,
) -> std::result::Result<Json<serde_json::Value>, StatusCode> {
    verify_auth(&headers, &st.bearer_token)?;
    let jobs = st
        .engine
        .db
        .list_jobs()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "jobs": jobs })))
}

async fn get_job(
    State(st): State<LocalApiState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<serde_json::Value>, StatusCode> {
    verify_auth(&headers, &st.bearer_token)?;
    let details = st
        .engine
        .db
        .get_job_details(&id)
        .map_err(|_| StatusCode::NOT_FOUND)?;
    Ok(Json(serde_json::json!(details)))
}

async fn create_and_run_job(
    State(st): State<LocalApiState>,
    headers: HeaderMap,
    Json(req): Json<CreateJobReq>,
) -> std::result::Result<Json<serde_json::Value>, StatusCode> {
    verify_auth(&headers, &st.bearer_token)?;
    let job = st
        .engine
        .create_job(&PathBuf::from(req.source_path), req.options)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let jid = job.id.clone();
    let eng = st.engine.clone();
    let be = st.backend.clone();
    tokio::spawn(async move {
        let _ = eng.run_job(&jid, be).await;
    });
    Ok(Json(serde_json::json!({ "job": job })))
}

async fn export_job(
    State(st): State<LocalApiState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<ExportQuery>,
) -> std::result::Result<String, StatusCode> {
    verify_auth(&headers, &st.bearer_token)?;
    let details = st
        .engine
        .db
        .get_job_details(&id)
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let fmt = ExportFormat::from_str_lossy(&q.fmt).map_err(|_| StatusCode::BAD_REQUEST)?;
    let text = match fmt {
        ExportFormat::Txt => crate::exporters::text::render_txt(&details, false),
        ExportFormat::Md => crate::exporters::text::render_markdown(&details, false),
        ExportFormat::Srt => crate::exporters::subtitles::render_srt(&details, false, false),
        ExportFormat::Vtt => crate::exporters::subtitles::render_vtt(&details, false, false),
        ExportFormat::DualSrt => crate::exporters::subtitles::render_srt(&details, false, true),
        ExportFormat::DualVtt => crate::exporters::subtitles::render_vtt(&details, false, true),
        ExportFormat::Json => serde_json::to_string_pretty(&details).unwrap_or_default(),
        ExportFormat::Docx | ExportFormat::Pdf => return Err(StatusCode::NOT_ACCEPTABLE),
    };
    Ok(text)
}

async fn search_library(
    State(st): State<LocalApiState>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> std::result::Result<Json<serde_json::Value>, StatusCode> {
    verify_auth(&headers, &st.bearer_token)?;
    let hits = st
        .engine
        .db
        .search_library(&q.q, q.limit.unwrap_or(25))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "hits": hits })))
}

pub async fn serve_local_api(port: u16, state: LocalApiState) -> crate::error::Result<()> {
    let app = build_local_api_router(state);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
