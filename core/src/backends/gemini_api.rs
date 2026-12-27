use crate::backends::{
    build_transcription_system_prompt, AiTextResult, ChunkContext, ChunkTranscriptionResult,
    RemoteModelInfo, TranscriptionBackend,
};
use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use crate::models::{ProcessingMode, RawChunkTranscript};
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
            .or_else(|| self.cfg.pricing.get("gemini-2.5-flash"))
            .cloned()
            .unwrap_or_else(|| crate::models::default_pricing_catalog()["gemini-2.5-flash"].clone());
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

    /// Resumable upload to Gemini Files API; returns (file_name, file_uri).
    async fn upload_file(&self, audio_path: &Path, mime_type: &str) -> Result<(String, String)> {
        let bytes = tokio::fs::read(audio_path).await?;
        let display_name = audio_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("chunk.m4a");

        let start_url = format!("{GEMINI_BASE_URL}/upload/v1beta/files?key={}", self.api_key);
        let init_resp = self
            .client
            .post(&start_url)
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

        // Wait until Gemini finishes processing the uploaded audio file (ACTIVE state)
        if json["file"]["state"].as_str() == Some("PROCESSING") {
            let poll_url = format!("{GEMINI_BASE_URL}/v1beta/{name}?key={}", self.api_key);
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if let Ok(pr) = self.client.get(&poll_url).send().await {
                    if let Ok(st) = pr.json::<Value>().await {
                        match st["state"].as_str() {
                            Some("ACTIVE") => break,
                            Some("FAILED") => {
                                return Err(CoreError::Audio(
                                    "A Gemini Files API feldolgozása sikertelen volt a hangdarabon.".into(),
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
        let url = format!("{GEMINI_BASE_URL}/v1beta/{file_name}?key={}", self.api_key);
        let _ = self.client.delete(&url).send().await;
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
        let url = format!(
            "{GEMINI_BASE_URL}/v1beta/models/{model}:generateContent?key={}",
            self.api_key
        );

        let mut backoff = 1u64;
        for attempt in 0..5 {
            let resp = self.client.post(&url).json(payload).send().await?;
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

    /// Submits a single-request Gemini Batch API job (-50% cost) and polls until done.
    async fn call_batch_generate(&self, model: &str, request_payload: &Value) -> Result<Value> {
        let url = format!(
            "{GEMINI_BASE_URL}/v1beta/models/{model}:batchGenerateContent?key={}",
            self.api_key
        );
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

        let resp = self.client.post(&url).json(&body).send().await?;
        if !resp.status().is_success() {
            // Graceful fallback to standard generateContent if batch endpoint isn't enabled on tier
            return self.call_generate_content(model, request_payload).await;
        }
        let op: Value = resp.json().await?;
        let Some(op_name) = op["name"].as_str() else {
            return self.call_generate_content(model, request_payload).await;
        };

        let poll_url = format!("{GEMINI_BASE_URL}/v1beta/{op_name}?key={}", self.api_key);
        for _ in 0..360 {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let pr = self.client.get(&poll_url).send().await?;
            if !pr.status().is_success() {
                continue;
            }
            let st: Value = pr.json().await?;
            if st["done"].as_bool() == Some(true) {
                if let Some(first_resp) = st["response"]["inlinedResponses"]["inlinedResponses"][0]["response"].as_object() {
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
            _ => "audio/mp4",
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

        let sys_prompt = build_transcription_system_prompt(ctx);
        let mut gen_cfg = json!({
            "temperature": 0.0,
            "responseMimeType": "application/json",
            "responseSchema": Self::transcript_response_schema(),
        });
        // Critical cost protection: disable thinking tokens on Gemini 2.5 transcription!
        if ctx.model.contains("2.5") {
            gen_cfg["thinkingConfig"] = json!({ "thinkingBudget": 0 });
        }

        let payload = json!({
            "systemInstruction": { "parts": [{ "text": sys_prompt }] },
            "contents": [{
                "role": "user",
                "parts": [
                    audio_part,
                    { "text": "Írd át a teljes hangdarabot pontosan a megadott JSON sémában." }
                ]
            }],
            "generationConfig": gen_cfg
        });

        let result = if ctx.mode == ProcessingMode::Batch {
            self.call_batch_generate(&ctx.model, &payload).await
        } else {
            self.call_generate_content(&ctx.model, &payload).await
        };

        // Always clean up uploaded file from Google Files API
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

        let text = resp_json["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| {
                CoreError::InvalidModelOutput("Hiányzó szöveges kimenet a Gemini válaszban.".into())
            })?;

        let parsed: RawChunkTranscript = serde_json::from_str(text).map_err(|e| {
            CoreError::InvalidModelOutput(format!("Érvénytelen JSON a modelltől: {e}"))
        })?;

        let tokens_in = resp_json["usageMetadata"]["promptTokenCount"]
            .as_u64()
            .unwrap_or(0);
        let tokens_out = resp_json["usageMetadata"]["candidatesTokenCount"]
            .as_u64()
            .unwrap_or(0);
        let cost_usd = self.compute_actual_cost(
            &ctx.model,
            tokens_in,
            tokens_out,
            true,
            ctx.mode == ProcessingMode::Batch,
        );

        Ok(ChunkTranscriptionResult {
            transcript: parsed,
            raw_json: text.to_string(),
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
        let payload = json!({
            "system_instruction": { "parts": [{ "text": system_instruction }] },
            "contents": [{
                "role": "user",
                "parts": [{ "text": user_prompt }]
            }],
            "generationConfig": { "temperature": 0.2 }
        });

        let resp = self.call_generate_content(model, &payload).await?;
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
        let cost_usd = self.compute_actual_cost(model, tokens_in, tokens_out, false, false);

        Ok(AiTextResult {
            content,
            tokens_in,
            tokens_out,
            cost_usd,
        })
    }

    async fn list_models(&self) -> Result<Vec<RemoteModelInfo>> {
        let url = format!("{GEMINI_BASE_URL}/v1beta/models?key={}", self.api_key);
        let resp = self.client.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(CoreError::Auth("Nem sikerült lekérdezni a modelleket.".into()));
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
        let url = format!("{GEMINI_BASE_URL}/v1beta/files?key={}", self.api_key);
        let resp = self.client.get(&url).send().await?;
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
