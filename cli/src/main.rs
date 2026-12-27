use atiratolo_core::backends::{
    estimate_gemini_cost, fake::FakeBackend, gemini_api::GeminiApiBackend, TranscriptionBackend,
};
use atiratolo_core::exporters::{export_to_file, ExportFormat};
use atiratolo_core::extras::{local_api, url_ingest, watch_folder};
use atiratolo_core::secrets::SecretStore;
use atiratolo_core::{AppConfig, Database, JobEngine, JobOptions, ProcessingMode};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(
    name = "atiratolo",
    version,
    about = "Lokális Gemini-alapú átiratoló CLI (hosszú hang- és videófájlokhoz)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Helyi hang- vagy videófájl átírása
    Transcribe {
        file: PathBuf,
        #[arg(long, default_value = "hu")]
        lang: String,
        #[arg(long, default_value = "gemini-transcribe-1")]
        model: String,
        #[arg(long, default_value = "standard")]
        mode: String,
        #[arg(long, default_value = "md")]
        out_fmt: String,
        #[arg(long)]
        out_path: Option<PathBuf>,
        #[arg(long, default_value = "5.0")]
        cost_cap: f64,
        #[arg(long)]
        fake: bool,
    },
    /// YouTube / Podcast URL letöltése és átírása (yt-dlp)
    Url {
        url: String,
        #[arg(long, default_value = "hu")]
        lang: String,
        #[arg(long, default_value = "gemini-transcribe-1")]
        model: String,
    },
    /// Előzetes költségbecslés egy fájlra
    Estimate {
        file: PathBuf,
        #[arg(long, default_value = "gemini-transcribe-1")]
        model: String,
        #[arg(long, default_value = "standard")]
        mode: String,
    },
    /// Mentett feladatok listázása
    Jobs,
    /// Keresés az összes átiratban (SQLite FTS5)
    Search { query: String },
    /// Feladat exportálása (txt, md, srt, vtt, dual_srt, docx, pdf, json)
    Export {
        job_id: String,
        #[arg(long, default_value = "md")]
        fmt: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        clean: bool,
    },
    /// AI összefoglaló / egyedi prompt futtatása meglévő feladaton
    Summarize {
        job_id: String,
        #[arg(long, default_value = "Készíts tömör, strukturált összefoglalót időbélyegekkel [MM:SS].")]
        prompt: String,
    },
    /// Mappafigyelés (Watch folder) indítása
    Watch {
        dir: PathBuf,
        #[arg(long, default_value = "hu")]
        lang: String,
        #[arg(long, default_value = "gemini-transcribe-1")]
        model: String,
    },
    /// Lokális HTTP API indítása (127.0.0.1, Bearer token)
    ServeApi {
        #[arg(long, default_value = "17845")]
        port: u16,
        #[arg(long)]
        token: String,
    },
    /// Gemini API-kulcs mentése az OS kulcstartóba
    SetKey { key: String },
    /// Elérhető Gemini modellek listázása
    Models,
}

