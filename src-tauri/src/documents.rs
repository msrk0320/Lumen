//! Pure-Rust document text extraction for chat attachments and project knowledge files.
//!
//! Supports `.pdf`, `.docx`, `.xlsx`, and `.csv` without external binaries or runtime dependencies,
//! designed to run inside `tokio::task::spawn_blocking`.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::path::Path;

use base64::Engine;
use lopdf::{Dictionary, Document, Object, ObjectId};
use quick_xml::{Reader, XmlVersion};
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesRef, BytesStart, Event};
use zip::ZipArchive;

use crate::model::Attachment;

pub const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;
pub const MAX_DOC_BYTES: u64 = 32 * 1024 * 1024;
const MAX_XML_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

fn doc_kind(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "pdf" => "pdf",
        "docx" => "docx",
        "xlsx" => "xlsx",
        "csv" => "csv",
        _ => return None,
    })
}

/// Reads a single file from disk into an [`Attachment`], extracting text from `.pdf`, `.docx`,
/// `.xlsx`, and `.csv` files in pure Rust.
pub fn read_attachment(path: &Path) -> Result<Attachment, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let meta = std::fs::metadata(path).map_err(|err| format!("{name}: {err}"))?;
    if meta.is_dir() {
        return Err(format!("{name}: folders cannot be attached"));
    }
    let size = meta.len();
    let path_str = Some(path.to_string_lossy().into_owned());
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    if let Some(mime) = image_mime(&ext) {
        if size > MAX_IMAGE_BYTES {
            return Err(format!("{name}: image is larger than 12 MB"));
        }
        let bytes = std::fs::read(path).map_err(|err| format!("{name}: {err}"))?;
        let data_url = format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        return Ok(Attachment {
            name,
            kind: "image".into(),
            data_url: Some(data_url),
            size,
            path: path_str,
            ..Default::default()
        });
    }

    if let Some(kind) = doc_kind(&ext) {
        let limit = if kind == "csv" { MAX_TEXT_BYTES } else { MAX_DOC_BYTES };
        if size > limit {
            let mb = limit / (1024 * 1024);
            return Err(format!("{name}: larger than {mb} MB"));
        }
        let bytes = std::fs::read(path).map_err(|err| format!("{name}: {err}"))?;
        let text = extract_document(&name, kind, &bytes)?;
        if text.len() as u64 > MAX_TEXT_BYTES {
            return Err(format!(
                "{name}: extracted text is larger than 2 MB (too big for the model's context)"
            ));
        }
        return Ok(Attachment {
            name,
            kind: "text".into(),
            text: Some(text),
            size,
            path: path_str,
            ..Default::default()
        });
    }

    if size > MAX_TEXT_BYTES {
        return Err(format!(
            "{name}: larger than 2 MB (too big for the model's context)"
        ));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("{name}: {err}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{name}: not a text file"))?;
    if text.contains('\0') {
        return Err(format!("{name}: not a text file"));
    }
    Ok(Attachment {
        name,
        kind: "text".into(),
        text: Some(text),
        size,
        path: path_str,
        ..Default::default()
    })
}

/// Extracts clean text/Markdown from a document buffer for `"pdf"`, `"docx"`, `"xlsx"`, or `"csv"`.
pub fn extract_document(name: &str, kind: &str, bytes: &[u8]) -> Result<String, String> {
    match kind {
        "csv" => extract_csv(name, bytes),
        "docx" => extract_docx(name, bytes),
        "xlsx" => extract_xlsx(name, bytes),
        "pdf" => extract_pdf(name, bytes),
        _ => Err(format!("{name}: unsupported document type")),
    }
}

// ---------- CSV ----------

