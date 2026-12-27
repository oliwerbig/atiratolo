use crate::backends::{
    AiTextResult, ChunkContext, ChunkTranscriptionResult, TranscriptionBackend,
};
use crate::error::{CoreError, Result};
use crate::models::{RawChunkTranscript, RawModelSegment, RawSpeakerHint};
use async_trait::async_trait;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Default)]
pub struct FakeBackend {
    pub calls: AtomicUsize,
    pub fail_first_n_rate_limit: usize,
    pub cost_per_chunk_usd: f64,
}

impl FakeBackend {
    pub fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            fail_first_n_rate_limit: 0,
            cost_per_chunk_usd: 0.02,
        }
    }

    pub fn with_cost(cost_per_chunk_usd: f64) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            fail_first_n_rate_limit: 0,
            cost_per_chunk_usd,
        }
    }
}

#[async_trait]
impl TranscriptionBackend for FakeBackend {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn transcribe_chunk(
        &self,
        _audio_path: &Path,
        ctx: &ChunkContext,
    ) -> Result<ChunkTranscriptionResult> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if n < self.fail_first_n_rate_limit {
            return Err(CoreError::RateLimit {
                message: "Szimulált 429 hiba".into(),
                retry_after_secs: Some(0),
            });
        }

        let transcript = RawChunkTranscript {
            segments: vec![
                RawModelSegment {
                    start: "00:00".into(),
                    end: "00:08".into(),
                    speaker: "Beszélő 1".into(),
                    text: format!(
                        "Üdvözöllek Péter, ez a {}. hangdarab első magyar mondata a deployról.",
                        ctx.chunk_idx + 1
                    ),
                },
                RawModelSegment {
                    start: "00:09".into(),
                    end: "00:16".into(),
                    speaker: "Beszélő 2".into(),
                    text: format!(
                        "Köszönöm, a {}. részben átnézzük a Gemini Batch API költségeit.",
                        ctx.chunk_idx + 1
                    ),
                },
            ],
            speakers: vec![
                RawSpeakerHint {
                    label: "Beszélő 1".into(),
                    suggested_name: Some("Anna".into()),
                    hint: Some("kérdező".into()),
                },
                RawSpeakerHint {
                    label: "Beszélő 2".into(),
                    suggested_name: Some("Péter".into()),
                    hint: Some("válaszoló".into()),
                },
            ],
        };

        let raw_json = serde_json::to_string(&transcript)?;
        Ok(ChunkTranscriptionResult {
            transcript,
            raw_json,
            tokens_in: 12_000,
            tokens_out: 450,
            cost_usd: self.cost_per_chunk_usd,
        })
    }

    async fn run_text_prompt(
        &self,
        _model: &str,
        _system_instruction: &str,
        user_prompt: &str,
    ) -> Result<AiTextResult> {
        Ok(AiTextResult {
            content: format!("## AI Elemzés (teszt)\n\nFeldolgozott kérés hossza: {} karakter.\n- Fő pont: sikeres tesztfutás [00:00].", user_prompt.len()),
            tokens_in: 500,
            tokens_out: 120,
            cost_usd: 0.0005,
        })
    }
}
