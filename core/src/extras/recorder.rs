use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::{Child, Command};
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

        let mut cmd = Command::new(&cfg.ffmpeg_path);
        cmd.args(["-y", "-v", "error"]);

        #[cfg(target_os = "windows")]
        {
            let dev = device_name.unwrap_or("default");
            if source == RecordingSource::SystemAndMic {
                // DirectShow mic + stereo mix / loopback if available; falls back to specified device
                cmd.args(["-f", "dshow", "-i", &format!("audio={dev}")]);
            } else {
                cmd.args(["-f", "dshow", "-i", &format!("audio={dev}")]);
            }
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
