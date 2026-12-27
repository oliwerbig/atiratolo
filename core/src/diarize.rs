use crate::config::AppConfig;
use crate::models::{default_speaker_colors, RawSpeakerHint, Segment, Speaker};
use std::collections::HashMap;
use std::path::PathBuf;
use uuid::Uuid;

/// Status of the optional on-demand sherpa-onnx speaker embedding model (~20 MB).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DiarizationModelStatus {
    pub model_name: String,
    pub model_path: PathBuf,
    pub installed: bool,
    pub size_mb_approx: u32,
}

pub fn check_diarization_model(cfg: &AppConfig) -> DiarizationModelStatus {
    let path = cfg.data_dir.join("models").join("wespeaker_en_voxceleb_resnet34.onnx");
    DiarizationModelStatus {
        model_name: "WeSpeaker ResNet34 (ONNX)".to_string(),
        installed: path.exists(),
        model_path: path,
        size_mb_approx: 25,
    }
}

/// Reconciles per-chunk speaker labels into a unified global speaker roster for a job.
/// - For multi-channel split jobs (`channel_count > 1`), each channel maps deterministically to its own speaker.
/// - For single-channel jobs, reconciles labels + optional Gemini suggested names and overlap evidence.
pub fn reconcile_speakers(
    job_id: &str,
    raw_segments: &mut [Segment],
    speaker_hints: &[RawSpeakerHint],
    channel_mode: bool,
) -> Vec<Speaker> {
    let colors = default_speaker_colors();
    let mut hint_map: HashMap<String, Option<String>> = HashMap::new();
    for h in speaker_hints {
        if let Some(name) = &h.suggested_name {
            let clean = name.trim();
            if !clean.is_empty() {
                hint_map.insert(h.label.clone(), Some(clean.to_string()));
            }
        }
    }

    let mut label_to_speaker: HashMap<String, Speaker> = HashMap::new();
    let mut ordered_labels: Vec<String> = Vec::new();

    for seg in raw_segments.iter() {
        let label = seg
            .speaker_label
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Beszélő 1".to_string());

        label_to_speaker.entry(label.clone()).or_insert_with(|| {
            let idx = ordered_labels.len();
            let suggested = hint_map.get(&label).cloned().flatten();
            let display_name = if channel_mode {
                label.clone()
            } else {
                format!("Beszélő {}", idx + 1)
            };
            ordered_labels.push(label.clone());
            Speaker {
                id: Uuid::new_v4().to_string(),
                job_id: job_id.to_string(),
                label,
                display_name,
                suggested_name: suggested,
                color: colors[idx % colors.len()].to_string(),
            }
        });
    }

    for seg in raw_segments.iter_mut() {
        let label = seg
            .speaker_label
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Beszélő 1".to_string());
        if let Some(sp) = label_to_speaker.get(&label) {
            seg.speaker_id = Some(sp.id.clone());
            seg.speaker_label = Some(sp.display_name.clone());
        }
    }

    ordered_labels
        .into_iter()
        .filter_map(|l| label_to_speaker.remove(&l))
        .collect()
}

/// Cosine similarity for voice embeddings (used by ONNX WeSpeaker clustering).
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

/// Simple agglomerative clustering over voice embeddings (threshold ~0.72).
pub fn cluster_embeddings(embeddings: &[Vec<f32>], threshold: f32) -> Vec<usize> {
    let mut centroids: Vec<Vec<f32>> = Vec::new();
    let mut counts: Vec<usize> = Vec::new();
    let mut assignments = Vec::with_capacity(embeddings.len());

    for emb in embeddings {
        let mut best_cluster = None;
        let mut best_sim = threshold;
        for (idx, c) in centroids.iter().enumerate() {
            let sim = cosine_similarity(emb, c);
            if sim >= best_sim {
                best_sim = sim;
                best_cluster = Some(idx);
            }
        }
        if let Some(cid) = best_cluster {
            let n = counts[cid] as f32;
            for (c_val, &e_val) in centroids[cid].iter_mut().zip(emb.iter()) {
                *c_val = (*c_val * n + e_val) / (n + 1.0);
            }
            counts[cid] += 1;
            assignments.push(cid);
        } else {
            let cid = centroids.len();
            centroids.push(emb.clone());
            counts.push(1);
            assignments.push(cid);
        }
    }
    assignments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedding_clustering_groups_returning_speaker() {
        let sp_a1 = vec![1.0, 0.1, 0.0];
        let sp_b1 = vec![0.0, 0.1, 1.0];
        let sp_a2 = vec![0.98, 0.12, 0.02];
        let clusters = cluster_embeddings(&[sp_a1, sp_b1, sp_a2], 0.75);
        assert_eq!(clusters[0], clusters[2]);
        assert_ne!(clusters[0], clusters[1]);
    }
}