fn decode_csv_bytes(name: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err(format!("{name}: CSV file is empty"));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let s = std::str::from_utf8(&bytes[3..])
            .map_err(|_| format!("{name}: invalid UTF-8 CSV file"))?;
        if s.contains('\0') {
            return Err(format!("{name}: not a valid CSV text file"));
        }
        return Ok(s.to_owned());
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let body = &bytes[2..];
        if !body.len().is_multiple_of(2) {
            return Err(format!("{name}: truncated UTF-16LE CSV file"));
        }
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        let s = String::from_utf16(&units)
            .map_err(|_| format!("{name}: invalid UTF-16LE CSV file"))?;
        if s.contains('\0') {
            return Err(format!("{name}: not a valid CSV text file"));
        }
        return Ok(s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let body = &bytes[2..];
        if !body.len().is_multiple_of(2) {
            return Err(format!("{name}: truncated UTF-16BE CSV file"));
        }
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_be_bytes)
            .collect();
        let s = String::from_utf16(&units)
            .map_err(|_| format!("{name}: invalid UTF-16BE CSV file"))?;
        if s.contains('\0') {
            return Err(format!("{name}: not a valid CSV text file"));
        }
        return Ok(s);
    }
    if bytes.contains(&0) {
        return Err(format!("{name}: not a valid CSV text file"));
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Ok(s.to_owned());
    }
    // Fallback for Windows-1252 / Latin-1 CSVs exported by Excel.
    Ok(bytes.iter().map(|&b| cp1252_char(b)).collect())
}

fn cp1252_char(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        _ => b as char,
    }
}

fn detect_csv_delimiter(text: &str) -> char {
    let first_line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    let mut in_quotes = false;
    let mut commas = 0usize;
    let mut semis = 0usize;
    let mut tabs = 0usize;
    for ch in first_line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => commas += 1,
            ';' if !in_quotes => semis += 1,
            '\t' if !in_quotes => tabs += 1,
            _ => {}
        }
    }
    if tabs > commas && tabs >= semis {
        '\t'
    } else if semis > commas {
        ';'
    } else {
        ','
    }
}

fn parse_csv_rows(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    let mut at_cell_start = true;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(ch);
            }
            continue;
        }

        if at_cell_start && ch == '"' {
            in_quotes = true;
            at_cell_start = false;
        } else if ch == delim {
            row.push(std::mem::take(&mut cell));
            at_cell_start = true;
        } else if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut cell));
            if row.iter().any(|c| !c.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
            at_cell_start = true;
        } else if ch == '\n' {
            row.push(std::mem::take(&mut cell));
            if row.iter().any(|c| !c.trim().is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
            at_cell_start = true;
        } else {
            cell.push(ch);
            at_cell_start = false;
        }
    }

    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        if row.iter().any(|c| !c.trim().is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn format_markdown_table(rows: &[Vec<String>], out: &mut String) {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return;
    }
    let write_row = |cells: &[String], buf: &mut String| {
        buf.push('|');
        for i in 0..cols {
            let raw = cells.get(i).map(String::as_str).unwrap_or("");
            let cleaned = clean_table_cell(raw);
            buf.push(' ');
            buf.push_str(&cleaned);
            buf.push_str(" |");
        }
        buf.push('\n');
    };
    write_row(&rows[0], out);
    out.push('|');
    for _ in 0..cols {
        out.push_str(" --- |");
    }
    out.push('\n');
    for row in &rows[1..] {
        write_row(row, out);
    }
}

fn clean_table_cell(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_space = false;
    for ch in raw.trim().chars() {
        match ch {
            '|' => {
                out.push_str("\\|");
                last_space = false;
            }
            '\r' | '\n' | '\t' => {
                if !last_space {
                    out.push(' ');
                    last_space = true;
                }
            }
            _ => {
                out.push(ch);
                last_space = false;
            }
        }
    }
    out
}

