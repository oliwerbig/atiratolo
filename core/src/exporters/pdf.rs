use crate::exporters::format_mm_ss;
use crate::models::JobDetails;

fn pdf_escape_latin1(s: &str) -> String {
    // Basic WinAnsi/Latin-1 safe escaping for standalone zero-dependency PDF 1.4
    let mut out = String::new();
    for ch in s.chars() {
        let mapped = match ch {
            'ő' => 'ö',
            'Ő' => 'Ö',
            'ű' => 'ü',
            'Ű' => 'Ü',
            '(' => {
                out.push_str("\\(");
                continue;
            }
            ')' => {
                out.push_str("\\)");
                continue;
            }
            '\\' => {
                out.push_str("\\\\");
                continue;
            }
            c if (c as u32) <= 255 => c,
            _ => ' ',
        };
        out.push(mapped);
    }
    out
}

fn wrap_lines(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.len() + word.len() + 1 > max_chars && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Builds a clean, multi-page PDF 1.4 document with title, summary, and timestamped transcript.
pub fn build_pdf_bytes(details: &JobDetails, use_clean: bool) -> Vec<u8> {
    let mut all_lines: Vec<String> = Vec::new();
    all_lines.push(details.job.title.clone());
    all_lines.push(format!(
        "Idotartam: {} | Modell: {} | Datum: {}",
        format_mm_ss(details.job.duration_ms),
        details.job.model,
        details.job.created_at.format("%Y-%m-%d")
    ));
    all_lines.push(String::new());

    if let Some(ai) = details.ai_outputs.first() {
        all_lines.push(ai.title.clone());
        for l in ai.content_md.lines() {
            all_lines.extend(wrap_lines(l, 88));
        }
        all_lines.push(String::new());
    }

    for seg in &details.segments {
        let ts = format_mm_ss(seg.start_ms);
        let sp = seg.speaker_label.as_deref().unwrap_or("Beszelo");
        let txt = if use_clean {
            seg.clean_text.as_deref().unwrap_or(&seg.text)
        } else {
            &seg.text
        };
        all_lines.extend(wrap_lines(&format!("[{ts}] {sp}: {txt}"), 88));
    }

    let lines_per_page = 48usize;
    let page_chunks: Vec<&[String]> = all_lines.chunks(lines_per_page).collect();
    let page_count = page_chunks.len().max(1);

    let mut pdf = Vec::<u8>::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets: Vec<usize> = vec![0];

    let mut push_obj = |pdf: &mut Vec<u8>, id: usize, body: &str| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    };

    // 1: Catalog, 2: Pages, 3: Font
    push_obj(&mut pdf, 1, "<< /Type /Catalog /Pages 2 0 R >>");
    let kids: String = (0..page_count)
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    push_obj(
        &mut pdf,
        2,
        &format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>"),
    );
    push_obj(
        &mut pdf,
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );

    for (i, chunk) in page_chunks.iter().enumerate() {
        let page_id = 4 + i * 2;
        let content_id = page_id + 1;
        push_obj(
            &mut pdf,
            page_id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R >>"
            ),
        );

        let mut stream = String::from("BT\n/F1 10 Tf\n14 TL\n45 790 Td\n");
        for (li, line) in chunk.iter().enumerate() {
            let escaped = pdf_escape_latin1(line);
            if li == 0 {
                stream.push_str(&format!("({escaped}) Tj\n"));
            } else {
                stream.push_str(&format!("T* ({escaped}) Tj\n"));
            }
        }
        stream.push_str("ET\n");
        let stream_bytes = stream.as_bytes();
        push_obj(
            &mut pdf,
            content_id,
            &format!(
                "<< /Length {} >>\nstream\n{}endstream",
                stream_bytes.len(),
                stream
            ),
        );
    }

    let xref_pos = pdf.len();
    let total_objs = offsets.len();
    pdf.extend_from_slice(format!("xref\n0 {total_objs}\n0000000000 65535 f \n").as_bytes());
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size {total_objs} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n")
            .as_bytes(),
    );
    pdf
}
