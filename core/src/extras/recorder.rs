use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::Child;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingSource {
    MicOnly,
    SystemAndMic,
}

/// Manages a local meeting recording (no intrusive meeting bot!) via ffmpeg audio capture.
pub struct ActiveRecording {
    child: Child,
    pub output_path: PathBuf,
}

impl ActiveRecording {
    pub async fn start(
        cfg: &AppConfig,
        source: RecordingSource,
        device_name: Option<&str>,
    ) -> Result<Self> {
        let rec_dir = cfg.data_dir.join("recordings");
        std::fs::create_dir_all(&rec_dir)?;
        let ts = chrono::Utc::now().format("%Y%m%d_%H%M%S");
        let output_path = rec_dir.join(format!("meeting_{ts}_{}.m4a", Uuid::new_v4().simple()));

        let mut cmd = crate::audio::cmd_no_window(&cfg.ffmpeg_path);
        cmd.args(["-y", "-v", "error"]);

        #[cfg(target_os = "windows")]
        {
            let detected = if let Some(d) = device_name {
                d.to_string()
            } else {
                detect_first_windows_audio_device(&cfg.ffmpeg_path).await?
            };
            let _ = source;
            cmd.args(["-f", "dshow", "-i", &format!("audio={detected}")]);
        }

        #[cfg(target_os = "macos")]
        {
            let dev = device_name.unwrap_or(":0");
            let _ = source;
            cmd.args(["-f", "avfoundation", "-i", dev]);
        }

        #[cfg(target_os = "linux")]
        {
            let dev = device_name.unwrap_or("default");
            let _ = source;
            cmd.args(["-f", "pulse", "-i", dev]);
        }

        cmd.args([
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "aac",
            "-b:a",
            "48k",
            "-movflags",
            "+faststart",
        ])
        .arg(&output_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

        let child = cmd
            .spawn()
            .map_err(|e| CoreError::Ffmpeg(format!("Felvétel indítási hiba: {e}")))?;

        Ok(Self { child, output_path })
    }

    pub async fn stop(mut self) -> Result<PathBuf> {
        // Send 'q' to ffmpeg stdin so it finalizes the m4a moov atom cleanly
        if let Some(mut stdin) = self.child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(b"q\n").await;
            let _ = stdin.flush().await;
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.child.wait()).await;
        let _ = self.child.kill().await;
        Ok(self.output_path)
    }
}

#[cfg(target_os = "windows")]
async fn detect_first_windows_audio_device(ffmpeg_path: &str) -> Result<String> {
    let output = crate::audio::cmd_no_window(ffmpeg_path)
        .args(["-list_devices", "true", "-f", "dshow", "-i", "dummy"])
        .output()
        .await
        .map_err(|e| CoreError::Ffmpeg(format!("Hangbemenet lekérdezési hiba: {e}")))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stderr.lines() {
        if line.contains("(audio)") {
            if let Some(first_q) = line.find('"') {
                if let Some(rest) = line.get(first_q + 1..) {
                    if let Some(end_q) = rest.find('"') {
                        return Ok(rest[..end_q].to_string());
                    }
                }
            }
        }
    }
    Err(CoreError::Audio(
        "Nem található DirectShow mikrofon/hangbemenet a gépen.".into(),
    ))
}
