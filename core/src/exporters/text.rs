use crate::exporters::format_mm_ss;
use crate::models::{JobDetails, Segment};

fn seg_text(seg: &Segment, use_clean: bool) -> &str {
    if use_clean {
        seg.clean_text.as_deref().unwrap_or(&seg.text)
    } else {
        &seg.text
    }
}

pub fn render_txt(details: &JobDetails, use_clean: bool) -> String {
    let mut out = String::new();
    for seg in &details.segments {
        let ts = format_mm_ss(seg.start_ms);
        let sp = seg.speaker_label.as_deref().unwrap_or("Beszélő");
        out.push_str(&format!("[{ts}] {sp}: {}\n", seg_text(seg, use_clean)));
    }
    out
}

pub fn render_plain_no_timestamps(details: &JobDetails, use_clean: bool) -> String {
    details
        .segments
        .iter()
        .map(|s| seg_text(s, use_clean))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Obsidian-compatible Markdown with YAML frontmatter, optional AI summary, and speaker paragraphs.
pub fn render_markdown(details: &JobDetails, use_clean: bool) -> String {
    let tags_yaml = if details.job.tags.is_empty() {
        "  - atirat".to_string()
    } else {
        details
            .job
            .tags
            .iter()
            .map(|t| format!("  - {t}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let mut out = format!(
        "---\ntitle: \"{}\"\ndate: {}\nduration: \"{}\"\nmodel: {}\nmode: {}\ncost_usd: {:.4}\ntags:\n{}\n---\n\n# {}\n\n",
        details.job.title.replace('"', "'"),
        details.job.created_at.format("%Y-%m-%d"),
        format_mm_ss(details.job.duration_ms),
        details.job.model,
        details.job.mode.as_str(),
        details.job.cost_usd_actual,
        tags_yaml,
        details.job.title
    );

    if let Some(summary) = details.ai_outputs.first() {
        out.push_str(&format!("## {}\n\n{}\n\n---\n\n", summary.title, summary.content_md));
    }

    out.push_str("## Átirat\n\n");
    for seg in &details.segments {
        let ts = format_mm_ss(seg.start_ms);
        let sp = seg.speaker_label.as_deref().unwrap_or("Beszélő");
        let star = if seg.bookmarked { " ★" } else { "" };
        out.push_str(&format!(
            "**[{ts}] {sp}**{star}: {}\n\n",
            seg_text(seg, use_clean)
        ));
    }
    out
}