fn resolve_backend(cfg: &AppConfig, use_fake: bool) -> anyhow::Result<Arc<dyn TranscriptionBackend>> {
    if use_fake {
        return Ok(Arc::new(FakeBackend::new()));
    }
    let store = SecretStore::new();
    let key = store.get_gemini_api_key()?.ok_or_else(|| {
        anyhow::anyhow!(
            "Nincs beállítva Gemini API-kulcs. Állítsd be: `atiratolo set-key <KULCS>` vagy GEMINI_API_KEY env."
        )
    })?;
    Ok(Arc::new(GeminiApiBackend::new(key, cfg.clone())))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    let cfg = AppConfig::default();
    cfg.ensure_dirs()?;
    let db = Database::open(&cfg.db_path())?;
    let _ = db.reconcile_in_flight_jobs();
    let engine = JobEngine::new(db.clone(), cfg.clone());

    match cli.command {
        Commands::SetKey { key } => {
            SecretStore::new().set_gemini_api_key(&key)?;
            println!("Gemini API-kulcs elmentve az OS kulcstartóba.");
        }
        Commands::Models => {
            let backend = resolve_backend(&cfg, false)?;
            for m in backend.list_models().await? {
                println!("{:<30} {}", m.id, m.display_name);
            }
        }
        Commands::Estimate { file, model, mode } => {
            let probe = atiratolo_core::audio::probe_media(&cfg, &file).await?;
            let opts = JobOptions {
                model,
                mode: ProcessingMode::from_str_lossy(&mode),
                ..Default::default()
            };
            let est = estimate_gemini_cost(&cfg, probe.duration_ms as f64 / 1000.0, &opts);
            println!("{}", serde_json::to_string_pretty(&est)?);
        }
        Commands::Transcribe {
            file,
            lang,
            model,
            mode,
            out_fmt,
            out_path,
            cost_cap,
            fake,
        } => {
            let backend = resolve_backend(&cfg, fake)?;
            let opts = JobOptions {
                lang_hint: Some(lang),
                model,
                mode: ProcessingMode::from_str_lossy(&mode),
                job_cost_cap_usd: Some(cost_cap),
                ..Default::default()
            };
            let job = engine.create_job(&file, opts)?;
            println!("Feladat elindítva: {} ({})", job.title, job.id);

            let mut rx = engine.subscribe();
            let printer = tokio::spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    println!(
                        "[{:>5.1}%] {:?} - {} (${:.4})",
                        ev.progress_pct, ev.status, ev.message, ev.cost_usd_actual
                    );
                }
            });

            let details = engine.run_job(&job.id, backend).await?;
            printer.abort();

            let fmt = ExportFormat::from_str_lossy(&out_fmt)?;
            let dest = out_path.unwrap_or_else(|| {
                file.with_extension(fmt.extension())
            });
            export_to_file(&details, fmt, &dest, false)?;
            println!(
                "Kész! Szegmensek: {} | Költség: ${:.4} | Export: {}",
                details.segments.len(),
                details.job.cost_usd_actual,
                dest.display()
            );
        }
        Commands::Url { url, lang, model } => {
            let downloaded = url_ingest::download_audio_from_url(&cfg, &url).await?;
            println!("Letöltve: {}", downloaded.display());
            let backend = resolve_backend(&cfg, false)?;
            let opts = JobOptions {
                lang_hint: Some(lang),
                model,
                ..Default::default()
            };
            let job = engine.create_job(&downloaded, opts)?;
            let details = engine.run_job(&job.id, backend).await?;
            println!(
                "URL átírás kész! Job ID: {} | Szegmensek: {}",
                details.job.id,
                details.segments.len()
            );
        }
        Commands::Jobs => {
            for j in db.list_jobs()? {
                println!(
                    "{} | {:<12} | {:<28} | ${:.4} | {}",
                    j.id,
                    j.status.as_str(),
                    j.title,
                    j.cost_usd_actual,
                    j.created_at.format("%Y-%m-%d %H:%M")
                );
            }
        }
        Commands::Search { query } => {
            let hits = db.search_library(&query, 25)?;
            for h in hits {
                println!(
                    "[{}] {} ({}): {}",
                    atiratolo_core::exporters::format_mm_ss(h.start_ms),
                    h.job_title,
                    h.speaker_label.unwrap_or_default(),
                    h.snippet
                );
            }
        }
        Commands::Export {
            job_id,
            fmt,
            out,
            clean,
        } => {
            let details = db.get_job_details(&job_id)?;
            let format = ExportFormat::from_str_lossy(&fmt)?;
            export_to_file(&details, format, &out, clean)?;
            println!("Exportálva: {}", out.display());
        }
        Commands::Summarize { job_id, prompt } => {
            let backend = resolve_backend(&cfg, false)?;
            let out = engine
                .run_ai_post_process(&job_id, "summary", "Összefoglaló", &prompt, None, backend)
                .await?;
            println!("{}", out.content_md);
        }
        Commands::Watch { dir, lang, model } => {
            let backend = resolve_backend(&cfg, false)?;
            let opts = JobOptions {
                lang_hint: Some(lang),
                model,
                ..Default::default()
            };
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            println!("Mappafigyelés aktív: {} (Ctrl+C a leállításhoz)", dir.display());
            watch_folder::run_watch_folder(dir, engine, backend, opts, rx).await?;
        }
        Commands::ServeApi { port, token } => {
            let backend = resolve_backend(&cfg, false)?;
            println!("Lokális API fut: http://127.0.0.1:{port}");
            local_api::serve_local_api(
                port,
                local_api::LocalApiState {
                    engine,
                    backend,
                    bearer_token: token,
                },
            )
            .await?;
        }
    }

    Ok(())
}
