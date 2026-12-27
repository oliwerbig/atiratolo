use crate::error::{CoreError, Result};
use crate::exporters::format_mm_ss;
use crate::models::JobDetails;
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Builds a valid OOXML `.docx` archive openable in Microsoft Word, LibreOffice, and Google Docs.
pub fn build_docx_bytes(details: &JobDetails, use_clean: bool) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    let mut body = String::new();
    // Title paragraph
    body.push_str(&format!(
        r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="32"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
        xml_escape(&details.job.title)
    ));
    body.push_str(&format!(
        r#"<w:p><w:r><w:rPr><w:color w:val="666666"/><w:sz w:val="18"/></w:rPr><w:t>Időtartam: {} | Modell: {} | Dátum: {}</w:t></w:r></w:p>"#,
        format_mm_ss(details.job.duration_ms),
        xml_escape(&details.job.model),
        details.job.created_at.format("%Y-%m-%d %H:%M")
    ));

    if let Some(ai) = details.ai_outputs.first() {
        body.push_str(&format!(
            r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="26"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
            xml_escape(&ai.title)
        ));
        for line in ai.content_md.lines() {
            if !line.trim().is_empty() {
                body.push_str(&format!(
                    r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                    xml_escape(line)
                ));
            }
        }
    }

    for seg in &details.segments {
        let ts = format_mm_ss(seg.start_ms);
        let sp = seg.speaker_label.as_deref().unwrap_or("Beszélő");
        let txt = if use_clean {
            seg.clean_text.as_deref().unwrap_or(&seg.text)
        } else {
            &seg.text
        };
        body.push_str(&format!(
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">[{}] {}: </w:t></w:r><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape(&ts),
            xml_escape(sp),
            xml_escape(txt)
        ));
    }

    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>{body}<w:sectPr/></w:body>
</w:document>"#
    );

    zip.start_file("[Content_Types].xml", opts)
        .map_err(|e| CoreError::Audio(e.to_string()))?;
    zip.write_all(content_types.as_bytes())?;

    zip.start_file("_rels/.rels", opts)
        .map_err(|e| CoreError::Audio(e.to_string()))?;
    zip.write_all(rels.as_bytes())?;

    zip.start_file("word/document.xml", opts)
        .map_err(|e| CoreError::Audio(e.to_string()))?;
    zip.write_all(document_xml.as_bytes())?;

    zip.finish().map_err(|e| CoreError::Audio(e.to_string()))?;
    Ok(buf.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Job, JobOptions, JobStatus, ProcessingMode, Segment};
    use chrono::Utc;

    #[test]
    fn docx_is_valid_zip_with_word_document() {
        let details = JobDetails {
            job: Job {
                id: "j1".into(),
                title: "Átirat teszt".into(),
                source_path: "x.mp3".into(),
                proxy_path: None,
                fingerprint: "fp".into(),
                duration_ms: 5000,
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
                start_ms: 0,
                end_ms: 2000,
                speaker_id: None,
                speaker_label: Some("Péter".into()),
                text: "Helló & üdvözlet!".into(),
                clean_text: None,
                translated_text: None,
                edited: false,
                suspect: false,
                bookmarked: false,
            }],
            ai_outputs: vec![],
        };
        let bytes = build_docx_bytes(&details, false).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert!(archive.by_name("word/document.xml").is_ok());
    }
}
