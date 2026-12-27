use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use crate::models::{MediaProbe, TimeMapEntry};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub fn cmd_no_window(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        // CREATE_NO_WINDOW: prevents flashing black console windows from GUI app
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

#[derive(Debug, Clone)]
pub struct SpeechInterval {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone)]
pub struct PlannedChunk {
    pub idx: u32,
    pub channel_idx: u32,
    pub offset_ms: u64,
    pub compressed_dur_ms: u64,
    pub speech_ms: u64,
    pub time_map: Vec<TimeMapEntry>,
}

/// Fast fingerprint: file size + mtime + SHA256 of first & last 1 MB.
/// Avoids copying multi-GB videos while detecting modifications.
pub fn compute_fingerprint(path: &Path) -> Result<String> {
    let meta = std::fs::metadata(path)?;
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    hasher.update(len.to_le_bytes());
    hasher.update(mtime.to_le_bytes());

    let sample_size = 1024 * 1024usize;
    let mut buf = vec![0u8; sample_size.min(len as usize)];
    if !buf.is_empty() {
        file.read_exact(&mut buf)?;
        hasher.update(&buf);
    }
    if len as usize > sample_size {
        file.seek(SeekFrom::End(-(sample_size as i64)))?;
        let mut tail = vec![0u8; sample_size];
        file.read_exact(&mut tail)?;
        hasher.update(&tail);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[derive(Deserialize)]
struct FfprobeOutput {
    format: Option<FfprobeFormat>,
    streams: Option<Vec<FfprobeStream>>,
}

#[derive(Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    channels: Option<u32>,
    sample_rate: Option<String>,
    r_frame_rate: Option<String>,
    avg_frame_rate: Option<String>,
}

pub async fn probe_media(cfg: &AppConfig, path: &Path) -> Result<MediaProbe> {
    let output = cmd_no_window(&cfg.ffprobe_path)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .await
        .map_err(|e| CoreError::Ffmpeg(format!("ffprobe indítási hiba: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(CoreError::Ffmpeg(format!(
            "ffprobe hiba (sérült vagy DRM-védett fájl?): {stderr}"
        )));
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout)?;
    let duration_s: f64 = parsed
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|d| d.parse().ok())
        .unwrap_or(0.0);

    let streams = parsed.streams.unwrap_or_default();
    let audio_streams: Vec<&FfprobeStream> = streams
        .iter()
        .filter(|s| s.codec_type.as_deref() == Some("audio"))
        .collect();

    if audio_streams.is_empty() {
        return Err(CoreError::Audio(
            "A fájl nem tartalmaz hangsávot.".to_string(),
        ));
    }

    let first_audio = audio_streams[0];
    let channels = first_audio.channels.unwrap_or(1);
    let sample_rate: u32 = first_audio
        .sample_rate
        .as_deref()
        .and_then(|s| s.parse().ok())
        .unwrap_or(16_000);
    let codec_name = first_audio
        .codec_name
        .clone()
        .unwrap_or_else(|| "unknown".into());

    let video_stream = streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"));
    let has_video = video_stream.is_some();
    let is_vfr = video_stream
        .map(|v| v.r_frame_rate != v.avg_frame_rate)
        .unwrap_or(false);

    let distinct_stereo_channels = if channels == 2 && duration_s > 2.0 {
        detect_distinct_stereo_channels(cfg, path)
            .await
            .unwrap_or(false)
    } else {
        false
    };

    Ok(MediaProbe {
        duration_ms: (duration_s * 1000.0).round() as u64,
        channels,
        sample_rate,
        codec_name,
        has_video,
        is_vfr,
        audio_stream_count: audio_streams.len() as u32,
        distinct_stereo_channels,
    })
}

