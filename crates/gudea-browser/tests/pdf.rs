//! Tests for `gudea-browser`'s PDF text extraction (`src/pdf.rs`) and the
//! `gudea pdf` command.
//!
//! Every fixture is built from scratch in memory: a PDF header, indirect
//! objects, a classic cross-reference table and a trailer. No fixture files
//! are checked in; the only files written are CLI scratch files under
//! [`std::env::temp_dir`], removed before the test ends.

use std::path::PathBuf;

use gudea_browser::{extract_pdf_text, pdf_text, run_with_io, Command, PdfError};

// ---------------------------------------------------------------------------
// fixture builders
// ---------------------------------------------------------------------------

/// Builds the indirect objects for a document with one page per content
/// string: `1` catalog, `2` pages, then `(page, content)` pairs.
fn build_objects(pages: &[&str]) -> Vec<String> {
    let mut kids = String::new();
    for index in 0..pages.len() {
        kids.push_str(&format!("{} 0 R ", 3 + 2 * index));
    }
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.trim_end(),
            pages.len()
        ),
    ];
    for (index, content) in pages.iter().enumerate() {
        let content_number = 4 + 2 * index;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 \
             /BaseFont /Helvetica >> >> >> /Contents {content_number} 0 R >>"
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            content.len(),
            content
        ));
    }
    objects
}

/// Serializes objects into a complete PDF with a classic `xref` table,
/// optionally preceded by junk bytes. Offsets are measured from the start of
/// the file, so a prefixed document stays internally consistent.
fn assemble_prefixed(prefix: &[u8], objects: &[String], trailer: &str) -> Vec<u8> {
    let mut out = prefix.to_vec();
    // `%` + four high bytes is the conventional binary-marker comment.
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body.as_bytes());
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref_offset = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in &offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n{trailer}\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );
    out
}

/// Serializes objects into a complete PDF with a classic `xref` table.
fn assemble(objects: &[String], trailer: &str) -> Vec<u8> {
    assemble_prefixed(&[], objects, trailer)
}

/// Builds a complete document, appending `trailer_extra` to the trailer.
fn build_pdf(pages: &[&str], trailer_extra: &str) -> Vec<u8> {
    let objects = build_objects(pages);
    let size = objects.len() + 1;
    let trailer = format!("<< /Size {size} /Root 1 0 R {trailer_extra}>>");
    assemble(&objects, &trailer)
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Rewrites one object's cross-reference offset to `0` (a deliberately wrong
/// offset that points at the file header).
fn corrupt_object_offset(pdf: &mut [u8], object: usize) {
    let marker = b"\nxref\n";
    let xref = find_subsequence(pdf, marker).expect("fixture has an xref table");
    let mut pos = xref + marker.len();
    while pdf.get(pos).copied() != Some(b'\n') {
        pos += 1;
    }
    pos += 1; // first (free) entry line
    pos += 20;
    pos += (object - 1) * 20;
    for index in 0..10 {
        if let Some(byte) = pdf.get_mut(pos + index) {
            *byte = b'0';
        }
    }
}

/// A unique scratch path under the platform temp directory.
fn temp_path(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "gudea-pdf-{}-{name}-{nanos}.pdf",
        std::process::id()
    ))
}

// ---------------------------------------------------------------------------
// happy paths
// ---------------------------------------------------------------------------

#[test]
fn minimal_one_page_pdf_extracts_text() {
    let pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td (Hello GUDEA) Tj ET"], "");
    let document = extract_pdf_text(&pdf).expect("minimal PDF parses");

    assert_eq!(document.version, "1.4");
    assert_eq!(document.page_count(), 1);

    let page = &document.pages()[0];
    assert_eq!(page.runs.len(), 1);
    let run = &page.runs[0];
    assert_eq!(run.page_index, 0);
    assert_eq!(run.text, "Hello GUDEA");
    assert!((run.x - 72.0).abs() < 1e-9, "x: {}", run.x);
    assert!((run.y - 720.0).abs() < 1e-9, "y: {}", run.y);
    assert_eq!(page.width, Some(612.0));
    assert_eq!(page.height, Some(792.0));
    assert_eq!(page.fonts, vec!["F1".to_string()]);

    assert_eq!(pdf_text(&pdf).expect("text"), "Hello GUDEA\n");
}

#[test]
fn two_pages_keep_document_order_and_are_separated_by_a_blank_line() {
    let pdf = build_pdf(
        &[
            "BT /F1 12 Tf 72 720 Td (First) Tj ET",
            "BT /F1 12 Tf 72 720 Td (Second) Tj ET",
        ],
        "",
    );
    let document = extract_pdf_text(&pdf).expect("two-page PDF parses");
    assert_eq!(document.page_count(), 2);
    assert_eq!(document.pages()[0].runs[0].text, "First");
    assert_eq!(document.pages()[0].runs[0].page_index, 0);
    assert_eq!(document.pages()[1].runs[0].text, "Second");
    assert_eq!(document.pages()[1].runs[0].page_index, 1);
    assert_eq!(pdf_text(&pdf).expect("text"), "First\n\nSecond\n");
}

