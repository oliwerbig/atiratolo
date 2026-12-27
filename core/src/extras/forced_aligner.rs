use crate::models::Segment;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordTiming {
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Computes word-level timings for karaoke highlight & fine-grained subtitles.
/// Uses character-weighted proportional timing within each VAD-anchored segment
/// (upgradeable to ONNX wav2vec2/MMS CTC forced alignment when the optional model is installed).
pub fn align_segment_words(segment: &Segment) -> Vec<WordTiming> {
    let words: Vec<&str> = segment.text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let total_chars: usize = words.iter().map(|w| w.chars().count().max(1)).sum();
    let total_dur = segment.end_ms.saturating_sub(segment.start_ms).max(100);

    let mut out = Vec::with_capacity(words.len());
    let mut cursor = segment.start_ms;
    for (i, w) in words.iter().enumerate() {
        let weight = w.chars().count().max(1) as f64 / total_chars as f64;
        let dur = (total_dur as f64 * weight).round() as u64;
        let end = if i + 1 == words.len() {
            segment.end_ms.max(cursor + 20)
        } else {
            (cursor + dur).min(segment.end_ms)
        };
        out.push(WordTiming {
            word: (*w).to_string(),
            start_ms: cursor,
            end_ms: end,
        });
        cursor = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_alignment_covers_segment_span() {
        let seg = Segment {
            id: "s1".into(),
            job_id: "j1".into(),
            chunk_id: None,
            start_ms: 1000,
            end_ms: 4000,
            speaker_id: None,
            speaker_label: None,
            text: "Szia világ teszt".into(),
            clean_text: None,
            translated_text: None,
            edited: false,
            suspect: false,
            bookmarked: false,
        };
        let words = align_segment_words(&seg);
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].start_ms, 1000);
        assert_eq!(words[2].end_ms, 4000);
    }
}
