use crate::backends::{
    build_transcription_system_prompt, AiTextResult, ChunkContext, ChunkTranscriptionResult,
    TranscriptionBackend,
};
use crate::config::AppConfig;
use crate::error::{CoreError, Result};
use crate::models::RawChunkTranscript;
use async_trait::async_trait;
use base64::Engine;
use reqwest::Client;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// Google Cloud Vertex AI (EU region) backend for GDPR-compliant enterprise usage.
/// Authenticates with an OAuth/ADC Bearer token bound to the user's GCP project.
pub struct VertexAiBackend {
    client: Client,
    project_id: String,
    region: String,
    access_token: String,
    cfg: AppConfig,
}

impl VertexAiBackend {
    pub fn new(project_id: String, region: String, access_token: String, cfg: AppConfig) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .expect("failed to build reqwest client");
        Self {
            client,
            project_id,
            region,
            access_token,
            cfg,
        }
    }

    fn endpoint(&self, model: &str) -> String {
        format!(
            "https://{region}-aiplatform.googleapis.com/v1/projects/{project}/locations/{region}/publishers/google/models/{model}:generateContent",
            region = self.region,
            project = self.project_id
        )
    }
}

#[async_trait]
impl TranscriptionBackend for VertexAiBackend {
    fn name(&self) -> &'static str {
        "vertex_ai_eu"
    }

    async fn transcribe_chunk(
        &self,
        audio_path: &Path,
        ctx: &ChunkContext,
    ) -> Result<ChunkTranscriptionResult> {
        let bytes = tokio::fs::read(audio_path).await?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        let sys_prompt = build_transcription_system_prompt(ctx);

        let payload = json!({
            "systemInstruction": { "parts": [{ "text": sys_prompt }] },
            "contents": [{
                "role": "user",
                "parts": [
                    { "inlineData": { "mimeType": "audio/mp4", "data": b64 } },
                    { "text": "Írd át a teljes hangdarabot JSON formátumban." }
                ]
            }],
            "generationConfig": {
                "temperature": 0.0,
                "responseMimeType": "application/json",
                "thinkingConfig": { "thinkingBudget": 0 }
            }
        });

        let resp = self
            .client
            .post(self.endpoint(&ctx.model))
            .bearer_auth(&self.access_token)
            .json(&payload)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(if status == 401 || status == 403 {
                CoreError::Auth(format!("Vertex AI hitelesítési hiba ({status}): {body}"))
            } else {
                CoreError::InvalidModelOutput(format!("Vertex AI HTTP {status}: {body}"))
            });
        }

        let val: Value = resp.json().await?;
        let text = val["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| CoreError::InvalidModelOutput("Üres Vertex AI válasz".into()))?;
        let parsed: RawChunkTranscript = serde_json::from_str(text)?;
        let tokens_in = val["usageMetadata"]["promptTokenCount"].as_u64().unwrap_or(0);
        let tokens_out = val["usageMetadata"]["candidatesTokenCount"]
            .as_u64()
            .unwrap_or(0);

        let p = self
            .cfg
            .pricing
            .get(&ctx.model)
            .cloned()
            .unwrap_or_else(|| crate::models::default_pricing_catalog()["gemini-2.5-flash"].clone());
        let cost_usd = (tokens_in as f64 / 1_000_000.0) * p.audio_input_per_1m_usd
            + (tokens_out as f64 / 1_000_000.0) * p.output_per_1m_usd;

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
            "systemInstruction": { "parts": [{ "text": system_instruction }] },
            "contents": [{ "role": "user", "parts": [{ "text": user_prompt }] }],
            "generationConfig": { "temperature": 0.2 }
        });
        let resp = self
            .client
            .post(self.endpoint(model))
            .bearer_auth(&self.access_token)
            .json(&payload)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(CoreError::Auth(format!(
                "Vertex AI hiba: HTTP {}",
                resp.status().as_u16()
            )));
        }
        let val: Value = resp.json().await?;
        let content = val["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let tokens_in = val["usageMetadata"]["promptTokenCount"].as_u64().unwrap_or(0);
        let tokens_out = val["usageMetadata"]["candidatesTokenCount"]
            .as_u64()
            .unwrap_or(0);
        Ok(AiTextResult {
            content,
            tokens_in,
            tokens_out,
            cost_usd: 0.0,
        })
    }
}
