export type JobStatus =
  | "queued"
  | "probing"
  | "extracting"
  | "chunking"
  | "transcribing"
  | "diarizing"
  | "merging"
  | "done"
  | "paused"
  | "cancelling"
  | "cancelled"
  | "failed";

export type ProcessingMode = "standard" | "batch";
export type ApiTier = "free" | "paid" | "vertex_eu";

export interface JobOptions {
  lang_hint: string | null;
  model: string;
  ai_model: string;
  mode: ProcessingMode;
  glossary_id: string | null;
  custom_terms: string[];
  enable_diarization: boolean;
  split_stereo_channels: boolean;
  strip_fillers_during_transcription: boolean;
  keep_audio_proxy: boolean;
  incognito: boolean;
  target_chunk_secs: number;
  max_chunk_secs: number;
  overlap_secs: number;
  job_cost_cap_usd: number | null;
  tags: string[];
  project_name: string | null;
}

export interface Job {
  id: string;
  title: string;
  source_path: string;
  proxy_path: string | null;
  fingerprint: string;
  duration_ms: number;
  mode: ProcessingMode;
  status: JobStatus;
  lang_hint: string | null;
  model: string;
  options: JobOptions;
  cost_usd_est: number;
  cost_usd_actual: number;
  incognito: boolean;
  tags: string[];
  project_name: string | null;
  waveform_peaks: number[];
  created_at: string;
  updated_at: string;
  error: string | null;
}

export interface ChunkRecord {
  id: string;
  job_id: string;
  idx: number;
  channel_idx: number;
  offset_ms: number;
  dur_ms: number;
  speech_ms: number;
  status: "pending" | "running" | "done" | "failed" | "suspect";
  attempts: number;
  tokens_in: number;
  tokens_out: number;
  cost_usd: number;
  suspect_reason: string | null;
  error: string | null;
}

export interface Speaker {
  id: string;
  job_id: string;
  label: string;
  display_name: string;
  suggested_name: string | null;
  color: string;
}

export interface Segment {
  id: string;
  job_id: string;
  chunk_id: string | null;
  start_ms: number;
  end_ms: number;
  speaker_id: string | null;
  speaker_label: string | null;
  text: string;
  clean_text: string | null;
  translated_text: string | null;
  edited: boolean;
  suspect: boolean;
  bookmarked: boolean;
}

export interface AiOutput {
  id: string;
  job_id: string;
  kind: string;
  title: string;
  prompt: string;
  content_md: string;
  model: string;
  tokens_in: number;
  tokens_out: number;
  cost_usd: number;
  created_at: string;
}

export interface JobDetails {
  job: Job;
  chunks: ChunkRecord[];
  speakers: Speaker[];
  segments: Segment[];
  ai_outputs: AiOutput[];
}

export interface AuthStatus {
  has_api_key: boolean;
  has_vertex_token: boolean;
  has_notion_token: boolean;
  api_tier: ApiTier;
  monthly_cost_usd: number;
  monthly_cap_usd: number | null;
  diarization_model: {
    model_name: string;
    model_path: string;
    installed: boolean;
    size_mb_approx: number;
  };
}

export interface SearchHit {
  job_id: string;
  job_title: string;
  segment_id: string;
  start_ms: number;
  end_ms: number;
  speaker_label: string | null;
  snippet: string;
}

export interface PromptTemplate {
  id: string;
  name: string;
  description: string;
  prompt: string;
}

export interface JobProgressEvent {
  job_id: string;
  status: JobStatus;
  completed_chunks: number;
  total_chunks: number;
  progress_pct: number;
  cost_usd_actual: number;
  message: string;
}

export interface Glossary {
  id: string;
  name: string;
  terms: string[];
  created_at: string;
}

export interface AppConfig {
  data_dir: string;
  cache_dir: string;
  ffmpeg_path: string;
  ffprobe_path: string;
  ytdlp_path: string;
  api_tier: ApiTier;
  default_model: string;
  default_ai_model?: string;
  max_concurrency: number;
  audio_tokens_per_sec: number;
  monthly_cost_cap_usd: number | null;
  default_job_cost_cap_usd: number | null;
  keep_audio_proxy_default: boolean;
  obsidian_vault_path: string | null;
  webhook_url: string | null;
  watch_folder_path: string | null;
  vertex_project_id: string | null;
  vertex_region: string;
  local_api_enabled: boolean;
  local_api_port: number;
  ui_language: string;
}

export function defaultJobOptions(): JobOptions {
  return {
    lang_hint: "hu",
    model: "gemini-transcribe-1",
    ai_model: "gemini-helium",
    mode: "standard",
    glossary_id: null,
    custom_terms: [],
    enable_diarization: true,
    split_stereo_channels: true,
    strip_fillers_during_transcription: false,
    keep_audio_proxy: true,
    incognito: false,
    target_chunk_secs: 300,
    max_chunk_secs: 480,
    overlap_secs: 5,
    job_cost_cap_usd: 5.0,
    tags: [],
    project_name: null,
  };
}

export function formatTimeMs(ms: number): string {
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}
