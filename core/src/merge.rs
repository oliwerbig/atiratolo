use crate::audio::SpeechInterval;
use crate::models::{ChunkRecord, RawChunkTranscript, Segment, TimeMapEntry};
use std::collections::HashSet;
use uuid::Uuid;

/// Parses `MM:SS`, `HH:MM:SS`, or `MM:SS.mmm` into milliseconds.
pub fn parse_timestamp_ms(ts: &str) -> Option<u64> {
    let clean = ts.trim().trim_matches(|c| c == '[' || c == ']');
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.len() {
        2 => {
            let mins: u64 = parts[0].trim().parse().ok()?;
            let secs: f64 = parts[1].trim().replace(',', ".").parse().ok()?;
            Some(mins * 60_000 + (secs * 1000.0).round() as u64)
        }
        3 => {
            let hrs: u64 = parts[0].trim().parse().ok()?;
            let mins: u64 = parts[1].trim().parse().ok()?;
            let secs: f64 = parts[2].trim().replace(',', ".").parse().ok()?;
            Some(hrs * 3_600_000 + mins * 60_000 + (secs * 1000.0).round() as u64)
        }
        _ => None,
    }
}

/// Projects a chunk-relative timestamp onto the original timeline using `TimeMapEntry`s.
pub fn project_chunk_ms(chunk_ms: u64, time_map: &[TimeMapEntry], fallback_offset_ms: u64) -> u64 {
    if time_map.is_empty() {
        return fallback_offset_ms + chunk_ms;
    }
    for entry in time_map {
        if chunk_ms >= entry.chunk_start_ms && chunk_ms <= entry.chunk_end_ms {
            return entry.project_to_original(chunk_ms);
        }
    }
    if let Some(last) = time_map.last() {
        if chunk_ms > last.chunk_end_ms {
            return last.orig_end_ms + (chunk_ms - last.chunk_end_ms);
        }
    }
    time_map[0].orig_start_ms + chunk_ms
}

/// Gently snaps drifted segment boundaries to the nearest VAD speech interval within ±2000ms.
pub fn vad_anchor_timestamp(ms: u64, speech_intervals: &[SpeechInterval], is_start: bool) -> u64 {
    const MAX_SNAP_MS: u64 = 2_000;
    let mut best = ms;
    let mut best_dist = MAX_SNAP_MS + 1;
    for iv in speech_intervals {
        let target = if is_start { iv.start_ms } else { iv.end_ms };
        let dist = ms.abs_diff(target);
        if dist < best_dist {
            best_dist = dist;
            best = target;
        }
    }
    best
}

fn normalize_tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(String::from)
        .collect()
}

pub fn token_jaccard(a: &str, b: &str) -> f64 {
    let ta: HashSet<String> = normalize_tokens(a).into_iter().collect();
    let tb: HashSet<String> = normalize_tokens(b).into_iter().collect();
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count() as f64;
    let union = ta.union(&tb).count() as f64;
    inter / union
}

/// Detects Gemini hallucination loops (repeating 3-grams or 4-grams >= 4 times).
pub fn detect_ngram_repetition_loop(text: &str) -> bool {
    let tokens = normalize_tokens(text);
    if tokens.len() < 12 {
        return false;
    }
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for win in tokens.windows(3) {
        let key = win.join(" ");
        let c = counts.entry(key).or_insert(0);
        *c += 1;
        if *c >= 4 {
            return true;
        }
    }
    false
}

/// Evaluates whether a chunk's transcript looks suspicious (loop, silent drop, monotonicity).
pub fn evaluate_chunk_suspect(chunk: &ChunkRecord, raw: &RawChunkTranscript) -> Option<String> {
    let combined: String = raw
        .segments
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    if detect_ngram_repetition_loop(&combined) {
        return Some("Ismétlődő szöveghurok (lehetséges hallucináció)".into());
    }

    let speech_secs = (chunk.speech_ms as f64 / 1000.0).max(1.0);
    let chars_per_sec = combined.chars().count() as f64 / speech_secs;

    // Very low char/sec on significant speech -> possible summarization/truncation
    if chunk.speech_ms > 30_000 && chars_per_sec < 2.2 {
        return Some(format!(
            "Gyanúsan rövid átirat ({chars_per_sec:.1} kar/mp) – lehetséges kihagyás vagy összefoglalás"
        ));
    }
    // Excessively high char/sec -> possible hallucination
    if chunk.speech_ms > 10_000 && chars_per_sec > 35.0 {
        return Some(format!(
            "Gyanúsan sok szöveg ({chars_per_sec:.1} kar/mp) – lehetséges hallucináció"
        ));
    }

    let mut prev_start = 0u64;
    let mut out_of_order = 0usize;
    for s in &raw.segments {
        if let Some(st) = parse_timestamp_ms(&s.start) {
            if st + 5000 < prev_start {
                out_of_order += 1;
            }
            prev_start = prev_start.max(st);
        }
    }
    if out_of_order >= 2 {
        return Some("Nem monoton időbélyegek a darabban".into());
    }

    None
}

