use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use std::path::PathBuf;
use tokio::process::Command;
use uuid::Uuid;

/// Downloads audio-only track from YouTube / Podcast / direct URL using `yt-dlp`.
pub async fn download_audio_from_url(cfg: &AppConfig, url: &str) -> Result<PathBuf> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(CoreError::InvalidInput(
            "Érvénytelen URL (http:// vagy https:// szükséges).".into(),
        ));
    }

    let dl_dir = cfg.cache_dir.join("downloads");
    std::fs::create_dir_all(&dl_dir)?;
    let id = Uuid::new_v4();
    let template = dl_dir.join(format!("{id}_%(title).80s.%(ext)s"));

    let output = Command::new(&cfg.ytdlp_path)
        .args([
            "--no-playlist",
            "-x",
            "--audio-format",
            "m4a",
            "--audio-quality",
            "5",
            "--ffmpeg-location",
            &cfg.ffmpeg_path,
            "-o",
        ])
        .arg(&template)
        .arg("--print")
        .arg("after_move:filepath")
        .arg(trimmed)
        .output()
        .await
        .map_err(|e| {
            CoreError::ExternalTool(format!(
                "A yt-dlp nem található vagy nem indítható ({e}). Telepítsd: winget install yt-dlp.yt-dlp"
            ))
        })?;

    if !output.status.success() {
        return Err(CoreError::ExternalTool(format!(
            "yt-dlp letöltési hiba: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let path_line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .ok_or_else(|| CoreError::ExternalTool("Nem található letöltött fájl útvonala.".into()))?;

    Ok(PathBuf::from(path_line.trim()))
}
