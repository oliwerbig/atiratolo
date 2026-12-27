use crate::models::{default_pricing_catalog, ApiTier, ModelPricing};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
    pub ytdlp_path: String,
    pub api_tier: ApiTier,
    pub default_model: String,
    #[serde(default = "default_ai_post_model")]
    pub default_ai_model: String,
    pub max_concurrency: usize,
    pub audio_tokens_per_sec: f64,
    pub monthly_cost_cap_usd: Option<f64>,
    pub default_job_cost_cap_usd: Option<f64>,
    pub keep_audio_proxy_default: bool,
    pub obsidian_vault_path: Option<PathBuf>,
    pub webhook_url: Option<String>,
    pub watch_folder_path: Option<PathBuf>,
    pub vertex_project_id: Option<String>,
    pub vertex_region: String,
    pub local_api_enabled: bool,
    pub local_api_port: u16,
    pub ui_language: String,
    #[serde(default = "default_pricing_catalog")]
    pub pricing: HashMap<String, ModelPricing>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let base = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Atiratolo");
        let cache = dirs::cache_dir()
            .unwrap_or_else(|| base.clone())
            .join("Atiratolo");

        Self {
            data_dir: base,
            cache_dir: cache,
            ffmpeg_path: "ffmpeg".to_string(),
            ffprobe_path: "ffprobe".to_string(),
            ytdlp_path: "yt-dlp".to_string(),
            api_tier: ApiTier::Free,
            default_model: "gemini-transcribe-1".to_string(),
            default_ai_model: default_ai_post_model(),
            max_concurrency: 3,
            audio_tokens_per_sec: 32.0,
            monthly_cost_cap_usd: Some(25.0),
            default_job_cost_cap_usd: Some(5.0),
            keep_audio_proxy_default: true,
            obsidian_vault_path: None,
            webhook_url: None,
            watch_folder_path: None,
            vertex_project_id: None,
            vertex_region: "europe-west1".to_string(),
            local_api_enabled: false,
            local_api_port: 17845,
            ui_language: "hu".to_string(),
            pricing: default_pricing_catalog(),
        }
    }
}

fn default_ai_post_model() -> String {
    "gemini-helium".to_string()
}

impl AppConfig {
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("atiratolo.db")
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.cache_dir)?;
        std::fs::create_dir_all(self.cache_dir.join("proxies"))?;
        std::fs::create_dir_all(self.cache_dir.join("chunks"))?;
        std::fs::create_dir_all(self.data_dir.join("models"))?;
        Ok(())
    }
}
