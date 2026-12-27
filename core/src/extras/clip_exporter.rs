use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// Exports a highlight audio/video clip between `start_ms` and `end_ms` (Descript-light feature).
pub async fn export_highlight_clip(
    cfg: &AppConfig,
    source_media: &Path,
    start_ms: u64,
    end_ms: u64,
    dest_path: &Path,
) -> Result<PathBuf> {
    if end_ms <= start_ms {
        return Err(CoreError::InvalidInput(
            "A klip vége nagyobb kell legyen a kezdeténél.".into(),
        ));
    }
    if let Some(p) = dest_path.parent() {
        std::fs::create_dir_all(p)?;
    }

    let start_s = start_ms as f64 / 1000.0;
    let dur_s = (end_ms - start_ms) as f64 / 1000.0;

    let output = Command::new(&cfg.ffmpeg_path)
        .args([
            "-y",
            "-v",
            "error",
            "-ss",
            &format!("{start_s:.3}"),
            "-t",
            &format!("{dur_s:.3}"),
            "-i",
        ])
        .arg(source_media)
        .args(["-c", "copy"])
        .arg(dest_path)
        .output()
        .await
        .map_err(|e| CoreError::Ffmpeg(format!("Klipvágási hiba: {e}")))?;

    if !output.status.success() {
        return Err(CoreError::Ffmpeg(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    Ok(dest_path.to_path_buf())
}
