use crate::backends::TranscriptionBackend;
use crate::engine::JobEngine;
use crate::error::{CoreError, Result};
use crate::models::JobOptions;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

const MEDIA_EXTS: &[&str] = &[
    "mp3", "wav", "m4a", "ogg", "opus", "flac", "aac", "mp4", "mkv", "mov", "webm", "wma",
];

fn is_supported_media(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| MEDIA_EXTS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Waits until a newly dropped/recorded file stops growing (stability check against partial writes).
async fn wait_until_stable(path: &Path) -> bool {
    let mut prev_size = None;
    for _ in 0..10 {
        let Ok(meta) = tokio::fs::metadata(path).await else {
            return false;
        };
        let sz = meta.len();
        if sz > 0 && prev_size == Some(sz) {
            return true;
        }
        prev_size = Some(sz);
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    false
}

/// Watches a folder (e.g. Zoom recordings / voice recorder sync) and auto-transcribes new files
/// while respecting the configured cost cap.
pub async fn run_watch_folder(
    watch_dir: PathBuf,
    engine: JobEngine,
    backend: Arc<dyn TranscriptionBackend>,
    options: JobOptions,
    mut shutdown: mpsc::Receiver<()>,
) -> Result<()> {
    if !watch_dir.exists() {
        return Err(CoreError::NotFound(format!(
            "Figyelt mappa nem található: {}",
            watch_dir.display()
        )));
    }

    let (tx, mut rx) = mpsc::channel::<PathBuf>(64);
    let mut watcher = RecommendedWatcher::new(
        move |res: notify::Result<Event>| {
            if let Ok(event) = res {
                if matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                    for p in event.paths {
                        if is_supported_media(&p) {
                            let _ = tx.blocking_send(p);
                        }
                    }
                }
            }
        },
        Config::default(),
    )
    .map_err(|e| CoreError::ExternalTool(format!("Mappafigyelő indítási hiba: {e}")))?;

    watcher
        .watch(&watch_dir, RecursiveMode::NonRecursive)
        .map_err(|e| CoreError::ExternalTool(e.to_string()))?;

    let mut seen: HashSet<PathBuf> = HashSet::new();

    loop {
        tokio::select! {
            _ = shutdown.recv() => break,
            Some(path) = rx.recv() => {
                if seen.contains(&path) {
                    continue;
                }
                if !wait_until_stable(&path).await {
                    continue;
                }
                seen.insert(path.clone());
                if let Ok(job) = engine.create_job(&path, options.clone()) {
                    let eng = engine.clone();
                    let be = backend.clone();
                    tokio::spawn(async move {
                        let _ = eng.run_job(&job.id, be).await;
                    });
                }
            }
        }
    }
    Ok(())
}