/// Converts completed chunks into a merged, deduplicated, chronologically sorted segment list.
pub fn merge_chunks_to_segments(
    job_id: &str,
    chunks: &[ChunkRecord],
    speech_intervals: &[SpeechInterval],
    channel_mode: bool,
) -> (Vec<Segment>, Vec<crate::models::RawSpeakerHint>) {
    let mut all_segments: Vec<Segment> = Vec::new();
    let mut all_hints = Vec::new();

    for chunk in chunks {
        let Some(raw_str) = &chunk.raw_json else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<RawChunkTranscript>(raw_str) else {
            continue;
        };
        all_hints.extend(parsed.speakers.clone());

        let is_suspect = chunk.suspect_reason.is_some();
        for seg in parsed.segments {
            let text = seg.text.trim().to_string();
            if text.is_empty() {
                continue;
            }
            let raw_start = parse_timestamp_ms(&seg.start).unwrap_or(0);
            let raw_end = parse_timestamp_ms(&seg.end).unwrap_or(raw_start + 2000);
            let mut abs_start = project_chunk_ms(raw_start, &chunk.time_map, chunk.offset_ms);
            let mut abs_end = project_chunk_ms(raw_end, &chunk.time_map, chunk.offset_ms);

            if !speech_intervals.is_empty() {
                abs_start = vad_anchor_timestamp(abs_start, speech_intervals, true);
                abs_end = vad_anchor_timestamp(abs_end, speech_intervals, false).max(abs_start + 300);
            }
            if abs_end < abs_start {
                abs_end = abs_start + 500;
            }

            let speaker_label = if channel_mode {
                format!("Csatorna {}", chunk.channel_idx + 1)
            } else {
                seg.speaker.trim().to_string()
            };

            all_segments.push(Segment {
                id: Uuid::new_v4().to_string(),
                job_id: job_id.to_string(),
                chunk_id: Some(chunk.id.clone()),
                start_ms: abs_start,
                end_ms: abs_end,
                speaker_id: None,
                speaker_label: Some(speaker_label),
                text,
                clean_text: None,
                translated_text: None,
                edited: false,
                suspect: is_suspect,
                bookmarked: false,
            });
        }
    }

    all_segments.sort_by_key(|s| (s.start_ms, s.end_ms));

    // Overlap deduplication (within 10s proximity and >= 0.75 Jaccard token similarity)
    let mut deduped: Vec<Segment> = Vec::with_capacity(all_segments.len());
    for seg in all_segments {
        if let Some(prev) = deduped.last_mut() {
            let same_chunk = prev.chunk_id == seg.chunk_id;
            let near_in_time = seg.start_ms <= prev.end_ms + 8_000;
            if !same_chunk && near_in_time && token_jaccard(&prev.text, &seg.text) >= 0.75 {
                // Keep the longer/more complete version
                if seg.text.len() > prev.text.len() {
                    prev.text = seg.text;
                    prev.end_ms = prev.end_ms.max(seg.end_ms);
                }
                continue;
            }
        }
        deduped.push(seg);
    }

    (deduped, all_hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ChunkStatus, RawModelSegment};

    #[test]
    fn timestamp_parsing_supports_mmss_and_hhmmss() {
        assert_eq!(parse_timestamp_ms("02:15"), Some(135_000));
        assert_eq!(parse_timestamp_ms("[01:02:03.500]"), Some(3_723_500));
    }

    #[test]
    fn ngram_loop_detector_catches_hallucination() {
        let normal = "Ez egy teljesen normális magyar mondat a projekt tervezéséről.";
        assert!(!detect_ngram_repetition_loop(normal));

        let loop_txt = "köszönöm szépen a köszönöm szépen a köszönöm szépen a köszönöm szépen a";
        assert!(detect_ngram_repetition_loop(loop_txt));
    }

    #[test]
    fn overlap_dedup_removes_duplicate_sentence_across_chunks() {
        let c1 = ChunkRecord {
            id: "c1".into(),
            job_id: "j1".into(),
            idx: 0,
            channel_idx: 0,
            offset_ms: 0,
            dur_ms: 60_000,
            speech_ms: 60_000,
            time_map: vec![TimeMapEntry {
                chunk_start_ms: 0,
                chunk_end_ms: 60_000,
                orig_start_ms: 0,
                orig_end_ms: 60_000,
            }],
            audio_path: None,
            status: ChunkStatus::Done,
            attempts: 1,
            raw_json: Some(
                serde_json::to_string(&RawChunkTranscript {
                    segments: vec![RawModelSegment {
                        start: "00:55".into(),
                        end: "01:00".into(),
                        speaker: "S1".into(),
                        text: "És akkor térjünk rá a következő napirendi pontra.".into(),
                    }],
                    speakers: vec![],
                })
                .unwrap(),
            ),
            tokens_in: 100,
            tokens_out: 50,
            cost_usd: 0.001,
            suspect_reason: None,
            error: None,
        };

        let c2 = ChunkRecord {
            id: "c2".into(),
            idx: 1,
            offset_ms: 55_000,
            time_map: vec![TimeMapEntry {
                chunk_start_ms: 0,
                chunk_end_ms: 60_000,
                orig_start_ms: 55_000,
                orig_end_ms: 115_000,
            }],
            raw_json: Some(
                serde_json::to_string(&RawChunkTranscript {
                    segments: vec![
                        RawModelSegment {
                            start: "00:00".into(),
                            end: "00:05".into(),
                            speaker: "S1".into(),
                            text: "És akkor térjünk rá a következő napirendi pontra!".into(),
                        },
                        RawModelSegment {
                            start: "00:06".into(),
                            end: "00:12".into(),
                            speaker: "S2".into(),
                            text: "Rendben, nézzük a költségvetést.".into(),
                        },
                    ],
                    speakers: vec![],
                })
                .unwrap(),
            ),
            ..c1.clone()
        };

        let (merged, _) = merge_chunks_to_segments("j1", &[c1, c2], &[], false);
        assert_eq!(merged.len(), 2);
        assert!(merged[1].text.contains("költségvetést"));
    }
}