pub fn extract_csv(name: &str, bytes: &[u8]) -> Result<String, String> {
    let text = decode_csv_bytes(name, bytes)?;
    let delim = detect_csv_delimiter(&text);
    let rows = parse_csv_rows(&text, delim);
    if rows.is_empty() {
        return Err(format!("{name}: CSV file has no rows"));
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = format!("[CSV: {} rows, {} columns]\n\n", rows.len(), cols);
    format_markdown_table(&rows, &mut out);
    Ok(out.trim_end().to_owned())
}

// ---------- Shared ZIP / XML helpers ----------

fn read_zip_text(archive: &mut ZipArchive<Cursor<&[u8]>>, entry_name: &str) -> Result<Option<String>, String> {
    let file = match archive.by_name(entry_name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(err) => return Err(format!("could not open {entry_name}: {err}")),
    };
    let mut limited = file.take(MAX_XML_ENTRY_BYTES);
    let mut buf = String::new();
    limited
        .read_to_string(&mut buf)
        .map_err(|err| format!("could not read {entry_name} as UTF-8 XML: {err}"))?;
    Ok(Some(buf))
}

fn local_name(raw: &str) -> &str {
    raw.rsplit(':').next().unwrap_or(raw)
}

fn attr_val(e: &BytesStart<'_>, target_local: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if local_name(attr.key.as_ref()) == target_local
            && let Ok(val) = attr.normalized_value(XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

fn push_xml_ref(r: &BytesRef<'_>, buf: &mut String) {
    if let Ok(Some(ch)) = r.resolve_char_ref() {
        buf.push(ch);
    } else if let Some(ent) = resolve_xml_entity(r.as_ref()) {
        buf.push_str(ent);
    }
}

// ---------- DOCX ----------

fn heading_prefix(style: &str) -> Option<&'static str> {
    let lower = style.trim().to_ascii_lowercase();
    match lower.as_str() {
        "title" | "heading1" | "heading 1" => Some("# "),
        "subtitle" | "heading2" | "heading 2" => Some("## "),
        "heading3" | "heading 3" => Some("### "),
        "heading4" | "heading 4" => Some("#### "),
        _ => None,
    }
}

fn parse_docx_xml(xml: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut blocks: Vec<String> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut row_cells: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut current_para = String::new();
    let mut para_heading: Option<&'static str> = None;

    let mut skip_depth = 0usize;
    let mut in_text = false;
    let mut table_depth = 0usize;
    let mut cell_depth = 0usize;

    let flush_table = |table_rows: &mut Vec<Vec<String>>, blocks: &mut Vec<String>| {
        if !table_rows.is_empty() {
            let mut table_md = String::new();
            format_markdown_table(table_rows, &mut table_md);
            let trimmed = table_md.trim_end().to_owned();
            if !trimmed.is_empty() {
                blocks.push(trimmed);
            }
            table_rows.clear();
        }
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = local_name(e.name().as_ref()).to_owned();
                match name.as_str() {
                    "instrText" | "delText" | "del" | "moveFrom" | "Fallback" => {
                        skip_depth += 1;
                    }
                    "t" if skip_depth == 0 => {
                        in_text = true;
                    }
                    "p" if skip_depth == 0 => {
                        current_para.clear();
                        para_heading = None;
                    }
                    "tbl" if skip_depth == 0 => {
                        if table_depth == 0 {
                            table_rows.clear();
                        }
                        table_depth += 1;
                    }
                    "tr" if skip_depth == 0 && table_depth == 1 => {
                        row_cells.clear();
                    }
                    "tc" if skip_depth == 0 && table_depth == 1 => {
                        cell_depth += 1;
                        if cell_depth == 1 {
                            current_cell.clear();
                        }
                    }
                    "pStyle" if skip_depth == 0 => {
                        if let Some(val) = attr_val(e, "val") {
                            para_heading = heading_prefix(&val);
                        }
                    }
                    "tab" if skip_depth == 0 => {
                        current_para.push(if cell_depth > 0 { ' ' } else { '\t' });
                    }
                    "br" | "cr" if skip_depth == 0 => {
                        current_para.push(if cell_depth > 0 { ' ' } else { '\n' });
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                if skip_depth == 0 {
                    match local_name(e.name().as_ref()) {
                        "pStyle" => {
                            if let Some(val) = attr_val(e, "val") {
                                para_heading = heading_prefix(&val);
                            }
                        }
                        "tab" => current_para.push(if cell_depth > 0 { ' ' } else { '\t' }),
                        "br" | "cr" => current_para.push(if cell_depth > 0 { ' ' } else { '\n' }),
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(ref e)) if skip_depth == 0 && in_text => {
                current_para.push_str(&e.xml10_content());
            }
            Ok(Event::CData(ref e)) if skip_depth == 0 && in_text => {
                current_para.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(ref r)) if skip_depth == 0 && in_text => {
                push_xml_ref(r, &mut current_para);
            }
            Ok(Event::End(ref e)) => {
                let name = local_name(e.name().as_ref()).to_owned();
                match name.as_str() {
                    "instrText" | "delText" | "del" | "moveFrom" | "Fallback" => {
                        skip_depth = skip_depth.saturating_sub(1);
                    }
                    "t" if skip_depth == 0 => {
                        in_text = false;
                    }
                    "p" if skip_depth == 0 => {
                        let trimmed = current_para.trim();
                        if !trimmed.is_empty() {
                            if cell_depth > 0 {
                                if !current_cell.is_empty() {
                                    current_cell.push(' ');
                                }
                                current_cell.push_str(trimmed);
                            } else if let Some(prefix) = para_heading {
                                blocks.push(format!("{prefix}{trimmed}"));
                            } else {
                                blocks.push(trimmed.to_owned());
                            }
                        }
                        current_para.clear();
                        para_heading = None;
                    }
                    "tc" if skip_depth == 0 && table_depth == 1 => {
                        if cell_depth == 1 {
                            row_cells.push(std::mem::take(&mut current_cell));
                        }
                        cell_depth = cell_depth.saturating_sub(1);
                    }
                    "tr" if skip_depth == 0 && table_depth == 1 => {
                        if row_cells.iter().any(|c| !c.trim().is_empty()) {
                            table_rows.push(std::mem::take(&mut row_cells));
                        } else {
                            row_cells.clear();
                        }
                    }
                    "tbl" if skip_depth == 0 => {
                        if table_depth == 1 {
                            flush_table(&mut table_rows, &mut blocks);
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(format!("invalid XML ({err})")),
            _ => {}
        }
    }

    flush_table(&mut table_rows, &mut blocks);
    Ok(blocks.join("\n\n"))
}

pub fn extract_docx(name: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&OLE2_MAGIC) {
        return Err(format!(
            "{name}: file is encrypted or in legacy binary Word format (.doc); save as an unencrypted .docx file"
        ));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("{name}: not a valid DOCX archive ({err})"))?;
    let xml = read_zip_text(&mut archive, "word/document.xml")
        .map_err(|err| format!("{name}: {err}"))?
        .ok_or_else(|| format!("{name}: missing word/document.xml (not a valid DOCX file)"))?;
    let body = parse_docx_xml(&xml).map_err(|err| format!("{name}: {err}"))?;
    if body.trim().is_empty() {
        return Err(format!("{name}: DOCX document contains no readable text"));
    }
    Ok(body)
}

// ---------- XLSX ----------

fn parse_shared_strings(xml: &str) -> Result<Vec<String>, String> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut phonetic_depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                "rPh" => phonetic_depth += 1,
                "si" if phonetic_depth == 0 => {
                    in_si = true;
                    current.clear();
                }
                "t" if in_si && phonetic_depth == 0 => in_t = true,
                _ => {}
            },
            Ok(Event::Text(ref e)) if in_si && in_t && phonetic_depth == 0 => {
                current.push_str(&e.xml10_content());
            }
            Ok(Event::CData(ref e)) if in_si && in_t && phonetic_depth == 0 => {
                current.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(ref r)) if in_si && in_t && phonetic_depth == 0 => {
                push_xml_ref(r, &mut current);
            }
            Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                "rPh" => phonetic_depth = phonetic_depth.saturating_sub(1),
                "t" => in_t = false,
                "si" if in_si => {
                    out.push(std::mem::take(&mut current));
                    in_si = false;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(err) => return Err(format!("invalid sharedStrings XML ({err})")),
            _ => {}
        }
    }
    Ok(out)
}

fn parse_workbook_rels(xml: &str) -> HashMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = HashMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Empty(ref e) | Event::Start(ref e))
                if local_name(e.name().as_ref()) == "Relationship" =>
            {
                if let (Some(id), Some(target)) = (attr_val(e, "Id"), attr_val(e, "Target")) {
                    let normalized = if let Some(stripped) = target.strip_prefix('/') {
                        stripped.to_owned()
                    } else if target.starts_with("xl/") {
                        target
                    } else {
                        format!("xl/{target}")
                    };
                    map.insert(id, normalized);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn parse_workbook_sheets(xml: &str, rels: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut reader = Reader::from_str(xml);
    let mut sheets = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Empty(ref e) | Event::Start(ref e))
                if local_name(e.name().as_ref()) == "sheet" =>
            {
                let title = attr_val(e, "name").unwrap_or_else(|| "Sheet".into());
                if let Some(rid) = attr_val(e, "id")
                    && let Some(path) = rels.get(&rid)
                {
                    sheets.push((title, path.clone()));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    sheets
}

fn excel_col_index(cell_ref: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut saw_letter = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw_letter = true;
            let upper = b.to_ascii_uppercase();
            col = col.checked_mul(26)?.checked_add((upper - b'A') as usize + 1)?;
        } else {
            break;
        }
    }
    saw_letter.then(|| col - 1)
}

fn parse_worksheet_xml(xml: &str, shared: &[String]) -> Result<Vec<Vec<String>>, String> {
    let mut reader = Reader::from_str(xml);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();

    let mut in_row = false;
    let mut in_cell = false;
    let mut in_v = false;
    let mut in_is = false;
    let mut in_is_t = false;
    let mut cell_type = String::new();
    let mut cell_col: Option<usize> = None;
    let mut val_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => match local_name(e.name().as_ref()) {
                "row" => {
                    in_row = true;
                    current_row.clear();
                }
                "c" if in_row => {
                    in_cell = true;
                    cell_type = attr_val(e, "t").unwrap_or_default();
                    cell_col = attr_val(e, "r").as_deref().and_then(excel_col_index);
                    val_buf.clear();
                }
                "v" if in_cell => {
                    in_v = true;
                    val_buf.clear();
                }
                "is" if in_cell => {
                    in_is = true;
                    val_buf.clear();
                }
                "t" if in_is => {
                    in_is_t = true;
                }
                _ => {}
            },
            Ok(Event::Text(ref e)) if (in_v || in_is_t) => {
                val_buf.push_str(&e.xml10_content());
            }
            Ok(Event::CData(ref e)) if (in_v || in_is_t) => {
                val_buf.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(ref r)) if (in_v || in_is_t) => {
                push_xml_ref(r, &mut val_buf);
            }
            Ok(Event::End(ref e)) => match local_name(e.name().as_ref()) {
                "t" => in_is_t = false,
                "is" => in_is = false,
                "v" => in_v = false,
                "c" if in_cell => {
                    let resolved = match cell_type.as_str() {
                        "s" => val_buf
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|idx| shared.get(idx).cloned())
                            .unwrap_or_default(),
                        "b" => match val_buf.trim() {
                            "1" => "TRUE".to_owned(),
                            "0" => "FALSE".to_owned(),
                            other => other.to_owned(),
                        },
                        _ => std::mem::take(&mut val_buf),
                    };
                    let target_col = cell_col.unwrap_or(current_row.len());
                    if target_col >= current_row.len() {
                        current_row.resize(target_col + 1, String::new());
                    }
                    current_row[target_col] = resolved;
                    in_cell = false;
                }
                "row" if in_row => {
                    while current_row.last().is_some_and(|c| c.trim().is_empty()) {
                        current_row.pop();
                    }
                    if !current_row.is_empty() {
                        rows.push(std::mem::take(&mut current_row));
                    }
                    in_row = false;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(err) => return Err(format!("invalid worksheet XML ({err})")),
            _ => {}
        }
    }
    Ok(rows)
}

pub fn extract_xlsx(name: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&OLE2_MAGIC) {
        return Err(format!(
            "{name}: file is encrypted or in legacy binary Excel format (.xls); save as an unencrypted .xlsx file"
        ));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("{name}: not a valid XLSX archive ({err})"))?;

    let shared = match read_zip_text(&mut archive, "xl/sharedStrings.xml")
        .map_err(|err| format!("{name}: {err}"))?
    {
        Some(xml) => parse_shared_strings(&xml).map_err(|err| format!("{name}: {err}"))?,
        None => Vec::new(),
    };

    let rels = read_zip_text(&mut archive, "xl/_rels/workbook.xml.rels")
        .map_err(|err| format!("{name}: {err}"))?
        .map(|xml| parse_workbook_rels(&xml))
        .unwrap_or_default();

    let mut sheets = read_zip_text(&mut archive, "xl/workbook.xml")
        .map_err(|err| format!("{name}: {err}"))?
        .map(|xml| parse_workbook_sheets(&xml, &rels))
        .unwrap_or_default();

    if sheets.is_empty() {
        let mut fallback: BTreeMap<String, String> = BTreeMap::new();
        for i in 0..archive.len() {
            if let Ok(entry) = archive.by_index(i) {
                let entry_name = entry.name().to_owned();
                if entry_name.starts_with("xl/worksheets/sheet") && entry_name.ends_with(".xml") {
                    let title = entry_name
                        .rsplit('/')
                        .next()
                        .unwrap_or(&entry_name)
                        .trim_end_matches(".xml")
                        .to_owned();
                    fallback.insert(entry_name, title);
                }
            }
        }
        sheets = fallback.into_iter().map(|(path, title)| (title, path)).collect();
    }

    if sheets.is_empty() {
        return Err(format!("{name}: no worksheets found (not a valid XLSX file)"));
    }

    let mut sections: Vec<String> = Vec::new();
    for (sheet_title, sheet_path) in sheets {
        let Some(xml) = read_zip_text(&mut archive, &sheet_path)
            .map_err(|err| format!("{name}: {err}"))?
        else {
            continue;
        };
        let rows = parse_worksheet_xml(&xml, &shared).map_err(|err| format!("{name}: {err}"))?;
        if rows.is_empty() {
            continue;
        }
        let mut section = format!("## Sheet: {sheet_title}\n\n");
        format_markdown_table(&rows, &mut section);
        sections.push(section.trim_end().to_owned());
    }

    if sections.is_empty() {
        return Err(format!("{name}: XLSX workbook contains no readable cells"));
    }
    Ok(sections.join("\n\n"))
}

// ---------- PDF ----------

fn has_inherited_dict_key(doc: &Document, dict: &Dictionary, key: &[u8]) -> bool {
    if dict.get(key).is_ok() {
        return true;
    }
    let Ok(Object::Reference(parent_id)) = dict.get(b"Parent") else {
        return false;
    };
    let Ok(parent) = doc.get_dictionary(*parent_id) else {
        return false;
    };
    has_inherited_dict_key(doc, parent, key)
}

fn validate_pdf_pages(doc: &Document) -> Result<BTreeMap<u32, ObjectId>, String> {
    let root_id = doc
        .trailer
        .get(b"Root")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .ok_or_else(|| "missing PDF catalog (/Root)".to_owned())?;
    let catalog = doc
        .get_dictionary(root_id)
        .map_err(|_| "invalid PDF catalog (/Root)".to_owned())?;
    let pages_id = catalog
        .get(b"Pages")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .ok_or_else(|| "missing PDF page tree (/Pages)".to_owned())?;
    doc.get_dictionary(pages_id)
        .map_err(|_| "invalid PDF page tree (/Pages)".to_owned())?;

    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err("PDF contains no pages".to_owned());
    }
    for (&page_num, &obj_id) in &pages {
        let dict = doc
            .get_dictionary(obj_id)
            .map_err(|_| format!("invalid page dictionary on page {page_num}"))?;
        if !has_inherited_dict_key(doc, dict, b"MediaBox") {
            return Err(format!("page {page_num} is missing a MediaBox"));
        }
        if doc.get_page_content(obj_id).is_err() {
            return Err(format!("could not read content stream on page {page_num}"));
        }
    }
    Ok(pages)
}

fn normalize_extracted_pdf(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut blank_run = 0usize;
    for line in normalized.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
        }
    }
    out.trim().to_owned()
}