#[test]
fn tj_array_concatenates_strings_and_ignores_kerning_numbers() {
    let pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td [ (He) -120 (llo) ] TJ ET"], "");
    let document = extract_pdf_text(&pdf).expect("TJ PDF parses");
    let page = &document.pages()[0];
    assert_eq!(page.runs.len(), 1);
    assert_eq!(page.runs[0].text, "Hello");
    assert_eq!(pdf_text(&pdf).expect("text"), "Hello\n");
}

#[test]
fn escaped_literals_hex_strings_and_latin1_decode() {
    let pdf = build_pdf(
        &["BT /F1 12 Tf 72 720 Td (a \\(b\\) c) Tj ET \
             BT /F1 12 Tf 72 700 Td <4761646561> Tj ET \
             BT /F1 12 Tf 72 680 Td (caf\\351) Tj ET"],
        "",
    );
    let document = extract_pdf_text(&pdf).expect("escape PDF parses");
    let texts: Vec<&str> = document.pages()[0]
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(texts, vec!["a (b) c", "Gadea", "café"]);
    assert_eq!(pdf_text(&pdf).expect("text"), "a (b) c\nGadea\ncafé\n");
}

#[test]
fn quote_operators_move_to_the_next_line_and_show_text() {
    let pdf = build_pdf(
        &["BT /F1 12 Tf 14 TL 72 720 Td (first) Tj (second) ' 1 2 (third) \" ET"],
        "",
    );
    let document = extract_pdf_text(&pdf).expect("\" and ' PDF parses");
    let runs = &document.pages()[0].runs;
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].text, "first");
    assert!((runs[0].y - 720.0).abs() < 1e-9);
    assert_eq!(runs[1].text, "second");
    assert!((runs[1].y - 706.0).abs() < 1e-9);
    assert_eq!(runs[2].text, "third");
    assert!((runs[2].y - 692.0).abs() < 1e-9);
    assert_eq!(pdf_text(&pdf).expect("text"), "first\nsecond\nthird\n");
}

#[test]
fn text_layout_sorts_by_descending_y_then_ascending_x() {
    let pdf = build_pdf(
        &["BT /F1 12 Tf 72 700 Td (lower) Tj ET \
           BT /F1 12 Tf 200 720 Td (right) Tj ET \
           BT /F1 12 Tf 72 720 Td (upper) Tj ET"],
        "",
    );
    let document = extract_pdf_text(&pdf).expect("three-run PDF parses");
    assert_eq!(document.pages()[0].runs.len(), 3);
    assert_eq!(pdf_text(&pdf).expect("text"), "upper right\nlower\n");
}

#[test]
fn indirect_stream_length_is_resolved() {
    let content = "BT /F1 12 Tf 72 720 Td (Indirect) Tj ET";
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_string(),
        format!("<< /Length 5 0 R >>\nstream\n{content}\nendstream"),
        content.len().to_string(),
    ];
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} /Root 1 0 R >>"));
    let document = extract_pdf_text(&pdf).expect("indirect /Length PDF parses");
    assert_eq!(document.pages()[0].runs[0].text, "Indirect");
}

#[test]
fn content_stream_arrays_concatenate_in_order() {
    let first = "BT /F1 12 Tf 72 720 Td (First) Tj ET";
    let second = "BT /F1 12 Tf 72 700 Td (Second) Tj ET";
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
         /Contents [4 0 R 5 0 R] >>"
            .to_string(),
        format!("<< /Length {} >>\nstream\n{first}\nendstream", first.len()),
        format!(
            "<< /Length {} >>\nstream\n{second}\nendstream",
            second.len()
        ),
    ];
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} /Root 1 0 R >>"));
    let document = extract_pdf_text(&pdf).expect("content array PDF parses");
    assert_eq!(document.pages()[0].runs.len(), 2);
    assert_eq!(pdf_text(&pdf).expect("text"), "First\nSecond\n");
}

#[test]
fn empty_page_tree_yields_zero_pages() {
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [] /Count 0 >>".to_string(),
    ];
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} /Root 1 0 R >>"));
    let document = extract_pdf_text(&pdf).expect("empty tree parses");
    assert_eq!(document.page_count(), 0);
    assert_eq!(document.text(), "");
}

// ---------------------------------------------------------------------------
// typed errors (never panics)
// ---------------------------------------------------------------------------

