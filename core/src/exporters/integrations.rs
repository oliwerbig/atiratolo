use crate::error::{CoreError, Result};
use crate::exporters::text::render_markdown;
use crate::models::JobDetails;
use reqwest::Client;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Saves an Obsidian-ready Markdown note directly into the user's Obsidian Vault folder.
pub fn export_to_obsidian_vault(
    details: &JobDetails,
    vault_dir: &Path,
    use_clean: bool,
) -> Result<PathBuf> {
    if !vault_dir.exists() {
        return Err(CoreError::NotFound(format!(
            "Obsidian vault mappa nem található: {}",
            vault_dir.display()
        )));
    }
    let safe_title: String = details
        .job
        .title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let date_prefix = details.job.created_at.format("%Y-%m-%d");
    let dest = vault_dir.join(format!("{date_prefix} - {}.md", safe_title.trim()));
    std::fs::write(&dest, render_markdown(details, use_clean))?;
    Ok(dest)
}

/// Exports the transcript as a new page in Notion via the official Notion REST API.
pub async fn export_to_notion(
    details: &JobDetails,
    notion_token: &str,
    parent_page_id: &str,
    use_clean: bool,
) -> Result<String> {
    let client = Client::new();
    let md = render_markdown(details, use_clean);
    let paragraphs: Vec<serde_json::Value> = md
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(95) // Notion API max 100 blocks per create request
        .map(|line| {
            let truncated: String = line.chars().take(1900).collect();
            json!({
                "object": "block",
                "type": "paragraph",
                "paragraph": {
                    "rich_text": [{ "type": "text", "text": { "content": truncated } }]
                }
            })
        })
        .collect();

    let resp = client
        .post("https://api.notion.com/v1/pages")
        .bearer_auth(notion_token)
        .header("Notion-Version", "2022-06-28")
        .json(&json!({
            "parent": { "page_id": parent_page_id },
            "properties": {
                "title": {
                    "title": [{ "text": { "content": details.job.title } }]
                }
            },
            "children": paragraphs
        }))
        .send()
        .await?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::ExternalTool(format!("Notion export hiba: {body}")));
    }
    let body: serde_json::Value = resp.json().await?;
    Ok(body["url"].as_str().unwrap_or("").to_string())
}

/// Sends a completion webhook (JSON payload) to an external automation endpoint (Zapier, n8n, custom script).
pub async fn send_webhook(webhook_url: &str, details: &JobDetails) -> Result<()> {
    let client = Client::new();
    let resp = client
        .post(webhook_url)
        .json(&json!({
            "event": "transcription.completed",
            "job_id": details.job.id,
            "title": details.job.title,
            "duration_ms": details.job.duration_ms,
            "cost_usd": details.job.cost_usd_actual,
            "segments_count": details.segments.len(),
            "markdown": render_markdown(details, false)
        }))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(CoreError::ExternalTool(format!(
            "Webhook hiba: HTTP {}",
            resp.status().as_u16()
        )));
    }
    Ok(())
}
