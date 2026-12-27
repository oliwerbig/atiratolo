use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Real-time WebSocket configuration for `gemini-transcribe-live-1` and `gemini-4-live-translate`
/// over the official Gemini Live `BidiGenerateContent` (`v1beta`) surface.
pub const GEMINI_LIVE_WS_URL: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSessionConfig {
    pub model: String,
    pub smart_mode: bool,
    pub custom_vocabulary: Vec<String>,
}

impl Default for LiveSessionConfig {
    fn default() -> Self {
        Self {
            model: "gemini-transcribe-live-1".to_string(),
            smart_mode: true,
            custom_vocabulary: Vec::new(),
        }
    }
}

/// Builds the initial WebSocket `setup` frame for `gemini-transcribe-live-1` (16 kHz PCM streaming).
/// Per official Gemini Live API rules: `word_timestamp` and `diarization` are NOT supported on
/// `gemini-transcribe-live-1` (passing them returns 400 INVALID_ARGUMENT) and are intentionally omitted.
pub fn build_live_setup_message(cfg: &LiveSessionConfig) -> Value {
    let mut iat = json!({
        "mode": if cfg.smart_mode { "SMART" } else { "VERBATIM" },
    });
    if !cfg.custom_vocabulary.is_empty() {
        iat["customVocabulary"] = json!(cfg.custom_vocabulary.iter().take(1000).collect::<Vec<_>>());
    }

    json!({
        "setup": {
            "model": format!("models/{}", cfg.model),
            "generationConfig": {
                "responseModalities": ["TEXT"]
            },
            "inputAudioTranscription": iat
        }
    })
}

/// Builds a `realtimeInput` PCM 16kHz chunk frame (`audio` key, never deprecated `media`).
pub fn build_live_audio_chunk_message(pcm16k_base64: &str) -> Value {
    json!({
        "realtimeInput": {
            "audio": {
                "mimeType": "audio/pcm;rate=16000",
                "data": pcm16k_base64
            }
        }
    })
}
