pub mod docx;
pub mod integrations;
pub mod pdf;
pub mod subtitles;
pub mod text;

use crate::error::{CoreError, Result};
use crate::models::JobDetails;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Txt,
    Md,
    Srt,
    Vtt,
    DualSrt,
    DualVtt,
    Json,
    Docx,
    Pdf,
}

impl ExportFormat {
    pub fn from_str_lossy(s: &str) -> Result<Self> {
        match s.to_lowercase().as_str() {
            "txt" => Ok(Self::Txt),
            "md" | "markdown" => Ok(Self::Md),
            "srt" => Ok(Self::Srt),
            "vtt" => Ok(Self::Vtt),
            "dual_srt" | "dual-srt" => Ok(Self::DualSrt),
            "dual_vtt" | "dual-vtt" => Ok(Self::DualVtt),
            "json" => Ok(Self::Json),
            "docx" => Ok(Self::Docx),
            "pdf" => Ok(Self::Pdf),
            _ => Err(CoreError::InvalidInput(format!(
                "Ismeretlen export formátum: {s}"
            ))),
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Md => "md",
            Self::Srt | Self::DualSrt => "srt",
            Self::Vtt | Self::DualVtt => "vtt",
            Self::Json => "json",
            Self::Docx => "docx",
            Self::Pdf => "pdf",
        }
    }
}

pub fn export_to_file(
    details: &JobDetails,
    format: ExportFormat,
    dest: &Path,
    use_clean_text: bool,
) -> Result<()> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    match format {
        ExportFormat::Txt => {
            std::fs::write(dest, text::render_txt(details, use_clean_text))?;
        }
        ExportFormat::Md => {
            std::fs::write(dest, text::render_markdown(details, use_clean_text))?;
        }
        ExportFormat::Srt => {
            std::fs::write(dest, subtitles::render_srt(details, use_clean_text, false))?;
        }
        ExportFormat::Vtt => {
            std::fs::write(dest, subtitles::render_vtt(details, use_clean_text, false))?;
        }
        ExportFormat::DualSrt => {
            std::fs::write(dest, subtitles::render_srt(details, use_clean_text, true))?;
        }
        ExportFormat::DualVtt => {
            std::fs::write(dest, subtitles::render_vtt(details, use_clean_text, true))?;
        }
        ExportFormat::Json => {
            let s = serde_json::to_string_pretty(details)?;
            std::fs::write(dest, s)?;
        }
        ExportFormat::Docx => {
            let bytes = docx::build_docx_bytes(details, use_clean_text)?;
            std::fs::write(dest, bytes)?;
        }
        ExportFormat::Pdf => {
            let bytes = pdf::build_pdf_bytes(details, use_clean_text);
            std::fs::write(dest, bytes)?;
        }
    }
    Ok(())
}

pub fn format_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hrs = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hrs > 0 {
        format!("{hrs:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}