pub fn extract_pdf(name: &str, bytes: &[u8]) -> Result<String, String> {
    let header_window = &bytes[..bytes.len().min(1024)];
    if !header_window.windows(5).any(|w| w == b"%PDF-") {
        return Err(format!("{name}: not a valid PDF file"));
    }

    let mut doc = Document::load_mem(bytes)
        .map_err(|err| format!("{name}: could not parse PDF ({err})"))?;

    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return Err(format!(
            "{name}: PDF is password-protected / encrypted and cannot be read"
        ));
    }

    let pages = validate_pdf_pages(&doc).map_err(|err| format!("{name}: {err}"))?;
    let page_count = pages.len();

    let mut extracted = String::new();
    {
        let mut output = pdf_extract::PlainTextOutput::new(&mut extracted);
        pdf_extract::output_doc(&doc, &mut output)
            .map_err(|err| format!("{name}: could not extract PDF text ({err})"))?;
    }

    let cleaned = normalize_extracted_pdf(&extracted);
    let non_ws = cleaned.chars().filter(|c| !c.is_whitespace()).count();
    if non_ws == 0 {
        return Err(format!(
            "{name}: PDF appears to be scanned or image-only (no selectable text found). Run OCR first or attach page images for a vision model."
        ));
    }

    Ok(format!("[PDF: {page_count} {}]\n\n{cleaned}", if page_count == 1 { "page" } else { "pages" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zip.start_file(*name, opts).expect("start_file");
                zip.write_all(data).expect("write_all");
            }
            zip.finish().expect("finish");
        }
        cursor.into_inner()
    }

    fn build_test_pdf(page_content: Option<&[u8]>, encrypted: bool) -> Vec<u8> {
        use lopdf::content::{Content, Operation};
        use lopdf::{Stream, dictionary};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! {
                "F1" => font_id,
            },
        });
        let content_bytes = match page_content {
            Some(raw) => raw.to_vec(),
            None => Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 12.into()]),
                    Operation::new("Td", vec![72.into(), 720.into()]),
                    Operation::new("Tj", vec![Object::string_literal("Hello PDF world!")]),
                    Operation::new("ET", vec![]),
                ],
            }
            .encode()
            .expect("encode content"),
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        if encrypted {
            let encrypt_id = doc.add_object(dictionary! {
                "Filter" => "Standard",
                "V" => 2,
                "R" => 3,
                "Length" => 128,
                "P" => -4,
            });
            doc.trailer.set("Encrypt", encrypt_id);
        }

        let mut buf = Vec::new();
        doc.save_to(&mut buf).expect("save pdf");
        buf
    }

    #[test]
    fn csv_parses_quotes_delimiters_and_bom() {
        let raw = b"\xEF\xBB\xBFname;notes;total\r\n\"Alice, M.\";\"Line 1\nLine 2\";10\r\n\"Bob \"\"B\"\"\";ok|pipe;20\r\n";
        let out = extract_csv("sales.csv", raw).expect("csv extracts");
        assert!(out.starts_with("[CSV: 3 rows, 3 columns]"));
        assert!(out.contains("| name | notes | total |"));
        assert!(out.contains("| Alice, M. | Line 1 Line 2 | 10 |"));
        assert!(out.contains("| Bob \"B\" | ok\\|pipe | 20 |"));
    }

    #[test]
    fn csv_decodes_cp1252_and_rejects_binary_or_empty() {
        let cp1252 = b"item,price\ncaf\xE9,\x8012\n";
        let out = extract_csv("menu.csv", cp1252).expect("cp1252 csv");
        assert!(out.contains("caf\u{00E9}"));
        assert!(out.contains("\u{20AC}12"));

        assert!(extract_csv("empty.csv", b"").unwrap_err().contains("empty"));
        assert!(extract_csv("bin.csv", b"a,b\x00c").unwrap_err().contains("not a valid CSV"));
    }

    #[test]
    fn docx_extracts_headings_paragraphs_entities_and_tables() {
        let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>Project Spec &amp; Notes</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:instrText>PAGE 1</w:instrText></w:r>
      <w:r><w:t>First line</w:t><w:br/><w:t>Second line</w:t></w:r>
      <w:del><w:r><w:delText>removed</w:delText></w:r></w:del>
    </w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Key</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Runtime</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Pure Rust</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;
        let bytes = build_zip(&[("word/document.xml", doc_xml)]);
        let out = extract_docx("spec.docx", &bytes).expect("docx extracts");
        assert!(out.contains("# Project Spec & Notes"));
        assert!(out.contains("First line\nSecond line"));
        assert!(!out.contains("PAGE 1"));
        assert!(!out.contains("removed"));
        assert!(out.contains("| Key | Value |\n| --- | --- |\n| Runtime | Pure Rust |"));
    }

    #[test]
    fn docx_rejects_ole2_encrypted_and_missing_document_xml() {
        let mut ole = OLE2_MAGIC.to_vec();
        ole.extend_from_slice(b"encrypted");
        let err = extract_docx("locked.docx", &ole).unwrap_err();
        assert!(err.contains("encrypted"));

        let empty_zip = build_zip(&[("[Content_Types].xml", b"<Types/>")]);
        let err = extract_docx("broken.docx", &empty_zip).unwrap_err();
        assert!(err.contains("missing word/document.xml"));
    }

    #[test]
    fn xlsx_extracts_shared_strings_sparse_columns_and_multiple_sheets() {
        let shared = br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <si><t>Metric</t></si>
  <si><r><t>Q1 &amp; </t></r><r><t>Q2</t></r><rPh><t>ignore</t></rPh></si>
</sst>"#;
        let workbook = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Summary" sheetId="1" r:id="rId1"/>
    <sheet name="Flags" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;
        let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/>
</Relationships>"#;
        let sheet1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="s"><v>0</v></c>
      <c r="C1" t="s"><v>1</v></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>Revenue</t></is></c>
      <c r="C2"><v>42500</v></c>
    </row>
  </sheetData>
</worksheet>"#;
        let sheet2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Active</t></is></c>
      <c r="B1" t="b"><v>1</v></c>
    </row>
  </sheetData>
</worksheet>"#;

        let bytes = build_zip(&[
            ("xl/sharedStrings.xml", shared),
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/worksheets/sheet1.xml", sheet1),
            ("xl/worksheets/sheet2.xml", sheet2),
        ]);
        let out = extract_xlsx("report.xlsx", &bytes).expect("xlsx extracts");
        assert!(out.contains("## Sheet: Summary"));
        assert!(out.contains("| Metric |  | Q1 & Q2 |"));
        assert!(out.contains("| Revenue |  | 42500 |"));
        assert!(!out.contains("ignore"));
        assert!(out.contains("## Sheet: Flags"));
        assert!(out.contains("| Active | TRUE |"));
    }

    #[test]
    fn pdf_extracts_text_and_handles_scanned_encrypted_and_corrupt_safely() {
        let valid_pdf = build_test_pdf(None, false);
        let out = extract_pdf("sample.pdf", &valid_pdf).expect("pdf extracts");
        assert!(out.contains("[PDF: 1 page]"));
        assert!(out.contains("Hello PDF world!"));

        let scanned_pdf = build_test_pdf(Some(b""), false);
        let scanned_err = extract_pdf("scan.pdf", &scanned_pdf).unwrap_err();
        assert!(scanned_err.contains("scanned or image-only"));

        let encrypted_pdf = build_test_pdf(None, true);
        let enc_err = extract_pdf("secret.pdf", &encrypted_pdf).unwrap_err();
        assert!(enc_err.contains("password-protected / encrypted"));

        let corrupt_err = extract_pdf("bad.pdf", b"not a pdf").unwrap_err();
        assert!(corrupt_err.contains("not a valid PDF"));
    }

    #[test]
    fn read_attachment_handles_documents_from_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        let csv_path = dir.path().join("data.csv");
        std::fs::write(&csv_path, "col1,col2\n1,2\n").expect("write csv");

        let att = read_attachment(&csv_path).expect("read csv attachment");
        assert_eq!(att.kind, "text");
        assert_eq!(att.name, "data.csv");
        assert!(att.text.as_deref().unwrap_or("").contains("| col1 | col2 |"));

        let pdf_path = dir.path().join("doc.pdf");
        std::fs::write(&pdf_path, build_test_pdf(None, false)).expect("write pdf");
        let pdf_att = read_attachment(&pdf_path).expect("read pdf attachment");
        assert_eq!(pdf_att.kind, "text");
        assert!(pdf_att.text.as_deref().unwrap_or("").contains("Hello PDF world!"));

        let dir_err = read_attachment(dir.path()).unwrap_err();
        assert!(dir_err.contains("folders cannot be attached"));
    }
}