#[test]
fn not_a_pdf_is_a_typed_error() {
    assert_eq!(extract_pdf_text(b"hello world"), Err(PdfError::NotPdf));
    assert_eq!(extract_pdf_text(b""), Err(PdfError::NotPdf));
    // `%PDF-` past the 1024-byte header window is not accepted.
    let mut late = vec![b'x'; 2048];
    late.extend_from_slice(b"%PDF-1.4\n");
    assert_eq!(extract_pdf_text(&late), Err(PdfError::NotPdf));
}

#[test]
fn leading_junk_before_the_header_is_tolerated() {
    let objects = build_objects(&["BT /F1 12 Tf 72 720 Td (Junk) Tj ET"]);
    let size = objects.len() + 1;
    let pdf = assemble_prefixed(
        b"leading junk before the header\n",
        &objects,
        &format!("<< /Size {size} /Root 1 0 R >>"),
    );
    let document = extract_pdf_text(&pdf).expect("leading junk is tolerated");
    assert_eq!(document.version, "1.4");
    assert_eq!(pdf_text(&pdf).expect("text"), "Junk\n");
}

#[test]
fn damaged_cross_reference_is_a_typed_error() {
    let pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td (Hello) Tj ET"], "");

    // A `startxref` offset past the end of the file.
    let mut bad_offset = pdf.clone();
    let startxref =
        find_subsequence(&bad_offset, b"startxref\n").expect("startxref") + b"startxref\n".len();
    if let Some(digits) = bad_offset.get_mut(startxref..startxref + 6) {
        for byte in digits {
            *byte = b'9';
        }
    }
    assert!(
        matches!(
            extract_pdf_text(&bad_offset),
            Err(PdfError::BadStartXref { .. })
        ),
        "got {:?}",
        extract_pdf_text(&bad_offset)
    );

    // A subsection count larger than the real number of entries: after the
    // real entries the trailer text is consumed as entry data and rejected.
    let mut bad_count = pdf.clone();
    let subsection = find_subsequence(&bad_count, b"xref\n0 ").expect("subsection");
    if let Some(digit) = bad_count.get_mut(subsection + b"xref\n0 ".len()) {
        *digit = b'9';
    }
    assert!(
        matches!(
            extract_pdf_text(&bad_count),
            Err(PdfError::MalformedXref { .. })
        ),
        "got {:?}",
        extract_pdf_text(&bad_count)
    );

    // A trailer keyword that cannot be found after the entries.
    let mut no_trailer = pdf.clone();
    let trailer = find_subsequence(&no_trailer, b"trailer").expect("trailer");
    no_trailer[trailer] = b'X';
    assert!(
        matches!(
            extract_pdf_text(&no_trailer),
            Err(PdfError::MalformedXref { .. })
        ),
        "got {:?}",
        extract_pdf_text(&no_trailer)
    );

    // Cut before `startxref` at all.
    let startxref = find_subsequence(&pdf, b"startxref").expect("startxref");
    let no_startxref = pdf.get(..startxref).expect("prefix");
    assert_eq!(
        extract_pdf_text(no_startxref),
        Err(PdfError::MissingStartXref)
    );

    // Truncation inside the xref entries removes the trailing `startxref`
    // too, so the tail is unreadable.
    let xref = find_subsequence(&pdf, b"\nxref\n").expect("xref");
    let truncated = pdf.get(..xref + 20).expect("prefix");
    assert_eq!(extract_pdf_text(truncated), Err(PdfError::MissingStartXref));
}

#[test]
fn missing_root_is_a_typed_error() {
    let objects = build_objects(&["BT /F1 12 Tf 72 720 Td (Hello) Tj ET"]);
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} >>"));
    assert_eq!(extract_pdf_text(&pdf), Err(PdfError::MissingRoot));
}

#[test]
fn encrypted_documents_are_rejected() {
    let pdf = build_pdf(
        &["BT /F1 12 Tf 72 720 Td (Hello) Tj ET"],
        "/Encrypt << /Filter /Standard /V 1 /R 2 >> ",
    );
    assert_eq!(extract_pdf_text(&pdf), Err(PdfError::Encrypted));
}

#[test]
fn bad_object_offset_is_a_typed_error() {
    let mut pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td (Hello) Tj ET"], "");
    corrupt_object_offset(&mut pdf, 3);
    assert!(
        matches!(
            extract_pdf_text(&pdf),
            Err(PdfError::BadObjectOffset { object: 3, .. })
        ),
        "got {:?}",
        extract_pdf_text(&pdf)
    );
}

#[test]
fn cross_reference_streams_are_unsupported() {
    let pdf = b"%PDF-1.5\n1 0 obj\n<< /Type /XRef /Size 2 /Root 1 0 R /Length 0 >>\nstream\n\nendstream\nendobj\nstartxref\n9\n%%EOF\n";
    assert_eq!(extract_pdf_text(pdf), Err(PdfError::UnsupportedXrefStream));
}