/// Checks the first 60s of a stereo file to see if L and R carry distinct speakers
/// (correlation < 0.35), enabling free 100% channel-based diarization!
async fn detect_distinct_stereo_channels(cfg: &AppConfig, path: &Path) -> Result<bool> {
    let output = cmd_no_window(&cfg.ffmpeg_path)
        .args(["-v", "error", "-t", "60", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "2", "-ar", "8000", "-f", "s16le", "-"])
        .output()
        .await
        .map_err(|e| CoreError::Ffmpeg(e.to_string()))?;

    if !output.status.success() || output.stdout.len() < 16_000 {
        return Ok(false);
    }
    let samples: Vec<i16> = output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();

    Ok(compute_stereo_is_distinct(&samples))
}

pub fn compute_stereo_is_distinct(interleaved_lr: &[i16]) -> bool {
    let pairs = interleaved_lr.len() / 2;
    if pairs < 1000 {
        return false;
    }
    let mut sum_l2 = 0.0f64;
    let mut sum_r2 = 0.0f64;
    let mut sum_lr = 0.0f64;
    for i in 0..pairs {
        let l = interleaved_lr[2 * i] as f64;
        let r = interleaved_lr[2 * i + 1] as f64;
        sum_l2 += l * l;
        sum_r2 += r * r;
        sum_lr += l * r;
    }
    if sum_l2 < 1e6 || sum_r2 < 1e6 {
        return false;
    }
    let corr = (sum_lr / (sum_l2.sqrt() * sum_r2.sqrt())).abs();
    corr < 0.35
}

