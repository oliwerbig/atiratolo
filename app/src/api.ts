import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AiOutput,
  AppConfig,
  AuthStatus,
  Glossary,
  Job,
  JobDetails,
  JobOptions,
  JobProgressEvent,
  PromptTemplate,
  SearchHit,
  Segment,
} from "./types";

export const api = {
  getAuthStatus: () => invoke<AuthStatus>("get_auth_status"),
  setApiKey: (key: string) => invoke<void>("set_api_key", { key }),
  setVertexToken: (token: string) => invoke<void>("set_vertex_token", { token }),
  setNotionToken: (token: string) => invoke<void>("set_notion_token", { token }),
  testApiConnection: () =>
    invoke<Array<{ id: string; display_name: string }>>("test_api_connection"),
  getConfig: () => invoke<AppConfig>("get_config"),
  updateConfig: (config: AppConfig) => invoke<void>("update_config", { config }),

  listJobs: () => invoke<Job[]>("list_jobs"),
  getJobDetails: (jobId: string) => invoke<JobDetails>("get_job_details", { jobId }),
  createAndStartJob: (sourcePath: string, options: JobOptions, useFake = false) =>
    invoke<Job>("create_and_start_job", { sourcePath, options, useFake }),
  ingestUrlAndStart: (url: string, options: JobOptions) =>
    invoke<Job>("ingest_url_and_start", { url, options }),
  pauseJob: (jobId: string) => invoke<void>("pause_job", { jobId }),
  resumeJob: (jobId: string) => invoke<void>("resume_job", { jobId }),
  cancelJob: (jobId: string) => invoke<void>("cancel_job", { jobId }),
  retryChunk: (jobId: string, chunkId: string, overrideModel?: string) =>
    invoke<JobDetails>("retry_chunk", { jobId, chunkId, overrideModel: overrideModel ?? null }),
  deleteJob: (jobId: string) => invoke<void>("delete_job", { jobId }),

  updateSegment: (
    segmentId: string,
    patch: { text?: string; speakerId?: string; bookmarked?: boolean }
  ) =>
    invoke<void>("update_segment", {
      segmentId,
      text: patch.text ?? null,
      speakerId: patch.speakerId ?? null,
      bookmarked: patch.bookmarked ?? null,
    }),
  splitSegment: (segmentId: string, splitCharIdx: number) =>
    invoke<Segment[]>("split_segment", { segmentId, splitCharIdx }),
  mergeSegments: (firstId: string, secondId: string) =>
    invoke<void>("merge_segments", { firstId, secondId }),
  findAndReplace: (jobId: string, find: string, replace: string) =>
    invoke<number>("find_and_replace", { jobId, find, replace }),

  renameSpeaker: (speakerId: string, displayName: string) =>
    invoke<void>("rename_speaker", { speakerId, displayName }),
  mergeSpeakers: (sourceSpeakerId: string, targetSpeakerId: string) =>
    invoke<void>("merge_speakers", { sourceSpeakerId, targetSpeakerId }),

  searchLibrary: (query: string) => invoke<SearchHit[]>("search_library", { query }),

  getPromptTemplates: () => invoke<PromptTemplate[]>("get_prompt_templates"),
  runAiPostProcess: (
    jobId: string,
    kind: string,
    title: string,
    prompt: string,
    model?: string
  ) =>
    invoke<AiOutput>("run_ai_post_process", {
      jobId,
      kind,
      title,
      prompt,
      model: model ?? null,
    }),
  generateSegmentLayer: (jobId: string, targetLang?: string) =>
    invoke<number>("generate_segment_layer", { jobId, targetLang: targetLang ?? null }),

  exportJobFile: (jobId: string, format: string, destPath: string, useCleanText: boolean) =>
    invoke<void>("export_job_file", { jobId, format, destPath, useCleanText }),
  renderClipboardText: (jobId: string, preset: string, useCleanText: boolean) =>
    invoke<string>("render_clipboard_text", { jobId, preset, useCleanText }),
  exportObsidian: (jobId: string, useCleanText: boolean) =>
    invoke<string>("export_obsidian", { jobId, useCleanText }),
  exportNotion: (jobId: string, parentPageId: string, useCleanText: boolean) =>
    invoke<string>("export_notion", { jobId, parentPageId, useCleanText }),
  exportClip: (jobId: string, startMs: number, endMs: number, destPath: string) =>
    invoke<string>("export_clip", { jobId, startMs, endMs, destPath }),

  startRecording: (source: "mic_only" | "system_and_mic", deviceName?: string) =>
    invoke<string>("start_recording", { source, deviceName: deviceName ?? null }),
  stopRecording: () => invoke<string>("stop_recording"),
  runDictationClip: (
    audioPath: string,
    tone: "natural" | "formal_email" | "chat_concise" | "code_technical"
  ) => invoke<string>("run_dictation_clip", { audioPath, tone }),

  listGlossaries: () => invoke<Glossary[]>("list_glossaries"),
  saveGlossary: (name: string, terms: string[], id?: string) =>
    invoke<Glossary>("save_glossary", { id: id ?? null, name, terms }),
  deleteGlossary: (id: string) => invoke<void>("delete_glossary", { id }),

  toAssetUrl: (filePath: string) => convertFileSrc(filePath),
  onJobProgress: (cb: (ev: JobProgressEvent) => void): Promise<UnlistenFn> =>
    listen<JobProgressEvent>("job-progress", (e) => cb(e.payload)),
};
