use crate::backends::{ChunkContext, TranscriptionBackend};
use crate::error::Result;
use crate::models::ProcessingMode;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationTone {
    Natural,
    FormalEmail,
    ChatConcise,
    CodeTechnical,
}

/// Wispr-style dictation mode: transcribes a short audio clip and formats it for the active app tone.
pub async fn dictate_clip(
    audio_path: &Path,
    model: &str,
    tone: DictationTone,
    glossary_terms: Vec<String>,
    backend: &dyn TranscriptionBackend,
) -> Result<String> {
    let ctx = ChunkContext {
        chunk_idx: 0,
        total_chunks: 1,
        lang_hint: Some("hu".into()),
        model: model.to_string(),
        mode: ProcessingMode::Standard,
        glossary_terms,
        enable_diarization: false,
        strip_fillers: true,
        strict_retry: false,
    };
    let raw = backend.transcribe_chunk(audio_path, &ctx).await?;
    let plain: String = raw
        .transcript
        .segments
        .into_iter()
        .map(|s| s.text)
        .collect::<Vec<_>>()
        .join(" ");

    if plain.trim().is_empty() || tone == DictationTone::Natural {
        return Ok(plain.trim().to_string());
    }

    let style_hint = match tone {
        DictationTone::FormalEmail => "Formális, udvarias e-mail stílus, pontos írásjelekkel.",
        DictationTone::ChatConcise => "Tömör, közvetlen chat/Slack stílus, felesleges körítés nélkül.",
        DictationTone::CodeTechnical => "Technikai/fejlesztői stílus, angol szakkifejezéseket és azonosítókat érintetlenül hagyva.",
        DictationTone::Natural => "",
    };

    let polished = backend
        .run_text_prompt(
            model,
            &format!("Alakítsd át az alábbi diktált magyar szöveget a kért stílusra. Csak a kész szöveget add vissza, magyarázat nélkül. Stílus: {style_hint}"),
            &plain,
        )
        .await?;
    Ok(polished.content.trim().to_string())
}
