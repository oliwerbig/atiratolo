use crate::backends::{
    build_transcription_system_prompt, AiTextResult, ChunkContext, ChunkTranscriptionResult,
    RemoteModelInfo, TranscriptionBackend,
};
use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use crate::models::{ProcessingMode, RawChunkTranscript, RawModelSegment};
use async_trait::async_trait;
use base64::Engine;
use reqwest::Client;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com";

pub struct GeminiApiBackend {
    client: Client,
    api_key: String,
    cfg: AppConfig,
}

impl GeminiApiBackend {
    pub fn new(api_key: String, cfg: AppConfig) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .expect("failed to build reqwest client");
        Self {
            client,
            api_key,
            cfg,
        }
    }

    fn is_dedicated_transcribe_model(model: &str) -> bool {
        model.contains("transcribe")
    }

    fn to_bcp47(lang: &str) -> String {
        match lang.trim().to_lowercase().as_str() {
            "hu" => "hu-HU".into(),
            "en" => "en-US".into(),
            "de" => "de-DE".into(),
            "fr" => "fr-FR".into(),
            "es" => "es-ES".into(),
            other => other.to_string(),
        }
    }

    fn transcript_response_schema() -> Value {
        json!({
            "type": "OBJECT",
            "properties": {
                "segments": {
                    "type": "ARRAY",
                    "items": {
                        "type": "OBJECT",
                        "properties": {
                            "start": { "type": "STRING" },
                            "end": { "type": "STRING" },
                            "speaker": { "type": "STRING" },
                            "text": { "type": "STRING" }
                        },
                        "required": ["start", "end", "speaker", "text"]
                    }
                },
                "speakers": {
                    "type": "ARRAY",
                    "items": {
                        "type": "OBJECT",
                        "properties": {
                            "label": { "type": "STRING" },
                            "suggested_name": { "type": "STRING", "nullable": true },
                            "hint": { "type": "STRING", "nullable": true }
                        },
                        "required": ["label"]
                    }
                }
            },
            "required": ["segments"]
        })
    }

    fn compute_actual_cost(
        &self,
        model: &str,
        tokens_in: u64,
        tokens_out: u64,
        is_audio: bool,
        batch: bool,
    ) -> f64 {
        let p = self
            .cfg
            .pricing
            .get(model)
            .or_else(|| self.cfg.pricing.get("gemini-helium"))
            .cloned()
            .unwrap_or_else(|| {
                crate::models::default_pricing_catalog()["gemini-helium"].clone()
            });
        let in_rate = if is_audio {
            p.audio_input_per_1m_usd
        } else {
            p.text_input_per_1m_usd
        };
        let mut cost = (tokens_in as f64 / 1_000_000.0) * in_rate
            + (tokens_out as f64 / 1_000_000.0) * p.output_per_1m_usd;
        if batch {
            cost *= 0.5;
        }
        cost
    }

    /// Resumable upload to Gemini Files API using `x-goog-api-key` header; waits for `ACTIVE`.
    async fn upload_file(&self, audio_path: &Path, mime_type: &str) -> Result<(String, String)> {
        let bytes = tokio::fs::read(audio_path).await?;
        let display_name = audio_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("chunk.m4a");

        let start_url = format!("{GEMINI_BASE_URL}/upload/v1beta/files");
        let init_resp = self
            .client
            .post(&start_url)
            .header("x-goog-api-key", &self.api_key)
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Command", "start")
            .header("X-Goog-Upload-Header-Content-Length", bytes.len().to_string())
            .header("X-Goog-Upload-Header-Content-Type", mime_type)
            .json(&json!({ "file": { "display_name": display_name } }))
            .send()
            .await?;

        if !init_resp.status().is_success() {
            let status = init_resp.status();
            let body = init_resp.text().await.unwrap_or_default();
            return Err(Self::map_http_error(status.as_u16(), &body, None));
        }

        let upload_url = init_resp
            .headers()
            .get("x-goog-upload-url")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| CoreError::InvalidModelOutput("Hiányzó x-goog-upload-url".into()))?
            .to_string();

        let upload_resp = self
            .client
            .post(&upload_url)
            .header("Content-Length", bytes.len().to_string())
            .header("X-Goog-Upload-Offset", "0")
            .header("X-Goog-Upload-Command", "upload, finalize")
            .body(bytes)
            .send()
            .await?;

        if !upload_resp.status().is_success() {
            let status = upload_resp.status();
            let body = upload_resp.text().await.unwrap_or_default();
            return Err(Self::map_http_error(status.as_u16(), &body, None));
        }

        let json: Value = upload_resp.json().await?;
        let name = json["file"]["name"]
            .as_str()
            .ok_or_else(|| CoreError::InvalidModelOutput("Hiányzó file.name".into()))?
            .to_string();
        let uri = json["file"]["uri"]
            .as_str()
            .ok_or_else(|| CoreError::InvalidModelOutput("Hiányzó file.uri".into()))?
            .to_string();

        // Poll until ACTIVE (required for larger audio chunks on Files API)
        if json["file"]["state"].as_str() == Some("PROCESSING") {
            let poll_url = format!("{GEMINI_BASE_URL}/v1beta/{name}");
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if let Ok(pr) = self
                    .client
                    .get(&poll_url)
                    .header("x-goog-api-key", &self.api_key)
                    .send()
                    .await
                {
                    if let Ok(st) = pr.json::<Value>().await {
                        match st["state"].as_str() {
                            Some("ACTIVE") => break,
                            Some("FAILED") => {
                                return Err(CoreError::Audio(
                                    "A Gemini Files API feldolgozása sikertelen volt.".into(),
                                ));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        Ok((name, uri))
    }

    async fn delete_remote_file(&self, file_name: &str) {
        let url = format!("{GEMINI_BASE_URL}/v1beta/{file_name}");
        let _ = self
            .client
            .delete(&url)
            .header("x-goog-api-key", &self.api_key)
            .send()
            .await;
    }

    fn map_http_error(status: u16, body: &str, retry_after: Option<u64>) -> CoreError {
        match status {
            401 | 403 => CoreError::Auth(format!(
                "Érvénytelen API-kulcs vagy hiányzó jogosultság (HTTP {status}): {body}"
            )),
            429 => CoreError::RateLimit {
                message: format!("API rate limit / kvóta elérve: {body}"),
                retry_after_secs: retry_after,
            },
            500..=599 => CoreError::RateLimit {
                message: format!("Gemini szerverhiba (HTTP {status}): {body}"),
                retry_after_secs: retry_after.or(Some(4)),
            },
            _ => CoreError::InvalidModelOutput(format!("HTTP {status}: {body}")),
        }
    }

    async fn call_generate_content(&self, model: &str, payload: &Value) -> Result<Value> {
        let url = format!("{GEMINI_BASE_URL}/v1beta/models/{model}:generateContent");

        let mut backoff = 1u64;
        for attempt in 0..5 {
            let resp = self
                .client
                .post(&url)
                .header("x-goog-api-key", &self.api_key)
                .json(payload)
                .send()
                .await?;
            let status = resp.status();
            let retry_after = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());

            if status.is_success() {
                return Ok(resp.json().await?);
            }

            let body = resp.text().await.unwrap_or_default();
            let err = Self::map_http_error(status.as_u16(), &body, retry_after);
            if matches!(err, CoreError::RateLimit { .. }) && attempt < 4 {
                let wait = retry_after.unwrap_or(backoff);
                tokio::time::sleep(Duration::from_secs(wait)).await;
                backoff = (backoff * 2).min(32);
                continue;
            }
            return Err(err);
        }
        Err(CoreError::RateLimit {
            message: "Kimerült az újrapróbálások száma".into(),
            retry_after_secs: None,
        })
    }

    async fn call_batch_generate(&self, model: &str, request_payload: &Value) -> Result<Value> {
        let url = format!("{GEMINI_BASE_URL}/v1beta/models/{model}:batchGenerateContent");
        let body = json!({
            "batch": {
                "display_name": format!("atiratolo-batch-{}", uuid::Uuid::new_v4()),
                "input_config": {
                    "requests": {
                        "requests": [
                            { "request": request_payload }
                        ]
                    }
                }
            }
        });

        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", &self.api_key)
            .json(&body)
            .send()
            .await?;
        if !resp.status().is_success() {
            return self.call_generate_content(model, request_payload).await;
        }
        let op: Value = resp.json().await?;
        let Some(op_name) = op["name"].as_str() else {
            return self.call_generate_content(model, request_payload).await;
        };

        let poll_url = format!("{GEMINI_BASE_URL}/v1beta/{op_name}");
        for _ in 0..360 {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let pr = self
                .client
                .get(&poll_url)
                .header("x-goog-api-key", &self.api_key)
                .send()
                .await?;
            if !pr.status().is_success() {
                continue;
            }
            let st: Value = pr.json().await?;
            if st["done"].as_bool() == Some(true) {
                if let Some(first_resp) =
                    st["response"]["inlinedResponses"]["inlinedResponses"][0]["response"].as_object()
                {
                    return Ok(Value::Object(first_resp.clone()));
                }
                return Err(CoreError::InvalidModelOutput(
                    "Üres vagy hibás Batch API válasz".into(),
                ));
            }
        }
        Err(CoreError::RateLimit {
            message: "Batch API időtúllépés".into(),
            retry_after_secs: Some(30),
        })
    }

    /// Parses `gemini-transcribe-1` `generateContent` responses:
    /// Handles `part.audioTranscription` (official multi-part joining with `" "`),
    /// `word_info` annotations, and plain-text/JSON fallback.
    fn parse_dedicated_transcribe_response(resp_json: &Value) -> Result<RawChunkTranscript> {
        let mut word_items: Vec<(String, f64, f64, String)> = Vec::new();
        let mut audio_trans_parts: Vec<String> = Vec::new();

        if let Some(parts) = resp_json["candidates"][0]["content"]["parts"].as_array() {
            for p in parts {
                // Official `generateContent` part.audioTranscription format
                if let Some(at) = p.get("audioTranscription").or_else(|| p.get("audio_transcription")) {
                    if let Some(txt) = at["text"].as_str() {
                        let trimmed = txt.trim();
                        if !trimmed.is_empty() {
                            audio_trans_parts.push(trimmed.to_string());
                        }
                    }
                    if let Some(words) = at["words"].as_array() {
                        for w in words {
                            let txt = w["word"].as_str().or_else(|| w["text"].as_str()).unwrap_or("").trim().to_string();
                            if txt.is_empty() {
                                continue;
                            }
                            let sp = Self::normalize_speaker_label(w["speaker"].as_str());
                            let st = Self::parse_offset_secs(&w["startOffset"]).or_else(|| Self::parse_offset_secs(&w["start_offset"])).unwrap_or(0.0);
                            let en = Self::parse_offset_secs(&w["endOffset"]).or_else(|| Self::parse_offset_secs(&w["end_offset"])).unwrap_or(st + 0.3);
                            word_items.push((sp, st, en, txt));
                        }
                    }
                }

                // Interactions-style `annotations` (`word_info`)
                if let Some(anns) = p["annotations"].as_array() {
                    for a in anns {
                        if a["type"].as_str() == Some("word_info") || a.get("start_offset").is_some()
                        {
                            let txt = a["text"].as_str().unwrap_or("").trim().to_string();
                            if txt.is_empty() {
                                continue;
                            }
                            let sp = Self::normalize_speaker_label(a["speaker"].as_str());
                            let st = Self::parse_offset_secs(&a["start_offset"]).unwrap_or(0.0);
                            let en = Self::parse_offset_secs(&a["end_offset"]).unwrap_or(st + 0.3);
                            word_items.push((sp, st, en, txt));
                        }
                    }
                }
            }
        }

        if !word_items.is_empty() {
            let mut segments = Vec::new();
            let mut cur_sp = word_items[0].0.clone();
            let mut cur_start = word_items[0].1;
            let mut cur_end = word_items[0].2;
            let mut cur_words: Vec<String> = Vec::new();

            for (sp, st, en, txt) in word_items {
                let speaker_changed = sp != cur_sp;
                let long_pause = st > cur_end + 1.5;
                let too_long = (en - cur_start) >= 18.0
                    && cur_words.last().map(|w| w.ends_with(['.', '?', '!'])).unwrap_or(false);

                if !cur_words.is_empty() && (speaker_changed || long_pause || too_long) {
                    segments.push(RawModelSegment {
                        start: Self::fmt_mmss_f64(cur_start),
                        end: Self::fmt_mmss_f64(cur_end),
                        speaker: cur_sp.clone(),
                        text: cur_words.join(" "),
                    });
                    cur_words.clear();
                    cur_sp = sp;
                    cur_start = st;
                }
                cur_end = en.max(cur_end);
                cur_words.push(txt);
            }
            if !cur_words.is_empty() {
                segments.push(RawModelSegment {
                    start: Self::fmt_mmss_f64(cur_start),
                    end: Self::fmt_mmss_f64(cur_end),
                    speaker: cur_sp,
                    text: cur_words.join(" "),
                });
            }
            return Ok(RawChunkTranscript {
                segments,
                speakers: Vec::new(),
            });
        }

        // Official multi-part audioTranscription joining with spaces
        if !audio_trans_parts.is_empty() {
            return Ok(RawChunkTranscript {
                segments: vec![RawModelSegment {
                    start: "00:00".into(),
                    end: "00:10".into(),
                    speaker: "Beszélő 1".into(),
                    text: audio_trans_parts.join(" "),
                }],
                speakers: Vec::new(),
            });
        }

        // Fallback: text part (JSON or plain transcript; default to empty if SMART cleared all text)
        let text = resp_json["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .trim();
        if let Ok(parsed) = serde_json::from_str::<RawChunkTranscript>(text) {
            return Ok(parsed);
        }
        if text.is_empty() {
            return Ok(RawChunkTranscript {
                segments: Vec::new(),
                speakers: Vec::new(),
            });
        }
        Ok(RawChunkTranscript {
            segments: vec![RawModelSegment {
                start: "00:00".into(),
                end: "00:10".into(),
                speaker: "Beszélő 1".into(),
                text: text.to_string(),
            }],
            speakers: Vec::new(),
        })
    }

    fn normalize_speaker_label(raw: Option<&str>) -> String {
        raw.map(|s| {
            if let Some(num) = s.strip_prefix("spk:") {
                let idx: usize = num.parse().unwrap_or(0);
                format!("Beszélő {}", idx + 1)
            } else {
                s.to_string()
            }
        })
        .unwrap_or_else(|| "Beszélő 1".to_string())
    }

    fn parse_offset_secs(v: &Value) -> Option<f64> {
        if let Some(f) = v.as_f64() {
            return Some(f);
        }
        if let Some(s) = v.as_str() {
            return s.trim().trim_end_matches('s').parse::<f64>().ok();
        }
        None
    }

    fn fmt_mmss_f64(secs: f64) -> String {
        let total = secs.max(0.0);
        let m = (total / 60.0).floor() as u64;
        let s = total - (m as f64 * 60.0);
        format!("{m:02}:{s:05.2}")
    }
}

#[async_trait]
impl TranscriptionBackend for GeminiApiBackend {
    fn name(&self) -> &'static str {
        "gemini_api"
    }

    async fn transcribe_chunk(
        &self,
        audio_path: &Path,
        ctx: &ChunkContext,
    ) -> Result<ChunkTranscriptionResult> {
        let meta = tokio::fs::metadata(audio_path).await?;
        let mime = match audio_path.extension().and_then(|e| e.to_str()) {
            Some("ogg") => "audio/ogg",
            Some("mp3") => "audio/mp3",
            Some("wav") => "audio/wav",
            Some("flac") => "audio/flac",
            Some("webm") => "audio/webm",
            _ => "audio/m4a",
        };

        // Dedicated `gemini-transcribe-1` does not support Batch API; route Batch jobs to `gemini-helium` (-50%)
        let effective_model =
            if ctx.mode == ProcessingMode::Batch && Self::is_dedicated_transcribe_model(&ctx.model)
            {
                "gemini-helium".to_string()
            } else {
                ctx.model.clone()
            };

        let mut uploaded_name: Option<String> = None;
        let audio_part = if meta.len() <= 900_000 {
            let bytes = tokio::fs::read(audio_path).await?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            json!({ "inlineData": { "mimeType": mime, "data": b64 } })
        } else {
            let (fname, furi) = self.upload_file(audio_path, mime).await?;
            uploaded_name = Some(fname);
            json!({ "fileData": { "mimeType": mime, "fileUri": furi } })
        };

        let is_dedicated = Self::is_dedicated_transcribe_model(&effective_model);
        let payload = if is_dedicated {
            let mut atc = json!({
                "mode": if ctx.strip_fillers { "SMART" } else { "VERBATIM" },
                "word_timestamp": true,
                "diarization": ctx.enable_diarization,
            });
            if let Some(lang) = &ctx.lang_hint {
                if !lang.trim().is_empty() && lang != "auto" {
                    atc["language_codes"] = json!([Self::to_bcp47(lang)]);
                }
            }
            if !ctx.glossary_terms.is_empty() {
                atc["custom_vocabulary"] = json!(ctx.glossary_terms.iter().take(1000).collect::<Vec<_>>());
            }
            json!({
                "contents": [{
                    "parts": [audio_part]
                }],
                "generationConfig": {
                    "audioTranscriptionConfig": atc
                }
            })
        } else {
            let sys_prompt = build_transcription_system_prompt(ctx);
            let thinking_level = if effective_model.contains("helium")
                || effective_model.contains("flash-lite")
            {
                "MINIMAL"
            } else {
                "LOW"
            };
            let gen_cfg = json!({
                "responseMimeType": "application/json",
                "responseSchema": Self::transcript_response_schema(),
                "thinkingConfig": { "thinkingLevel": thinking_level }
            });
            json!({
                "systemInstruction": { "parts": [{ "text": sys_prompt }] },
                "contents": [{
                    "role": "user",
                    "parts": [
                        audio_part,
                        { "text": "Írd át a teljes hangdarabot pontosan a megadott JSON sémában." }
                    ]
                }],
                "generationConfig": gen_cfg
            })
        };

        let result = if ctx.mode == ProcessingMode::Batch {
            self.call_batch_generate(&effective_model, &payload).await
        } else {
            self.call_generate_content(&effective_model, &payload).await
        };

        if let Some(fname) = uploaded_name {
            self.delete_remote_file(&fname).await;
        }

        let resp_json = result?;

        if let Some(reason) = resp_json["candidates"][0]["finishReason"].as_str() {
            if matches!(reason, "SAFETY" | "RECITATION" | "PROHIBITED_CONTENT") {
                return Err(CoreError::SafetyBlocked {
                    reason: reason.to_string(),
                    message: "A Gemini tartalmi/szerzői jogi szűrője blokkolta ezt a darabot.".into(),
                });
            }
            if reason == "MAX_TOKENS" {
                return Err(CoreError::InvalidModelOutput(
                    "MAX_TOKENS: a darab kimenete csonkolódott, felezés szükséges.".into(),
                ));
            }
        }

        let parsed = if is_dedicated {
            Self::parse_dedicated_transcribe_response(&resp_json)?
        } else {
            let text = resp_json["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .ok_or_else(|| {
                    CoreError::InvalidModelOutput("Hiányzó szöveges kimenet a Gemini válaszban.".into())
                })?;
            serde_json::from_str::<RawChunkTranscript>(text).map_err(|e| {
                CoreError::InvalidModelOutput(format!("Érvénytelen JSON a modelltől: {e}"))
            })?
        };

        let raw_json = serde_json::to_string(&parsed)?;
        let tokens_in = resp_json["usageMetadata"]["promptTokenCount"]
            .as_u64()
            .unwrap_or(0);
        let tokens_out = resp_json["usageMetadata"]["candidatesTokenCount"]
            .as_u64()
            .unwrap_or(0);
        let cost_usd = self.compute_actual_cost(
            &effective_model,
            tokens_in,
            tokens_out,
            true,
            ctx.mode == ProcessingMode::Batch,
        );

        Ok(ChunkTranscriptionResult {
            transcript: parsed,
            raw_json,
            tokens_in,
            tokens_out,
            cost_usd,
        })
    }

    async fn run_text_prompt(
        &self,
        model: &str,
        system_instruction: &str,
        user_prompt: &str,
    ) -> Result<AiTextResult> {
        let effective = if Self::is_dedicated_transcribe_model(model) {
            "gemini-helium"
        } else {
            model
        };
        let payload = json!({
            "systemInstruction": { "parts": [{ "text": system_instruction }] },
            "contents": [{
                "role": "user",
                "parts": [{ "text": user_prompt }]
            }]
        });

        let resp = self.call_generate_content(effective, &payload).await?;
        let content = resp["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let tokens_in = resp["usageMetadata"]["promptTokenCount"]
            .as_u64()
            .unwrap_or(0);
        let tokens_out = resp["usageMetadata"]["candidatesTokenCount"]
            .as_u64()
            .unwrap_or(0);
        let cost_usd = self.compute_actual_cost(effective, tokens_in, tokens_out, false, false);

        Ok(AiTextResult {
            content,
            tokens_in,
            tokens_out,
            cost_usd,
        })
    }

    async fn list_models(&self) -> Result<Vec<RemoteModelInfo>> {
        let url = format!("{GEMINI_BASE_URL}/v1beta/models");
        let resp = self
            .client
            .get(&url)
            .header("x-goog-api-key", &self.api_key)
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::Auth(format!(
                "Nem sikerült lekérdezni a modelleket (HTTP {status}): {body}"
            )));
        }
        let body: Value = resp.json().await?;
        let mut out = Vec::new();
        if let Some(arr) = body["models"].as_array() {
            for m in arr {
                let id = m["name"]
                    .as_str()
                    .unwrap_or("")
                    .trim_start_matches("models/")
                    .to_string();
                if id.starts_with("gemini-") && !id.contains("embedding") {
                    let display = m["displayName"].as_str().unwrap_or(&id).to_string();
                    out.push(RemoteModelInfo {
                        id,
                        display_name: display,
                    });
                }
            }
        }
        Ok(out)
    }

    async fn cleanup_orphaned_uploads(&self) -> Result<usize> {
        let url = format!("{GEMINI_BASE_URL}/v1beta/files");
        let resp = self
            .client
            .get(&url)
            .header("x-goog-api-key", &self.api_key)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(0);
        }
        let body: Value = resp.json().await?;
        let mut deleted = 0usize;
        if let Some(files) = body["files"].as_array() {
            for f in files {
                let display = f["displayName"].as_str().unwrap_or("");
                if display.starts_with("chunk_") || display.contains("atiratolo") {
                    if let Some(name) = f["name"].as_str() {
                        self.delete_remote_file(name).await;
                        deleted += 1;
                    }
                }
            }
        }
        Ok(deleted)
    }
}