#[test]
fn incremental_updates_are_unsupported() {
    let pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td (Hello) Tj ET"], "/Prev 12345 ");
    assert_eq!(
        extract_pdf_text(&pdf),
        Err(PdfError::UnsupportedIncrementalUpdate)
    );
}

#[test]
fn compressed_content_streams_are_unsupported() {
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_string(),
        "<< /Length 5 /Filter /FlateDecode >>\nstream\nhello\nendstream".to_string(),
    ];
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} /Root 1 0 R >>"));
    assert_eq!(
        extract_pdf_text(&pdf),
        Err(PdfError::UnsupportedFilter {
            filter: "FlateDecode".to_string()
        })
    );
}

#[test]
fn too_many_pages_is_a_typed_error() {
    let contents: Vec<String> = (0..513)
        .map(|index| format!("BT /F1 12 Tf 72 720 Td (page {index}) Tj ET"))
        .collect();
    let pages: Vec<&str> = contents.iter().map(String::as_str).collect();
    let pdf = build_pdf(&pages, "");
    assert_eq!(
        extract_pdf_text(&pdf),
        Err(PdfError::TooManyPages { limit: 512 })
    );
}

#[test]
fn page_tree_cycle_is_a_typed_error() {
    // Object 3 is a /Pages node whose only kid is itself.
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
    ];
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} /Root 1 0 R >>"));
    assert_eq!(extract_pdf_text(&pdf), Err(PdfError::PageTreeCycle));
}

#[test]
fn unknown_page_node_type_is_a_typed_error() {
    let objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Weird /Parent 2 0 R >>".to_string(),
    ];
    let size = objects.len() + 1;
    let pdf = assemble(&objects, &format!("<< /Size {size} /Root 1 0 R >>"));
    assert!(
        matches!(
            extract_pdf_text(&pdf),
            Err(PdfError::UnsupportedPageNode { .. })
        ),
        "got {:?}",
        extract_pdf_text(&pdf)
    );
}

#[test]
fn truncated_prefixes_and_mutations_never_panic() {
    let pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td (Hello GUDEA) Tj ET"], "");
    for cut in 0..=pdf.len() {
        if let Some(prefix) = pdf.get(..cut) {
            let _ = extract_pdf_text(prefix);
        }
    }
    for index in 0..pdf.len() {
        for replacement in [0x00u8, b'(', b'<', b'/', b'9'] {
            let mut mutated = pdf.clone();
            if let Some(byte) = mutated.get_mut(index) {
                *byte = replacement;
            }
            let _ = extract_pdf_text(&mutated);
        }
    }
}

// ---------------------------------------------------------------------------
// CLI (`gudea pdf`)
// ---------------------------------------------------------------------------

#[test]
fn cli_pdf_prints_text_and_page_count() {
    let pdf = build_pdf(&["BT /F1 12 Tf 72 720 Td (Hello GUDEA) Tj ET"], "");
    let path = temp_path("ok");
    std::fs::write(&path, &pdf).expect("write scratch PDF");

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_with_io(&Command::Pdf { path: path.clone() }, &mut out, &mut err);
    let _ = std::fs::remove_file(&path);

    assert_eq!(code, 0);
    assert_eq!(
        String::from_utf8(out).expect("utf8 stdout"),
        "Hello GUDEA\n"
    );
    let stderr = String::from_utf8(err).expect("utf8 stderr");
    assert!(stderr.contains("1 page"), "stderr: {stderr}");
    assert!(stderr.starts_with("gudea pdf: "), "stderr: {stderr}");
}

#[test]
fn cli_pdf_reports_typed_errors_on_stderr_with_exit_2() {
    let path = temp_path("bad");
    std::fs::write(&path, b"this is not a PDF").expect("write scratch file");

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_with_io(&Command::Pdf { path: path.clone() }, &mut out, &mut err);
    let _ = std::fs::remove_file(&path);

    assert_eq!(code, 2);
    assert!(
        out.is_empty(),
        "stdout: {:?}",
        String::from_utf8_lossy(&out)
    );
    let stderr = String::from_utf8(err).expect("utf8 stderr");
    assert!(stderr.contains("not a PDF file"), "stderr: {stderr}");
    assert!(stderr.starts_with("gudea pdf: "), "stderr: {stderr}");
}

#[test]
fn cli_pdf_reports_unreadable_files_with_exit_1() {
    let path = temp_path("missing");
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_with_io(&Command::Pdf { path: path.clone() }, &mut out, &mut err);

    assert_eq!(code, 1);
    assert!(out.is_empty());
    let stderr = String::from_utf8(err).expect("utf8 stderr");
    assert!(stderr.contains("cannot read"), "stderr: {stderr}");
}
