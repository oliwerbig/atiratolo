use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Probing,
    Extracting,
    Chunking,
    Transcribing,
    Diarizing,
    Merging,
    Done,
    Paused,
    Cancelling,
    Cancelled,
    Failed,
}

impl JobStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Probing => "probing",
            Self::Extracting => "extracting",
            Self::Chunking => "chunking",
            Self::Transcribing => "transcribing",
            Self::Diarizing => "diarizing",
            Self::Merging => "merging",
            Self::Done => "done",
            Self::Paused => "paused",
            Self::Cancelling => "cancelling",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "probing" => Self::Probing,
            "extracting" => Self::Extracting,
            "chunking" => Self::Chunking,
            "transcribing" => Self::Transcribing,
            "diarizing" => Self::Diarizing,
            "merging" => Self::Merging,
            "done" => Self::Done,
            "paused" => Self::Paused,
            "cancelling" => Self::Cancelling,
            "cancelled" => Self::Cancelled,
            _ => Self::Failed,
        }
    }

    pub fn is_in_flight(&self) -> bool {
        matches!(
            self,
            Self::Probing
                | Self::Extracting
                | Self::Chunking
                | Self::Transcribing
                | Self::Diarizing
                | Self::Merging
                | Self::Cancelling
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChunkStatus {
    Pending,
    Running,
    Done,
    Failed,
    Suspect,
}

impl ChunkStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Suspect => "suspect",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "done" => Self::Done,
            "suspect" => Self::Suspect,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingMode {
    #[default]
    Standard,
    Batch,
}

impl ProcessingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Batch => "batch",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "batch" => Self::Batch,
            _ => Self::Standard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApiTier {
    #[default]
    Free,
    Paid,
    VertexEu,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeMapEntry {
    /// Start inside the silence-compressed chunk (ms)
    pub chunk_start_ms: u64,
    /// End inside the silence-compressed chunk (ms)
    pub chunk_end_ms: u64,
    /// Corresponding start in the original source audio (ms)
    pub orig_start_ms: u64,
    /// Corresponding end in the original source audio (ms)
    pub orig_end_ms: u64,
}

impl TimeMapEntry {
    pub fn project_to_original(&self, chunk_ms: u64) -> u64 {
        let rel = chunk_ms.saturating_sub(self.chunk_start_ms);
        let max_len = self.orig_end_ms.saturating_sub(self.orig_start_ms);
        self.orig_start_ms + rel.min(max_len)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobOptions {
    pub lang_hint: Option<String>,
    pub model: String,
    #[serde(default = "default_ai_model_id")]
    pub ai_model: String,
    pub mode: ProcessingMode,
    pub glossary_id: Option<String>,
    pub custom_terms: Vec<String>,
    pub enable_diarization: bool,
    pub split_stereo_channels: bool,
    pub strip_fillers_during_transcription: bool,
    pub keep_audio_proxy: bool,
    pub incognito: bool,
    pub target_chunk_secs: u64,
    pub max_chunk_secs: u64,
    pub overlap_secs: u64,
    pub job_cost_cap_usd: Option<f64>,
    pub tags: Vec<String>,
    pub project_name: Option<String>,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            lang_hint: Some("hu".to_string()),
            model: "gemini-transcribe-1".to_string(),
            ai_model: default_ai_model_id(),
            mode: ProcessingMode::Standard,
            glossary_id: None,
            custom_terms: Vec::new(),
            enable_diarization: true,
            split_stereo_channels: true,
            strip_fillers_during_transcription: false,
            keep_audio_proxy: true,
            incognito: false,
            target_chunk_secs: 300, // 5 min optimal target
            max_chunk_secs: 480,    // 8 min hard cap
            overlap_secs: 5,
            job_cost_cap_usd: Some(5.0),
            tags: Vec::new(),
            project_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub title: String,
    pub source_path: String,
    pub proxy_path: Option<String>,
    pub fingerprint: String,
    pub duration_ms: u64,
    pub mode: ProcessingMode,
    pub status: JobStatus,
    pub lang_hint: Option<String>,
    pub model: String,
    pub options: JobOptions,
    pub cost_usd_est: f64,
    pub cost_usd_actual: f64,
    pub incognito: bool,
    pub tags: Vec<String>,
    pub project_name: Option<String>,
    pub waveform_peaks: Vec<f32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub id: String,
    pub job_id: String,
    pub idx: u32,
    pub channel_idx: u32,
    pub offset_ms: u64,
    pub dur_ms: u64,
    pub speech_ms: u64,
    pub time_map: Vec<TimeMapEntry>,
    pub audio_path: Option<String>,
    pub status: ChunkStatus,
    pub attempts: u32,
    pub raw_json: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
    pub suspect_reason: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    pub job_id: String,
    pub chunk_id: Option<String>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_id: Option<String>,
    pub speaker_label: Option<String>,
    pub text: String,
    pub clean_text: Option<String>,
    pub translated_text: Option<String>,
    pub edited: bool,
    pub suspect: bool,
    pub bookmarked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Speaker {
    pub id: String,
    pub job_id: String,
    pub label: String,
    pub display_name: String,
    pub suggested_name: Option<String>,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Glossary {
    pub id: String,
    pub name: String,
    pub terms: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiOutput {
    pub id: String,
    pub job_id: String,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub content_md: String,
    pub model: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost_usd: f64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawModelSegment {
    pub start: String,
    pub end: String,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawSpeakerHint {
    pub label: String,
    pub suggested_name: Option<String>,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawChunkTranscript {
    pub segments: Vec<RawModelSegment>,
    #[serde(default)]
    pub speakers: Vec<RawSpeakerHint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CostEstimate {
    pub model: String,
    pub mode: ProcessingMode,
    pub duration_secs: f64,
    pub estimated_audio_tokens: u64,
    pub estimated_output_tokens: u64,
    pub estimated_usd: f64,
    pub batch_discount_applied: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPricing {
    pub id: String,
    pub display_name: String,
    pub audio_input_per_1m_usd: f64,
    pub text_input_per_1m_usd: f64,
    pub output_per_1m_usd: f64,
    pub supports_batch: bool,
    pub max_output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub job_id: String,
    pub job_title: String,
    pub segment_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker_label: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobProgressEvent {
    pub job_id: String,
    pub status: JobStatus,
    pub completed_chunks: u32,
    pub total_chunks: u32,
    pub progress_pct: f32,
    pub cost_usd_actual: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobDetails {
    pub job: Job,
    pub chunks: Vec<ChunkRecord>,
    pub speakers: Vec<Speaker>,
    pub segments: Vec<Segment>,
    pub ai_outputs: Vec<AiOutput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaProbe {
    pub duration_ms: u64,
    pub channels: u32,
    pub sample_rate: u32,
    pub codec_name: String,
    pub has_video: bool,
    pub is_vfr: bool,
    pub audio_stream_count: u32,
    pub distinct_stereo_channels: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub id: String,
    pub name: String,
    pub description: String,
    pub prompt: String,
}

pub fn default_prompt_templates() -> Vec<PromptTemplate> {
    vec![
        PromptTemplate {
            id: "summary".into(),
            name: "Vezetői összefoglaló".into(),
            description: "Tömör összefoglaló, fő megállapítások és kulcspontok időbélyegekkel.".into(),
            prompt: "Készíts magyar nyelvű, strukturált vezetői összefoglalót az átiratból: 1) Rövid összefoglalás (3-5 mondat), 2) Fő témakörök és kulcsmegállapítások [MM:SS] hivatkozásokkal, 3) Nyitott kérdések.".into(),
        },
        PromptTemplate {
            id: "meeting_minutes".into(),
            name: "Meeting jegyzőkönyv + teendők".into(),
            description: "Résztvevők, döntések, felelősökhöz rendelt action itemek.".into(),
            prompt: "Készíts pontos meeting jegyzőkönyvet az átirat alapján: Résztvevők, Napirendi pontok, Meghozott döntések, valamint egy táblázat a teendőkről (Feladat | Felelős | Határidő, ha elhangzott | Időbélyeg [MM:SS]).".into(),
        },
        PromptTemplate {
            id: "chapters".into(),
            name: "Időbélyeges fejezetek (Podcast / YouTube)".into(),
            description: "Fejezetlista pontos kezdési időpontokkal és rövid leírással.".into(),
            prompt: "Bontsd az átiratot logikai fejezetekre. Minden fejezethez add meg a kezdő időbélyeget [HH:MM:SS] vagy [MM:SS] formátumban, egy ütős címet és 1-2 mondatos összefoglalót.".into(),
        },
        PromptTemplate {
            id: "interview".into(),
            name: "Interjú-kivonat és idézetek".into(),
            description: "Kiemelt szó szerinti idézetek, fő állítások és cikk-vázlat.".into(),
            prompt: "Elemezd az interjút: gyűjtsd ki a 5-10 legerősebb, pontos szó szerinti idézetet időbélyeggel [MM:SS] és beszélővel, majd írj egy cikk-vázlatot a fő gondolatmenet alapján.".into(),
        },
        PromptTemplate {
            id: "lecture_notes".into(),
            name: "Előadás-jegyzet és fogalomtár".into(),
            description: "Tanulási jegyzet, definíciók és ellenőrző kérdések.".into(),
            prompt: "Készíts részletes, tanulásra alkalmas előadás-jegyzetet: témakörök szerinti vázlat, fontos fogalmak és definíciók listája, valamint 5 ellenőrző kérdés válaszokkal.".into(),
        },
    ]
}

pub fn default_speaker_colors() -> &'static [&'static str] {
    &[
        "#3b82f6", "#10b981", "#f59e0b", "#ef4444", "#8b5cf6", "#ec4899", "#06b6d4", "#84cc16",
    ]
}

pub fn default_ai_model_id() -> String {
    "gemini-helium".to_string()
}

pub fn default_pricing_catalog() -> HashMap<String, ModelPricing> {
    let mut map = HashMap::new();
    let items = vec![
        ModelPricing {
            id: "gemini-transcribe-1".into(),
            display_name: "Gemini Transcribe 1 (Dedikált ASR – Ajánlott)".into(),
            audio_input_per_1m_usd: 1.25,
            text_input_per_1m_usd: 1.25,
            output_per_1m_usd: 7.50,
            supports_batch: false,
            max_output_tokens: 262_144,
        },
        ModelPricing {
            id: "gemini-transcribe-live-1".into(),
            display_name: "Gemini Transcribe Live 1 (Valós idejű streaming)".into(),
            audio_input_per_1m_usd: 1.25,
            text_input_per_1m_usd: 1.25,
            output_per_1m_usd: 7.50,
            supports_batch: false,
            max_output_tokens: 8_192,
        },
        ModelPricing {
            id: "gemini-helium".into(),
            display_name: "Gemini Helium (Alapértelmezett multimodális / AI Műhely / Batch -50%)".into(),
            audio_input_per_1m_usd: 1.50,
            text_input_per_1m_usd: 1.50,
            output_per_1m_usd: 7.50,
            supports_batch: true,
            max_output_tokens: 65_536,
        },
        ModelPricing {
            id: "gemini-3.5-flash-lite".into(),
            display_name: "Gemini 3.5 Flash-Lite (Ultra-takarékos / Batch -50%)".into(),
            audio_input_per_1m_usd: 0.30,
            text_input_per_1m_usd: 0.30,
            output_per_1m_usd: 2.50,
            supports_batch: true,
            max_output_tokens: 65_536,
        },
        ModelPricing {
            id: "gemini-4-neon".into(),
            display_name: "Gemini 4 Neon (Csúcsmodell – gyors mély elemzés / Q&A)".into(),
            audio_input_per_1m_usd: 2.00,
            text_input_per_1m_usd: 2.00,
            output_per_1m_usd: 12.00,
            supports_batch: true,
            max_output_tokens: 65_536,
        },
        ModelPricing {
            id: "gemini-4-carbon".into(),
            display_name: "Gemini 4 Carbon (Maximális gondolkodási mélység)".into(),
            audio_input_per_1m_usd: 3.00,
            text_input_per_1m_usd: 3.00,
            output_per_1m_usd: 15.00,
            supports_batch: true,
            max_output_tokens: 65_536,
        },
    ];
    for item in items {
        map.insert(item.id.clone(), item);
    }
    map
}
