pub mod fake;
pub mod gemini_api;
pub mod gemini_live;
pub mod vertex_ai;

use crate::config::AppConfig;
use crate::error::Result;
use crate::models::{CostEstimate, JobOptions, ProcessingMode, RawChunkTranscript};
use async_trait::async_trait;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ChunkContext {
    pub chunk_idx: u32,
    pub total_chunks: u32,
    pub lang_hint: Option<String>,
    pub model: String,
    pub mode: ProcessingMode,
    pub glossary_terms: Vec<String>,
    pub enable_diarization: bool,
    pub strip_fillers: bool,
    pub strict_retry: bool,
}

#[derive(Debug, Clone)]
pub struct ChunkTranscriptionResult {
    pub transcript: RawChunkTranscript,
    pub raw_json: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone)]
pub struct AiTextResult {
    pub content: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RemoteModelInfo {
    pub id: String,
    pub display_name: String,
}

#[async_trait]
pub trait TranscriptionBackend: Send + Sync {
    fn name(&self) -> &'static str;

    async fn transcribe_chunk(
        &self,
        audio_path: &Path,
        ctx: &ChunkContext,
    ) -> Result<ChunkTranscriptionResult>;

    async fn run_text_prompt(
        &self,
        model: &str,
        system_instruction: &str,
        user_prompt: &str,
    ) -> Result<AiTextResult>;

    async fn list_models(&self) -> Result<Vec<RemoteModelInfo>> {
        Ok(vec![
            RemoteModelInfo {
                id: "gemini-transcribe-1".into(),
                display_name: "Gemini Transcribe 1 (Dedikált ASR)".into(),
            },
            RemoteModelInfo {
                id: "gemini-transcribe-live-1".into(),
                display_name: "Gemini Transcribe Live 1 (Valós idejű)".into(),
            },
            RemoteModelInfo {
                id: "gemini-helium".into(),
                display_name: "Gemini Helium (Alapértelmezett / AI Műhely / Batch -50%)".into(),
            },
            RemoteModelInfo {
                id: "gemini-3.5-flash-lite".into(),
                display_name: "Gemini 3.5 Flash-Lite (Ultra-takarékos / Batch -50%)".into(),
            },
            RemoteModelInfo {
                id: "gemini-4-neon".into(),
                display_name: "Gemini 4 Neon (Csúcsmodell)".into(),
            },
            RemoteModelInfo {
                id: "gemini-4-carbon".into(),
                display_name: "Gemini 4 Carbon (Maximális mélység)".into(),
            },
        ])
    }

    async fn cleanup_orphaned_uploads(&self) -> Result<usize> {
        Ok(0)
    }

    fn estimate_cost(&self, cfg: &AppConfig, duration_secs: f64, opts: &JobOptions) -> CostEstimate {
        estimate_gemini_cost(cfg, duration_secs, opts)
    }
}

pub fn estimate_gemini_cost(
    cfg: &AppConfig,
    duration_secs: f64,
    opts: &JobOptions,
) -> CostEstimate {
    let pricing = cfg
        .pricing
        .get(&opts.model)
        .or_else(|| cfg.pricing.get("gemini-helium"))
        .cloned()
        .unwrap_or_else(|| crate::models::default_pricing_catalog()["gemini-helium"].clone());

    let audio_tokens = (duration_secs * cfg.audio_tokens_per_sec).round() as u64;
    // Hungarian speech ~130 words/min, ~2.2 tokens/word + JSON schema overhead -> ~30k output tokens/hour (~8.5 tok/sec)
    let output_tokens = (duration_secs * 8.5).round() as u64;

    let mut usd = (audio_tokens as f64 / 1_000_000.0) * pricing.audio_input_per_1m_usd
        + (output_tokens as f64 / 1_000_000.0) * pricing.output_per_1m_usd;

    let batch = opts.mode == ProcessingMode::Batch && pricing.supports_batch;
    if batch {
        usd *= 0.5;
    }

    CostEstimate {
        model: opts.model.clone(),
        mode: opts.mode,
        duration_secs,
        estimated_audio_tokens: audio_tokens,
        estimated_output_tokens: output_tokens,
        estimated_usd: (usd * 10000.0).round() / 10000.0,
        batch_discount_applied: batch,
        note: if batch {
            "Becslés (Batch API -50% kedvezménnyel, thinking_budget=0). A tényleges ár a beszéd sűrűségétől függ.".into()
        } else {
            "Becslés (Standard API, thinking_budget=0). A tényleges ár a beszéd sűrűségétől függ.".into()
        },
    }
}

pub fn build_transcription_system_prompt(ctx: &ChunkContext) -> String {
    let lang_line = match &ctx.lang_hint {
        Some(l) if !l.trim().is_empty() && l != "auto" => {
            format!("Elsődleges nyelv: {l} (többnyelvű szakaszokat eredeti nyelven írj át).")
        }
        _ => "Nyelv: automatikus felismerés.".to_string(),
    };
    let glossary_line = if ctx.glossary_terms.is_empty() {
        String::new()
    } else {
        format!(
            "\nSzószedet (helyesírási referencia): {}.",
            ctx.glossary_terms.join(", ")
        )
    };
    let filler_rule = if ctx.strip_fillers {
        "A felesleges töltelékszavakat (pl. ööö, khm, hát öö) hagyd el, de a tartalmat ne változtasd meg."
    } else {
        "Szó szerint írd át a hanganyagot. Ne foglalj össze, ne fordíts, ne javíts nyelvtant."
    };
    let diarization_rule = if ctx.enable_diarization {
        "Jelöld a beszélőváltásokat következetesen (Beszélő 1, Beszélő 2, ...). Ha a beszélgetésből egyértelműen kiderül valaki keresztneve, add meg a `speakers` tömb `suggested_name` mezőjében (pl. \"Péter\")."
    } else {
        "Használj egységes \"Beszélő 1\" címkét."
    };
    let strict_extra = if ctx.strict_retry {
        "\nFIGYELEM: Az előző válasz érvénytelen volt. Szigorúan érvényes JSON-t adj vissza a kért sémával, monoton növekvő MM:SS időbélyegekkel!"
    } else {
        ""
    };

    format!(
        "{filler_rule}\n\
         {lang_line}{glossary_line}\n\
         Magyar–angol kódváltás esetén az angol szakszavakat eredeti helyesírással tartsd meg (magyar ragozással, pl. deployoljuk, commitoltam), NE fordítsd le őket!\n\
         {diarization_rule}\n\
         Időbélyegek: a hangdarab elejéhez viszonyított MM:SS formátumban.\n\
         Ha a szakaszban nincs beszéd (csak csend vagy zene), adj vissza üres `segments` listát. SOHA ne találj ki vagy ismételj szöveget!{strict_extra}"
    )
}