/// Extracts unified `.m4a` (AAC 32 kbps mono, 16 kHz) with highpass=80 + loudnorm.
/// Supported natively by Gemini API AND Windows/macOS/Linux WebViews.
pub async fn extract_audio_proxy(
    cfg: &AppConfig,
    source: &Path,
    dest_m4a: &Path,
    channel_pan: Option<&str>,
) -> Result<()> {
    if let Some(p) = dest_m4a.parent() {
        std::fs::create_dir_all(p)?;
    }
    let af = match channel_pan {
        Some(pan) => format!("pan=mono|c0={pan},highpass=f=80,loudnorm=I=-16:TP=-1.5:LRA=11"),
        None => "highpass=f=80,loudnorm=I=-16:TP=-1.5:LRA=11".to_string(),
    };

    let output = cmd_no_window(&cfg.ffmpeg_path)
        .args(["-y", "-v", "error", "-i"])
        .arg(source)
        .args([
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-af",
            &af,
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-movflags",
            "+faststart",
        ])
        .arg(dest_m4a)
        .output()
        .await
        .map_err(|e| CoreError::Ffmpeg(format!("ffmpeg extract hiba: {e}")))?;

    if !output.status.success() {
        return Err(CoreError::Ffmpeg(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    Ok(())
}

/// Streamed VAD + waveform peak extraction directly from ffmpeg stdout pipe.
/// Constant memory footprint even for 10+ hour files.
pub async fn analyze_speech_and_waveform(
    cfg: &AppConfig,
    audio_path: &Path,
    total_duration_ms: u64,
) -> Result<(Vec<SpeechInterval>, Vec<f32>)> {
    let mut child = cmd_no_window(&cfg.ffmpeg_path)
        .args(["-v", "error", "-i"])
        .arg(audio_path)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "s16le", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CoreError::Ffmpeg(e.to_string()))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| CoreError::Ffmpeg("Nem sikerült az ffmpeg stdout olvasása".into()))?;

    // 30 ms frame @ 16 kHz = 480 samples = 960 bytes
    const FRAME_SAMPLES: usize = 480;
    const FRAME_BYTES: usize = FRAME_SAMPLES * 2;
    const FRAME_MS: u64 = 30;

    let mut buf = vec![0u8; FRAME_BYTES];
    let mut frame_energies: Vec<f32> = Vec::new();

    loop {
        let mut read_total = 0;
        while read_total < FRAME_BYTES {
            let n = stdout.read(&mut buf[read_total..]).await?;
            if n == 0 {
                break;
            }
            read_total += n;
        }
        if read_total < 2 {
            break;
        }
        let samples = read_total / 2;
        let mut sum_sq = 0.0f64;
        for i in 0..samples {
            let s = i16::from_le_bytes([buf[2 * i], buf[2 * i + 1]]) as f64 / 32768.0;
            sum_sq += s * s;
        }
        let rms = (sum_sq / samples as f64).sqrt() as f32;
        frame_energies.push(rms);
        if read_total < FRAME_BYTES {
            break;
        }
    }

    let _ = child.wait().await;
    let intervals = detect_speech_from_frame_rms(&frame_energies, FRAME_MS, total_duration_ms);
    let peaks = downsample_waveform(&frame_energies, 200);
    Ok((intervals, peaks))
}

/// Adaptive energy VAD over 30ms frames with hangover & minimum speech filtering.
pub fn detect_speech_from_frame_rms(
    frame_rms: &[f32],
    frame_ms: u64,
    total_duration_ms: u64,
) -> Vec<SpeechInterval> {
    if frame_rms.is_empty() {
        return if total_duration_ms > 0 {
            vec![SpeechInterval {
                start_ms: 0,
                end_ms: total_duration_ms,
            }]
        } else {
            Vec::new()
        };
    }

    // Estimate noise floor from 15th percentile of frame RMS
    let mut sorted = frame_rms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p15 = sorted[(sorted.len() as f32 * 0.15) as usize];
    let p90 = sorted[((sorted.len() as f32 * 0.90) as usize).min(sorted.len() - 1)];
    let threshold = (p15 * 2.5).max(0.008).min((p90 * 0.35).max(0.008));

    let mut raw: Vec<SpeechInterval> = Vec::new();
    let mut in_speech = false;
    let mut start_idx = 0usize;
    let mut silence_frames = 0usize;
    let hangover_frames = 12usize; // ~360 ms

    for (i, &rms) in frame_rms.iter().enumerate() {
        if rms >= threshold {
            if !in_speech {
                in_speech = true;
                start_idx = i;
            }
            silence_frames = 0;
        } else if in_speech {
            silence_frames += 1;
            if silence_frames >= hangover_frames {
                let end_idx = i.saturating_sub(silence_frames - 2);
                raw.push(SpeechInterval {
                    start_ms: start_idx as u64 * frame_ms,
                    end_ms: (end_idx as u64 + 1) * frame_ms,
                });
                in_speech = false;
                silence_frames = 0;
            }
        }
    }
    if in_speech {
        raw.push(SpeechInterval {
            start_ms: start_idx as u64 * frame_ms,
            end_ms: (frame_rms.len() as u64 * frame_ms).min(total_duration_ms.max(frame_rms.len() as u64 * frame_ms)),
        });
    }

    // Merge gaps <= 5000ms (keep natural pauses, strip only long >5s silences!)
    // Add 750ms padding around kept speech islands.
    let pad_ms = 750u64;
    let max_kept_silence_ms = 5_000u64;
    let mut merged: Vec<SpeechInterval> = Vec::new();
    for seg in raw {
        let s = seg.start_ms.saturating_sub(pad_ms);
        let e = if total_duration_ms > 0 {
            (seg.end_ms + pad_ms).min(total_duration_ms)
        } else {
            seg.end_ms + pad_ms
        };
        if let Some(last) = merged.last_mut() {
            if s <= last.end_ms + max_kept_silence_ms {
                last.end_ms = last.end_ms.max(e);
                continue;
            }
        }
        merged.push(SpeechInterval {
            start_ms: s,
            end_ms: e,
        });
    }

    merged
}

pub fn downsample_waveform(frame_rms: &[f32], bins: usize) -> Vec<f32> {
    if frame_rms.is_empty() || bins == 0 {
        return Vec::new();
    }
    let max_val = frame_rms
        .iter()
        .copied()
        .fold(0.0001f32, f32::max);
    let step = (frame_rms.len() as f32 / bins as f32).max(1.0);
    let mut out = Vec::with_capacity(bins);
    for b in 0..bins {
        let start = (b as f32 * step) as usize;
        let end = (((b + 1) as f32 * step) as usize).min(frame_rms.len());
        if start >= frame_rms.len() {
            break;
        }
        let peak = frame_rms[start..end.max(start + 1)]
            .iter()
            .copied()
            .fold(0.0f32, f32::max);
        out.push((peak / max_val).clamp(0.0, 1.0));
    }
    out
}

/// Plans 4-6 min (hard cap `max_chunk_secs`) chunks with silence-stripped TimeMaps and `overlap_secs` overlap.
pub fn plan_chunks_with_timemap(
    speech_islands: &[SpeechInterval],
    channel_idx: u32,
    target_chunk_secs: u64,
    max_chunk_secs: u64,
    overlap_secs: u64,
) -> Vec<PlannedChunk> {
    if speech_islands.is_empty() {
        return Vec::new();
    }
    let target_ms = target_chunk_secs.max(60) * 1000;
    let max_ms = max_chunk_secs.max(target_chunk_secs) * 1000;
    let overlap_ms = overlap_secs * 1000;

    // First break any single continuous speech island larger than max_ms into target_ms slices
    let mut atomic: Vec<SpeechInterval> = Vec::new();
    for island in speech_islands {
        let mut cursor = island.start_ms;
        while cursor < island.end_ms {
            let remaining = island.end_ms - cursor;
            let slice_len = if remaining > max_ms {
                target_ms
            } else {
                remaining
            };
            let end = (cursor + slice_len).min(island.end_ms);
            atomic.push(SpeechInterval {
                start_ms: cursor,
                end_ms: end,
            });
            if end >= island.end_ms {
                break;
            }
            // Add overlap on forced split inside continuous speech
            cursor = end.saturating_sub(overlap_ms);
            if cursor <= atomic.last().unwrap().start_ms {
                cursor = end;
            }
        }
    }

    let mut chunks: Vec<PlannedChunk> = Vec::new();
    let mut cur_entries: Vec<TimeMapEntry> = Vec::new();
    let mut cur_compressed_ms = 0u64;

    for slice in atomic {
        let len = slice.end_ms.saturating_sub(slice.start_ms);
        if len == 0 {
            continue;
        }
        if !cur_entries.is_empty() && cur_compressed_ms + len > max_ms {
            let offset_ms = cur_entries[0].orig_start_ms;
            chunks.push(PlannedChunk {
                idx: chunks.len() as u32,
                channel_idx,
                offset_ms,
                compressed_dur_ms: cur_compressed_ms,
                speech_ms: cur_compressed_ms,
                time_map: std::mem::take(&mut cur_entries),
            });
            cur_compressed_ms = 0;
        }

        cur_entries.push(TimeMapEntry {
            chunk_start_ms: cur_compressed_ms,
            chunk_end_ms: cur_compressed_ms + len,
            orig_start_ms: slice.start_ms,
            orig_end_ms: slice.end_ms,
        });
        cur_compressed_ms += len;

        if cur_compressed_ms >= target_ms {
            let offset_ms = cur_entries[0].orig_start_ms;
            chunks.push(PlannedChunk {
                idx: chunks.len() as u32,
                channel_idx,
                offset_ms,
                compressed_dur_ms: cur_compressed_ms,
                speech_ms: cur_compressed_ms,
                time_map: std::mem::take(&mut cur_entries),
            });
            cur_compressed_ms = 0;
        }
    }

    if !cur_entries.is_empty() {
        let offset_ms = cur_entries[0].orig_start_ms;
        chunks.push(PlannedChunk {
            idx: chunks.len() as u32,
            channel_idx,
            offset_ms,
            compressed_dur_ms: cur_compressed_ms,
            speech_ms: cur_compressed_ms,
            time_map: cur_entries,
        });
    }

    chunks
}

/// Cuts a planned chunk (potentially concatenating multiple non-silent segments) into `.m4a`.
pub async fn cut_chunk_audio(
    cfg: &AppConfig,
    proxy_audio: &Path,
    chunk: &PlannedChunk,
    dest_path: &Path,
) -> Result<PathBuf> {
    if let Some(p) = dest_path.parent() {
        std::fs::create_dir_all(p)?;
    }

    let mut filter_parts = Vec::new();
    let mut concat_inputs = Vec::new();
    for (i, entry) in chunk.time_map.iter().enumerate() {
        let start_s = entry.orig_start_ms as f64 / 1000.0;
        let end_s = entry.orig_end_ms as f64 / 1000.0;
        filter_parts.push(format!(
            "[0:a]atrim=start={start_s:.3}:end={end_s:.3},asetpts=PTS-STARTPTS[a{i}]"
        ));
        concat_inputs.push(format!("[a{i}]"));
    }
    let filter_complex = if chunk.time_map.len() == 1 {
        let e = &chunk.time_map[0];
        format!(
            "[0:a]atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[outa]",
            e.orig_start_ms as f64 / 1000.0,
            e.orig_end_ms as f64 / 1000.0
        )
    } else {
        format!(
            "{};{}concat=n={}:v=0:a=1[outa]",
            filter_parts.join(";"),
            concat_inputs.join(""),
            chunk.time_map.len()
        )
    };

    let output = cmd_no_window(&cfg.ffmpeg_path)
        .args(["-y", "-v", "error", "-i"])
        .arg(proxy_audio)
        .args([
            "-filter_complex",
            &filter_complex,
            "-map",
            "[outa]",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-ar",
            "16000",
            "-ac",
            "1",
        ])
        .arg(dest_path)
        .output()
        .await
        .map_err(|e| CoreError::Ffmpeg(format!("Chunk vágási hiba: {e}")))?;

    if !output.status.success() {
        return Err(CoreError::Ffmpeg(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    Ok(dest_path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vad_strips_long_silence_and_keeps_speech() {
        // 30ms frames: 100 frames speech (3s), 300 frames silence (9s), 100 frames speech (3s)
        let mut rms = Vec::new();
        rms.extend(std::iter::repeat(0.2f32).take(100));
        rms.extend(std::iter::repeat(0.001f32).take(300));
        rms.extend(std::iter::repeat(0.25f32).take(100));

        let intervals = detect_speech_from_frame_rms(&rms, 30, 15_000);
        assert_eq!(intervals.len(), 2);
        assert!(intervals[0].end_ms < 4500);
        assert!(intervals[1].start_ms > 10_000);
    }

    #[test]
    fn chunk_planner_respects_max_duration_and_timemap() {
        // 25 minutes continuous speech
        let islands = vec![SpeechInterval {
            start_ms: 0,
            end_ms: 25 * 60 * 1000,
        }];
        let chunks = plan_chunks_with_timemap(&islands, 0, 300, 480, 5);
        assert!(chunks.len() >= 5);
        for c in &chunks {
            assert!(c.compressed_dur_ms <= 480 * 1000);
            assert!(!c.time_map.is_empty());
        }
    }

    #[test]
    fn stereo_correlation_detects_distinct_channels() {
        // L has sine wave, R has silence/different signal
        let mut interleaved = Vec::with_capacity(4000);
        for i in 0..2000 {
            let l = ((i as f64 * 0.1).sin() * 12000.0) as i16;
            let r = if i > 1000 {
                ((i as f64 * 0.37).cos() * 12000.0) as i16
            } else {
                0
            };
            interleaved.push(l);
            interleaved.push(r);
        }
        assert!(compute_stereo_is_distinct(&interleaved));

        // Identical mono duplicated to stereo -> NOT distinct
        let mut mono_dup = Vec::with_capacity(4000);
        for i in 0..2000 {
            let v = ((i as f64 * 0.1).sin() * 12000.0) as i16;
            mono_dup.push(v);
            mono_dup.push(v);
        }
        assert!(!compute_stereo_is_distinct(&mono_dup));
    }
}
