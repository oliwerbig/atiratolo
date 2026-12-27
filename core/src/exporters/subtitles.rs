use crate::models::{JobDetails, Segment};

fn format_srt_time(ms: u64) -> String {
    let hrs = ms / 3_600_000;
    let mins = (ms % 3_600_000) / 60_000;
    let secs = (ms % 60_000) / 1000;
    let millis = ms % 1000;
    format!("{hrs:02}:{mins:02}:{secs:02},{millis:03}")
}

fn format_vtt_time(ms: u64) -> String {
    let hrs = ms / 3_600_000;
    let mins = (ms % 3_600_000) / 60_000;
    let secs = (ms % 60_000) / 1000;
    let millis = ms % 1000;
    format!("{hrs:02}:{mins:02}:{secs:02}.{millis:03}")
}

fn seg_line(seg: &Segment, use_clean: bool, dual: bool) -> String {
    let primary = if use_clean {
        seg.clean_text.as_deref().unwrap_or(&seg.text)
    } else {
        &seg.text
    };
    if dual {
        if let Some(tr) = &seg.translated_text {
            return format!("{primary}\n{tr}");
        }
    }
    primary.to_string()
}

pub fn render_srt(details: &JobDetails, use_clean: bool, dual: bool) -> String {
    let mut out = String::new();
    for (i, seg) in details.segments.iter().enumerate() {
        let start = format_srt_time(seg.start_ms);
        let end = format_srt_time(seg.end_ms.max(seg.start_ms + 500));
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            start,
            end,
            seg_line(seg, use_clean, dual)
        ));
    }
    out
}

pub fn render_vtt(details: &JobDetails, use_clean: bool, dual: bool) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for seg in &details.segments {
        let start = format_vtt_time(seg.start_ms);
        let end = format_vtt_time(seg.end_ms.max(seg.start_ms + 500));
        let speaker_prefix = seg
            .speaker_label
            .as_deref()
            .map(|s| format!("<v {s}>"))
            .unwrap_or_default();
        out.push_str(&format!(
            "{start} --> {end}\n{speaker_prefix}{}\n\n",
            seg_line(seg, use_clean, dual)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Job, JobOptions, JobStatus, ProcessingMode};
    use chrono::Utc;

    #[test]
    fn srt_and_vtt_format_correctly() {
        let details = JobDetails {
            job: Job {
                id: "j1".into(),
                title: "Teszt".into(),
                source_path: "a.mp3".into(),
                proxy_path: None,
                fingerprint: "f".into(),
                duration_ms: 10_000,
                mode: ProcessingMode::Standard,
                status: JobStatus::Done,
                lang_hint: Some("hu".into()),
                model: "gemini-2.5-flash".into(),
                options: JobOptions::default(),
                cost_usd_est: 0.0,
                cost_usd_actual: 0.0,
                incognito: false,
                tags: vec![],
                project_name: None,
                waveform_peaks: vec![],
                created_at: Utc::now(),
                updated_at: Utc::now(),
                error: None,
            },
            chunks: vec![],
            speakers: vec![],
            segments: vec![Segment {
                id: "s1".into(),
                job_id: "j1".into(),
                chunk_id: None,
                start_ms: 1500,
                end_ms: 4250,
                speaker_id: None,
                speaker_label: Some("Anna".into()),
                text: "Szia világ!".into(),
                clean_text: None,
                translated_text: Some("Hello world!".into()),
                edited: false,
                suspect: false,
                bookmarked: false,
            }],
            ai_outputs: vec![],
        };

        let srt = render_srt(&details, false, true);
        assert!(srt.contains("00:00:01,500 --> 00:00:04,250"));
        assert!(srt.contains("Szia világ!\nHello world!"));

        let vtt = render_vtt(&details, false, false);
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.500 --> 00:00:04.250"));
    }
}
