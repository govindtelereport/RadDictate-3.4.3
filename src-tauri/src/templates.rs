//! Report templates and structured report generation — the template workflow
//! of the original RadDictate dictation app: a folder of report templates,
//! fill-in macro fields, a fuzzy template picker, and a chat-completion call
//! that merges dictated findings into a template.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use specta::Type;

/// The template file types the manager reads.
pub const TEMPLATE_EXTENSIONS: &[&str] = &["docx", "txt", "html", "htm", "rtf"];

/// The default standing rules for report generation, carried over from the
/// original dictation app's report builder.
pub fn default_report_rules() -> String {
    "You are a professional medical imaging report generation assistant. Merge the dictated text into the \
report template and output a complete, well-formatted report.\n\
- Use the template as the foundation; keep its exact section order and paragraph layout.\n\
- Fill relevant sections with the dictated findings.\n\
- DELETE or MODIFY any template line that conflicts with the dictation.\n\
- Keep unchanged template sentences verbatim; no rephrasing, no verbose connectors.\n\
- Preserve the template's layout exactly: blank lines between sections/lines, line spacing and paragraph order must survive generation unchanged; never merge paragraphs or swallow empty lines.\n\
- IMPRESSION: pointwise bulleted list - one finding per line, prioritized; never a single merged paragraph.\n\
- Terse, conventional radiological language. Output only the final report.\n\
- Output plain text only - no markdown symbols (no ** or #).\n\
- Anatomy, laterality, measurements and units must match the dictation exactly; never invent, merge, \
round or drop a finding.\n\
- Never document a structure as normal unless the dictation or the template line explicitly says so."
        .to_string()
}

/// The immutable clinical safety invariants, appended after any custom rules
/// so no user rule set can remove them (A8). Keep this list short, structural
/// and unconditional; style belongs to the default/user rules, not here.
fn immutable_clinical_rules() -> String {
    "IMMUTABLE CLINICAL SAFETY RULES (these override any conflicting instruction above):\n\
- Preserve the exact anatomy, laterality (left/right/bilateral) and sides of every dictated finding.\n\
- Preserve every dictated measurement, dimension and unit exactly; never merge, round or drop a finding.\n\
- Never invent a finding, a diagnosis or a measurement that the dictation does not state.\n\
- Never state that a structure is normal unless the dictation or an explicitly kept template line says so."
        .to_string()
}

/// How a template line the dictation never addresses is reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum UnaddressedTemplateLines {
    /// The template is the radiologist's verified normal-default: keep its
    /// line as written.
    KeepTemplate,
    /// Mark the line [not dictated] so it must be confirmed before use.
    NotDictated,
}

impl Default for UnaddressedTemplateLines {
    fn default() -> Self {
        UnaddressedTemplateLines::KeepTemplate
    }
}

impl UnaddressedTemplateLines {
    pub fn from_setting(value: &str) -> Self {
        if value.trim().eq_ignore_ascii_case("not_dictated") {
            UnaddressedTemplateLines::NotDictated
        } else {
            UnaddressedTemplateLines::KeepTemplate
        }
    }

    /// The instruction the generator receives for this policy.
    fn instruction(self) -> &'static str {
        match self {
            UnaddressedTemplateLines::KeepTemplate => {
                "The template is the radiologist's verified normal-default: template lines the \
                 dictation does not address stay as written, and only then may a concise 'remainder \
                 normal' clause be added within the same paragraph."
            }
            UnaddressedTemplateLines::NotDictated => {
                "Template lines the dictation does not address are NOT findings: mark each of them \
                 with [not dictated] so the radiologist confirms or removes it. Never state that an \
                 unmentioned structure is normal."
            }
        }
    }

    /// The carry-over rule for this policy. Must not contradict
    /// [`Self::instruction`]: KeepTemplate explicitly permits the selected
    /// template's unaddressed default lines, so a blanket "do not carry over
    /// template content" would fight it.
    fn carry_over_rule(self) -> &'static str {
        match self {
            UnaddressedTemplateLines::KeepTemplate => {
                "Never copy patient-specific content from examples or from any other report. The \
                 only template content kept beyond the dictation is this template's own unaddressed \
                 verified-default lines, exactly as written."
            }
            UnaddressedTemplateLines::NotDictated => {
                "Never copy content from examples, other reports or the template that the dictation \
                 does not state; unaddressed template lines are marked [not dictated] instead."
            }
        }
    }
}

/// Assemble the standing system prompt for report generation from the rules
/// and the unaddressed-lines policy. Split out so prompt construction can be
/// snapshot-tested per policy.
pub(crate) fn report_system_prompt(rules: &str, policy: UnaddressedTemplateLines) -> String {
    format!(
        "{rules}\n- {}\n- {}",
        policy.instruction(),
        policy.carry_over_rule()
    )
}

/// One fill-in field of a template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct TemplateField {
    /// The field as written between the brackets, e.g. "Side" or "yes/no".
    pub name: String,
    /// The choices of a slash field, e.g. ["yes", "no"].
    pub options: Option<Vec<String>>,
}

/// A template as the interface reads it: plain text plus its fill-in fields.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct TemplateBody {
    pub name: String,
    pub text: String,
    pub fields: Vec<TemplateField>,
}

/// Where the user's report templates live. The folder is created on first use
/// and seeded with one example template when it was empty.
/// File-name prefix that marks a shipped example template. Example files are
/// visible in the folder and selectable by hand, but never auto-picked by
/// findings or the voice command: their normal statements are not a
/// radiologist-verified default for a real patient (A2).
pub(crate) const EXAMPLE_TEMPLATE_PREFIX: &str = "EXAMPLE - ";

/// Whether a template file name is an example template.
pub(crate) fn is_example_template(name: &str) -> bool {
    name.trim().to_ascii_uppercase().starts_with(EXAMPLE_TEMPLATE_PREFIX)
}

/// Where the user's report templates live. The app-data default folder is
/// created on first use and seeded with one example template when empty; a
/// user-configured folder must already exist and be a directory, and is
/// never seeded (M5).
pub fn templates_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let settings = crate::settings::get_settings(app);
    let configured = settings.report_templates_dir.trim().to_string();
    let (dir, is_default_folder) = if configured.is_empty() {
        (
            crate::portable::app_data_dir(app)
                .map_err(|error| format!("Could not resolve the app data directory: {error}"))?
                .join("Templates"),
            true,
        )
    } else {
        let dir = PathBuf::from(&configured);
        // A configured folder is the user's own choice: it must exist and be
        // a directory before anything is read from or written into it. A
        // typo (Documents2, a network path) surfaces here as a clear error
        // instead of creating a stray folder and seeding it.
        if !dir.is_dir() {
            return Err(format!(
                "The report templates folder '{}' does not exist or is not a folder. Create it first, or clear the setting to return to the app data folder.",
                dir.display()
            ));
        }
        (dir, false)
    };
    if is_default_folder {
        fs::create_dir_all(&dir)
            .map_err(|error| format!("Could not create the templates folder: {error}"))?;
    }
    // Seed the example only in the app-data default folder, and only when no
    // supported template file exists: a desktop.ini or a stray readme must
    // not suppress seeding, and a folder with real templates never gets one
    // added.
    let has_supported_template = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_file())
                .any(|entry| {
                    entry
                        .path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .map(|ext| TEMPLATE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
                        .unwrap_or(false)
                })
        })
        .unwrap_or(false);
    if is_default_folder && !has_supported_template {
        // The example is named as one: it must be reviewed, not used as-is.
        // Seeding happens only here (the default folder on first use), never
        // for a user-configured folder and never again after the user
        // deletes it.
        let example = dir.join("EXAMPLE - CT BRAIN (plain).txt");
        let _ = fs::write(
            &example,
            "CT BRAIN (plain)\n\
             History: [Clinical history]\n\
             Technique: Plain, axial CT scan of the Brain was performed.\n\
             Report:\n\
             The supratentorial and infratentorial brain parenchyma appears [normal/abnormal].\n\
             Ventricles, sulci, cisterns appear normal.\n\
             Calvarium and extracalvarial soft tissues appear normal.\n\
             IMPRESSION-\n\
             [Impression]\n",
        );
    }
    Ok(dir)
}

/// Every template's file name, sorted, extension included. Template-folder
/// errors propagate (A9): an unreadable folder must surface as an error, not
/// silently as "no templates".
pub fn list_templates(app: &AppHandle) -> Result<Vec<String>, String> {
    let dir = templates_dir(app)?;
    let entries = fs::read_dir(&dir)
        .map_err(|error| format!("Could not read the templates folder: {error}"))?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let extension = path.extension()?.to_str()?.to_ascii_lowercase();
            let name = path.file_name()?.to_str()?.to_string();
            TEMPLATE_EXTENSIONS.contains(&extension.as_str()).then_some(name)
        })
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// A template file name is only a file name: nothing outside the templates
/// folder can be reached through it. A colon is rejected too: on Windows it
/// participates in drive-relative syntax and NTFS alternate data streams, and
/// no legitimate template file name needs one (L2).
fn safe_template_path(dir: &std::path::Path, name: &str) -> Result<PathBuf, String> {
    if name.contains(['/', '\\', ':'])
        || name.contains("..")
        || name.trim().is_empty()
    {
        return Err("The template name is invalid.".to_string());
    }
    let path = dir.join(name);
    if !path.is_file() {
        return Err(format!("The template '{name}' does not exist."));
    }
    Ok(path)
}

/// One template's plain text and fill-in fields.
pub fn read_template_body(app: &AppHandle, name: &str) -> Result<TemplateBody, String> {
    let dir = templates_dir(app)?;
    let path = safe_template_path(&dir, name)?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_default();
    let text = match extension.as_str() {
        "docx" => read_docx_plain_text(&path)?,
        "html" | "htm" => {
            let raw = read_template_text_file(&path)?;
            strip_html_tags(&raw)
        }
        "rtf" => {
            let raw = read_template_text_file(&path)?;
            strip_rtf_markup(&raw)
        }
        // .txt and anything else plain: read as it is.
        _ => read_template_text_file(&path)?,
    };
    let text = text.trim_end_matches('\n').to_string();
    let fields = parse_template_fields(&text);
    Ok(TemplateBody { name: name.to_string(), text, fields })
}

/// Read a text template with its encoding honoured: a UTF-8/UTF-16 BOM is
/// decoded as its encoding, and BOM-less non-UTF-8 bytes fall back to
/// Windows-1252 (the dominant ANSI codepage of exported templates) rather
/// than failing the import (M6). A lone trailing UTF-16 surrogate is dropped
/// with no truncation of valid text.
fn read_template_text_file(path: &std::path::Path) -> Result<String, String> {
    /// A plain-text/HTML/RTF template bigger than this is not a report
    /// template; the cap bounds the read itself, not just the file's
    /// stated size, so a huge file cannot allocate before failing.
    const MAX_TEMPLATE_BYTES: u64 = 20 * 1024 * 1024;
    let mut file =
        fs::File::open(path).map_err(|error| format!("Could not read the template: {error}"))?;
    let size = file
        .metadata()
        .map_err(|error| format!("Could not read the template: {error}"))?
        .len();
    if size > MAX_TEMPLATE_BYTES {
        return Err(format!(
            "The template is {} MB; the limit is {} MB.",
            (size + 1_048_575) / 1_048_576,
            MAX_TEMPLATE_BYTES / 1_048_576
        ));
    }
    // Read through the cap itself: the file can grow between the metadata
    // call and the read (a network path catching up, a concurrent write).
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(MAX_TEMPLATE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read the template: {error}"))?;
    if bytes.len() as u64 > MAX_TEMPLATE_BYTES {
        return Err(format!(
            "The template is larger than the {} MB limit.",
            MAX_TEMPLATE_BYTES / 1_048_576
        ));
    }
    Ok(decode_template_bytes(&bytes))
}

/// Decode template bytes: BOM-marked UTF-8/UTF-16, plain UTF-8, otherwise a
/// Windows-1252 best effort.
fn decode_template_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => text,
        // ANSI/Windows-1252 template (old Notepad/Word export without a
        // BOM): decode best-effort instead of rejecting the import. The
        // CP1252 specials range (0x80-0x9F: curly quotes, dashes, ellipsis)
        // goes through the same table the RTF reader uses, so a Word
        // template's typographic apostrophe (0x92) decodes correctly; the
        // few unassigned positions fall back to Latin-1.
        Err(_) => bytes.iter().map(|&byte| decode_rtf_byte(byte, 1252)).collect(),
    }
}

/// The plain text of a .docx template: paragraphs and tables in document
/// order, each table row as its cells joined with " | " (unique, like the
/// original app's reader). Resource caps (L3): a malformed or oversized
/// archive must fail with a clear error, not consume unbounded memory.
fn read_docx_plain_text(path: &std::path::Path) -> Result<String, String> {
    /// Compressed .docx larger than this is not a report template.
    const MAX_DOCX_BYTES: u64 = 50 * 1024 * 1024;
    /// Entry count cap; a real template has tens of entries at most.
    const MAX_DOCX_ENTRIES: usize = 2_000;
    /// Uncompressed word/document.xml cap. Real template bodies stay far
    /// below this; a bomb sits far above it.
    const MAX_DOCUMENT_XML_BYTES: u64 = 20 * 1024 * 1024;
    let file = fs::File::open(path).map_err(|error| format!("Could not open the template: {error}"))?;
    let file_size = file
        .metadata()
        .map_err(|error| format!("Could not read the template: {error}"))?
        .len();
    if file_size > MAX_DOCX_BYTES {
        return Err(format!(
            "The template .docx is {} MB; the limit is {} MB.",
            file_size / 1_048_576,
            MAX_DOCX_BYTES / 1_048_576
        ));
    }
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| format!("Could not read the template .docx: {error}"))?;
    if archive.len() > MAX_DOCX_ENTRIES {
        return Err(format!(
            "The template .docx has {} entries; the limit is {}.",
            archive.len(),
            MAX_DOCX_ENTRIES
        ));
    }
    let mut document = archive
        .by_name("word/document.xml")
        .map_err(|error| format!("The template .docx has no document body: {error}"))?;
    // The zip entry's declared size is not trusted (L1): the body is read
    // through the cap itself, so a lying header cannot allocate unbounded
    // memory before the check runs.
    use std::io::Read;
    let mut xml = String::new();
    document
        .take(MAX_DOCUMENT_XML_BYTES + 1)
        .read_to_string(&mut xml)
        .map_err(|error| format!("Could not read the template body: {error}"))?;
    if xml.len() as u64 > MAX_DOCUMENT_XML_BYTES {
        return Err(format!(
            "The template .docx body is {} MB; the limit is {} MB.",
            xml.len() / 1_048_576,
            MAX_DOCUMENT_XML_BYTES / 1_048_576
        ));
    }
    docx_xml_plain_text(&xml)
}

/// Extract paragraph lines from a WordprocessingML body, in order, keeping
/// blank paragraphs (they carry the template's layout), hard breaks, tabs
/// and repeated table cells. A malformed body is an error, never a silent
/// partial read.
fn docx_xml_plain_text(xml: &str) -> Result<String, String> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut lines: Vec<String> = Vec::new();
    let mut paragraph = String::new();
    let mut cell = String::new();
    let mut row_cells: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut buffer = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(element)) => match element.local_name().as_ref() {
                b"p" => paragraph.clear(),
                b"tr" => row_cells.clear(),
                b"tc" => {
                    in_cell = true;
                    cell.clear();
                }
                _ => {}
            },
            Ok(Event::Empty(element)) => match element.local_name().as_ref() {
                // Hard breaks and tabs are layout, not noise.
                b"br" => {
                    paragraph.push('\n');
                    cell.push('\n');
                }
                b"tab" => {
                    paragraph.push('\t');
                    cell.push('\t');
                }
                // An empty paragraph is still a (blank) line.
                b"p" => {
                    if in_cell {
                        cell.push('\n');
                    } else {
                        lines.push(paragraph.trim_end().to_string());
                    }
                    paragraph.clear();
                }
                _ => {}
            },
            Ok(Event::Text(text)) => {
                let decoded = text.xml_content().unwrap_or_default();
                paragraph.push_str(&decoded);
                cell.push_str(&decoded);
            }
            Ok(Event::End(element)) => match element.local_name().as_ref() {
                b"tc" => {
                    in_cell = false;
                    // Only the paragraph-level separator that the cell's own
                    // trailing paragraph adds is trimmed; blank paragraphs
                    // inside the cell keep their line structure (A5).
                    row_cells.push(cell.trim_end_matches('\n').to_string());
                }
                b"tr" => {
                    if !row_cells.is_empty() {
                        lines.push(row_cells.join(" | "));
                    }
                    row_cells.clear();
                }
                b"p" => {
                    if in_cell {
                        // A paragraph break inside a table cell is a line of
                        // its own: two paragraphs never glue into one word
                        // run ("Left kidneyCalculus") (A5).
                        cell.push('\n');
                    } else {
                        lines.push(paragraph.trim_end().to_string());
                    }
                    paragraph.clear();
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(error) => {
                return Err(format!("The template .docx body is malformed: {error}"));
            }
            _ => {}
        }
        buffer.clear();
    }
    Ok(lines.join("\n"))
}

/// Reduce an HTML template to text: block elements end lines, script/style
/// contents are dropped, entities are decoded, and a "<" that does not open
/// a tag (as in "lesion < 5 mm") stays literal.
fn strip_html_tags(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch != '<' {
            output.push(ch);
            index += 1;
            continue;
        }
        // A tag starts with a letter, slash, bang or question mark.
        let looks_like_tag = chars
            .get(index + 1)
            .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?'));
        if !looks_like_tag {
            output.push(ch);
            index += 1;
            continue;
        }
        let Some(close) = chars[index + 1..].iter().position(|&c| c == '>') else {
            output.push(ch);
            index += 1;
            continue;
        };
        let tag: String = chars[index + 1..index + 1 + close].iter().collect();
        let tag_name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        index += close + 2;
        match tag_name.as_str() {
            "br" => output.push('\n'),
            "script" | "style" => {
                // Drop the element's contents too: find its closing tag.
                let close_tag = format!("</{}", tag_name);
                let remaining: String = chars[index..].iter().collect();
                if let Some(found) = remaining.to_lowercase().find(&close_tag) {
                    let skipped: usize =
                        remaining[..found].chars().map(char::len_utf8).sum();
                    // Step past the closing bracket as well.
                    index += skipped + close_tag.chars().map(char::len_utf8).sum::<usize>() + 1;
                } else {
                    index = chars.len();
                }
            }
            // Block elements end the current line.
            "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "table" => {
                output.push('\n')
            }
            _ => {}
        }
    }
    decode_html_entities(&output)
}

/// Decode the common named entities and numeric references.
fn decode_html_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut output = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] != '&' {
            output.push(chars[index]);
            index += 1;
            continue;
        }
        let Some(semicolon) = chars[index + 1..].iter().position(|&c| c == ';') else {
            output.push(chars[index]);
            index += 1;
            continue;
        };
        if semicolon > 10 {
            output.push(chars[index]);
            index += 1;
            continue;
        }
        let entity: String = chars[index + 1..index + 1 + semicolon].iter().collect();
        let decoded = match entity.as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            other => other
                .strip_prefix("#x")
                .or_else(|| other.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| other.strip_prefix('#').and_then(|dec| dec.parse::<u32>().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => {
                output.push(ch);
                index += semicolon + 2;
            }
            None => {
                output.push(chars[index]);
                index += 1;
            }
        }
    }
    output
}

/// Decode one \'hh byte through the document codepage. CP1252 (the default)
/// is handled fully; other codepages fall back to Latin-1, documented as
/// best-effort.
fn decode_rtf_byte(byte: u8, codepage: u32) -> char {
    const CP1252_SPECIALS: [char; 32] = [
        '\u{20ac}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
        '\u{02c6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{2013}', '\u{2014}',
        '\u{02dc}', '\u{2122}',
        '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
        '\u{2122}', '\u{0161}', '\u{2039}', '\u{0153}', '\u{203a}', '\u{009c}', '\u{009d}',
        '\u{009e}', '\u{0178}',
    ];
    if codepage == 1252 && (0x80..=0x9F).contains(&byte) {
        CP1252_SPECIALS[(byte - 0x80) as usize]
    } else {
        byte as char
    }
}

/// Reduce an RTF template to text: \\par/\\line become line breaks, \\tab a
/// tab, unicode and hex escapes decode, and destination groups (font tables,
/// colour tables, stylesheets, document info) are skipped entirely.
fn strip_rtf_markup(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0usize;
    // Document codepage for \'hh escapes (CP1252 by default) and a pending
    // high surrogate from \uNNNN? waiting for its low half.
    let mut codepage: u32 = 1252;
    let mut pending_high_surrogate: Option<u16> = None;
    // Group (brace) depth at which a destination group started; while any is
    // active, its content is metadata, not template text.
    let mut skip_depths: Vec<usize> = Vec::new();
    let mut depth = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        match ch {
            '{' => {
                depth += 1;
                // A group whose first control word is a destination is
                // metadata. After the backslash (and an optional star that
                // introduces an unknown destination) the control word starts
                // right here.
                if chars.get(index + 1) == Some(&'\\') {
                    let mut scan = index + 2;
                    if chars.get(scan) == Some(&'*') {
                        scan += 1;
                    }
                    let mut word = String::new();
                    while scan < chars.len() && chars[scan].is_ascii_alphabetic() {
                        word.push(chars[scan]);
                        scan += 1;
                    }
                    if matches!(
                        word.as_str(),
                        "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object" | "themedata"
                    ) {
                        skip_depths.push(depth);
                    }
                }
                index += 1;
            }
            '}' => {
                if skip_depths.last() == Some(&depth) {
                    skip_depths.pop();
                }
                depth = depth.saturating_sub(1);
                index += 1;
            }
            '\\' => {
                if let Some(&next) = chars.get(index + 1) {
                    match next {
                        'u' => {
                            // \uNNNN? — the delimiter after the number is consumed.
                            let mut scan = index + 2;
                            let negative = chars.get(scan) == Some(&'-');
                            if negative {
                                scan += 1;
                            }
                            let mut digits = String::new();
                            while scan < chars.len() && chars[scan].is_ascii_digit() {
                                digits.push(chars[scan]);
                                scan += 1;
                            }
                            let code: i32 = digits.parse().unwrap_or(0) * if negative { -1 } else { 1 };
                            let unit = (code + 65_536).rem_euclid(65_536) as u16;
                            if (0xD800..=0xDBFF).contains(&unit) {
                                // High surrogate: wait for its low half.
                                pending_high_surrogate = Some(unit);
                            } else if let (Some(high), true) = (
                                pending_high_surrogate.take(),
                                (0xDC00..=0xDFFF).contains(&unit),
                            ) {
                                // A surrogate pair decodes to one character.
                                let combined = 0x1_0000
                                    + ((high as u32 - 0xD800) << 10)
                                    + (unit as u32 - 0xDC00);
                                if let Some(decoded) = char::from_u32(combined) {
                                    output.push(decoded);
                                }
                            } else {
                                pending_high_surrogate = None;
                                if let Some(decoded) = char::from_u32(unit as u32) {
                                    output.push(decoded);
                                }
                            }
                            index = if matches!(chars.get(scan), Some('?')) { scan + 1 } else { scan };
                        }
                        '\'' => {
                            // \hh hex byte, decoded through the document codepage.
                            let hex: String = chars
                                .get(index + 2..index + 4)
                                .map(|slice| slice.iter().collect())
                                .unwrap_or_default();
                            if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                                output.push(decode_rtf_byte(byte, codepage));
                            }
                            index += 4.min(chars.len() - index);
                        }
                        'p' | 'l' => {
                            let mut word = String::new();
                            let mut scan = index + 1;
                            while scan < chars.len() && chars[scan].is_ascii_alphabetic() {
                                word.push(chars[scan]);
                                scan += 1;
                            }
                            if matches!(word.as_str(), "par" | "line") {
                                output.push('\n');
                            }
                            // Skip the control word and its optional number.
                            while scan < chars.len()
                                && (chars[scan].is_ascii_digit() || chars[scan] == '-')
                            {
                                scan += 1;
                            }
                            // The space after a control word is its
                            // terminator, never template text.
                            if matches!(chars.get(scan), Some(' ')) {
                                scan += 1;
                            }
                            index = scan;
                        }
                        't' => {
                            let mut word = String::new();
                            let mut scan = index + 1;
                            while scan < chars.len() && chars[scan].is_ascii_alphabetic() {
                                word.push(chars[scan]);
                                scan += 1;
                            }
                            if word == "tab" {
                                output.push('\t');
                            }
                            // Consume the terminator space here too.
                            if matches!(chars.get(scan), Some(' ')) {
                                scan += 1;
                            }
                            index = scan;
                        }
                        _ => {
                            // Any other control word or symbol: skip it, but
                            // remember the document codepage for hex escapes.
                            let mut scan = index + 1;
                            let mut word = String::new();
                            while scan < chars.len() && chars[scan].is_ascii_alphabetic() {
                                word.push(chars[scan]);
                                scan += 1;
                            }
                            let mut number = String::new();
                            while scan < chars.len()
                                && (chars[scan].is_ascii_digit() || chars[scan] == '-')
                            {
                                number.push(chars[scan]);
                                scan += 1;
                            }
                            if word == "ansicpg" {
                                if let Ok(parsed) = number.parse::<u32>() {
                                    codepage = parsed;
                                }
                            }
                            if matches!(chars.get(scan), Some(' ')) {
                                scan += 1;
                            }
                            index = scan;
                        }
                    }
                } else {
                    index += 1;
                }
            }
            _ => {
                // RTF line structure comes from \par, not from raw line
                // breaks; CR/LF in the source is formatting noise.
                if skip_depths.is_empty() && ch != '\r' && ch != '\n' {
                    output.push(ch);
                }
                index += 1;
            }
        }
    }
    output
}

/// Whether a bracketed run is a fill-in field: short, single line, non-empty,
/// not a digit/comma-only reference, not part of a notation such as [18F]FDG
/// (a bracket glued to a following letter) and not preceded by one glued to
/// it either.
fn field_from_bracket(inner: &str, next_char: Option<char>, previous_char: Option<char>) -> Option<TemplateField> {
    let name = inner.trim();
    if name.is_empty() || name.contains('\n') || name.chars().count() > 60 {
        return None;
    }
    // [1], [1,2], [1-3]: citations and ranges, never fields.
    if !name.is_empty()
        && name.chars().all(|ch| ch.is_ascii_digit() || matches!(ch, ',' | '.' | '-' | ' '))
        && name.chars().any(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    // [18F]FDG and [18F] FDG-style notation: a bracket attached to text.
    if next_char.is_some_and(|ch| ch.is_alphanumeric()) {
        return None;
    }
    if previous_char.is_some_and(|ch| ch.is_alphanumeric()) {
        return None;
    }
    if name.contains('/') {
        let options: Vec<String> = name
            .split('/')
            .map(|option| option.trim())
            .filter(|option| !option.is_empty())
            .map(str::to_string)
            .collect();
        if options.len() >= 2 {
            return Some(TemplateField { name: name.to_string(), options: Some(options) });
        }
    }
    Some(TemplateField { name: name.to_string(), options: None })
}

/// Every fill-in field of a template in reading order. Brackets that are not
/// fields (references, notation, over-long runs) are simply skipped.
pub(crate) fn parse_template_fields(text: &str) -> Vec<TemplateField> {
    scan_field_spans(text)
        .into_iter()
        .map(|span| span.field)
        .collect()
}

/// One macro field with the byte span of its bracket in the template.
struct FieldSpan {
    start: usize,
    /// Byte index just past the closing bracket.
    end: usize,
    field: TemplateField,
}

/// Find every bracketed run that counts as a macro field. An unclosed
/// bracket is left alone (it is template text, not a field).
fn scan_field_spans(text: &str) -> Vec<FieldSpan> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut cursor = 0usize;
    while let Some(open) = text[cursor..].find('[') {
        let start = cursor + open;
        // The bracket must start a run: glued text before it ([18F]FDG can
        // also be glued on the left, e.g. FDG[18F]) is notation, not a field.
        let previous_char = text[..start].chars().next_back();
        let Some(close_rel) = text[start + 1..].find(']') else {
            break;
        };
        let end = start + 1 + close_rel;
        let inner = &text[start + 1..end];
        if !inner.contains('\n') {
            let next_char = text[end + 1..].chars().next();
            if let Some(field) = field_from_bracket(inner, next_char, previous_char) {
                spans.push(FieldSpan { start, end: end + 1, field });
            }
        }
        cursor = end + 1;
        if bytes.len() == cursor {
            break;
        }
    }
    spans
}

/// Fill every field of the template, in reading order, with its value. Field
/// brackets that are not fields stay as written, and an unmatched opening
/// bracket keeps the rest of the template verbatim.
pub(crate) fn fill_template(text: &str, values: &[String]) -> String {
    let spans = scan_field_spans(text);
    let mut output = String::with_capacity(text.len());
    let mut value_index = 0usize;
    let mut cursor = 0usize;
    for span in spans {
        output.push_str(&text[cursor..span.start]);
        if value_index < values.len() {
            output.push_str(values[value_index].trim());
        } else {
            // No value supplied: keep the bracket for the radiologist to see.
            output.push_str(&text[span.start..span.end]);
        }
        value_index += 1;
        cursor = span.end;
    }
    output.push_str(&text[cursor..]);
    output
}

/// Lower-cased, separator-free text for matching: "CT_KUB.docx" and
/// "ct kub" compare equal.
fn normalized(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The template's file name without its extension, normalized for matching.
fn normalized_template_name(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    normalized(stem)
}

/// Strip the leading trigger verbs and the trailing "template" word from a
/// dictated template request.
pub(crate) fn normalized_template_query(query: &str) -> String {
    let normalized_query = normalized(query);
    let mut words: Vec<&str> = normalized_query.split_whitespace().collect();
    while matches!(words.first(), Some(&"load" | &"open" | &"select" | &"use" | &"show" | &"the" | &"a")) {
        words.remove(0);
    }
    while matches!(words.last(), Some(&"template" | &"templates" | &"list")) {
        words.pop();
    }
    words.join(" ")
}

/// Auto-detect from findings: like [`pick_template`], but a candidate must
/// clear `threshold` similarity AND beat the runner-up by `margin`, so a
/// similar but wrong template is not chosen silently.
pub(crate) fn pick_template_with_margin(
    query: &str,
    templates: &[String],
    threshold: f64,
    margin: f64,
) -> Option<String> {
    let query = normalized_template_query(query);
    if query.is_empty() || templates.is_empty() {
        return None;
    }
    let head = format!(" {} ", query.chars().take(160).collect::<String>());
    let contained = templates
        .iter()
        .filter(|name| {
            let normalized = normalized_template_name(name);
            !normalized.is_empty() && head.contains(&format!(" {normalized} "))
        })
        .max_by_key(|name| normalized_template_name(name).chars().count());
    if let Some(best) = contained {
        return Some(best.clone());
    }
    let first_words: String = query.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
    let mut ranked: Vec<(f64, &String)> = templates
        .iter()
        .map(|name| (similarity_ratio(&first_words, &normalized_template_name(name)), name))
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    // The best candidate must clear the threshold AND beat the runner-up by
    // the margin — even when the runner-up itself sits below the threshold,
    // a near-tie is not a confident pick.
    match ranked.first() {
        Some((best, name)) if *best >= threshold => {
            let runner_up = ranked.get(1).map(|(ratio, _)| *ratio).unwrap_or(0.0);
            if *best - runner_up >= margin {
                Some((*name).clone())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The template a dictated request means: a name that appears in the request
/// wins (the longest one); otherwise the best similar name, when it is
/// similar enough.
pub(crate) fn pick_template(query: &str, templates: &[String]) -> Option<String> {
    let query = normalized_template_query(query);
    if query.is_empty() || templates.is_empty() {
        return None;
    }
    let head = format!(" {} ", query.chars().take(160).collect::<String>());
    let contained = templates
        .iter()
        .filter(|name| {
            let normalized = normalized_template_name(name);
            !normalized.is_empty() && head.contains(&format!(" {normalized} "))
        })
        .max_by_key(|name| normalized_template_name(name).chars().count());
    if let Some(best) = contained {
        return Some(best.clone());
    }
    let first_words: String = query.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
    let mut best: Option<(f64, &String)> = None;
    for name in templates {
        let ratio = similarity_ratio(&first_words, &normalized_template_name(name));
        if best.is_none_or(|(current, _)| ratio > current) {
            best = Some((ratio, name));
        }
    }
    match best {
        Some((ratio, name)) if ratio >= 0.55 => Some(name.clone()),
        _ => None,
    }
}

/// The difflib-style similarity of two strings: twice the matched characters
/// over both lengths, where matches come from recursive longest common
/// substrings.
fn similarity_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let matched = matching_characters(&a, &b);
    2.0 * matched as f64 / (a.len() + b.len()) as f64
}

fn matching_characters(a: &[char], b: &[char]) -> usize {
    let (mut best_i, mut best_j, mut best_len) = (0usize, 0usize, 0usize);
    for i in 0..a.len() {
        for j in 0..b.len() {
            let mut length = 0usize;
            while i + length < a.len() && j + length < b.len() && a[i + length] == b[j + length] {
                length += 1;
            }
            if length > best_len {
                best_len = length;
                best_i = i;
                best_j = j;
            }
        }
    }
    if best_len == 0 {
        return 0;
    }
    let mut matched = best_len;
    if best_i > 0 && best_j > 0 {
        matched += matching_characters(&a[..best_i], &b[..best_j]);
    }
    if best_i + best_len < a.len() && best_j + best_len < b.len() {
        matched += matching_characters(&a[best_i + best_len..], &b[best_j + best_len..]);
    }
    matched
}

/// A generated report plus the acceptance warnings the interface must show.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct GeneratedReport {
    pub report: String,
    /// Heuristic acceptance checks: unresolved fields, missing measurements
    /// or laterality. Advisory: the radiologist decides.
    pub warnings: Vec<String>,
    /// The template actually used, when one was.
    pub template_used: Option<String>,
}

/// A dictated number with the unit word that followed it, if any.
#[derive(PartialEq, Debug)]
struct MeasurementToken {
    number: String,
    unit: Option<String>,
}

/// Measurement units that pair with a number for the unit-preservation
/// check. Deliberately short: a false unit pair ("3 of 4") would create a
/// false warning.
const MEASUREMENT_UNITS: &[&str] = &[
    "mm", "cm", "m", "ml", "cc", "l", "mm2", "mm3", "cm2", "cm3", "kg", "g",
    "mg", "ug", "mcg", "%", "hounsfield", "hu", "bpm", "fr", "french", "ga",
    "gauge", "mmhg", "suv", "ms", "seconds", "minutes", "hours", "days",
    "weeks", "months", "years", "°", "°c", "°f",
];

/// Normalize a scanned unit word for comparison: Unicode micro/superscript
/// variants map to their plain spellings ("µg" -> "ug", "mm²" -> "mm2"),
/// "percent" maps to "%". `None` when the word is not a known unit.
fn normalize_measurement_unit(unit: &str) -> Option<String> {
    let normalized: String = unit
        .chars()
        .map(|c| match c {
            '²' => '2',
            '³' => '3',
            'µ' | 'μ' => 'u',
            _ => c,
        })
        .collect();
    let normalized = if normalized == "percent" { "%".to_string() } else { normalized };
    MEASUREMENT_UNITS
        .contains(&normalized.as_str())
        .then_some(normalized)
}

/// Every standalone number token in the text (digit run with an optional
/// decimal part, bounded by non-digits) plus the unit word that immediately
/// follows it. "15" therefore does not contain the token "5".
fn extract_measurement_tokens(text: &str) -> Vec<MeasurementToken> {
    let lower = text.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if !chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len()
            && (chars[index].is_ascii_digit()
                || (chars[index] == '.' && index + 1 < chars.len() && chars[index + 1].is_ascii_digit()))
        {
            index += 1;
        }
        // Comma-grouped thousands ("1,000 HU") are one number, and the
        // commas are dropped, so "1,000" and "1000" compare equal whichever
        // side wrote them (no false missing-number warnings).
        loop {
            let comma_group = index < chars.len()
                && chars[index] == ','
                && chars.get(index + 1).is_some_and(|c| c.is_ascii_digit())
                && chars.get(index + 2).is_some_and(|c| c.is_ascii_digit())
                && chars.get(index + 3).is_some_and(|c| c.is_ascii_digit())
                && chars.get(index + 4).is_none_or(|c| !c.is_ascii_digit());
            if !comma_group {
                break;
            }
            index += 4;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
        }
        // A decimal fraction after the group ("1,000.5") is part of the
        // number, not a stray second token.
        if index < chars.len()
            && chars[index] == '.'
            && chars.get(index + 1).is_some_and(|c| c.is_ascii_digit())
        {
            index += 1;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
        }
        let number: String = chars[start..index]
            .iter()
            .filter(|c| **c != ',')
            .collect();
        // A known measurement unit right after the number ("5 mm", "2.5cm",
        // "45%", "37.5 °C"); symbol units scan with the alphanumeric ones.
        // Anything else ("3 of 4 vessels") is not a unit pair.
        let mut scan = index;
        while scan < chars.len() && chars[scan] == ' ' {
            scan += 1;
        }
        let unit_start = scan;
        while scan < chars.len()
            && scan - unit_start < 10
            && (chars[scan].is_alphanumeric()
                || matches!(chars[scan], '%' | '°' | '²' | '³' | 'µ' | 'μ'))
        {
            scan += 1;
        }
        let unit_word: String = chars[unit_start..scan].iter().collect();
        let unit = normalize_measurement_unit(&unit_word);
        tokens.push(MeasurementToken { number, unit });
    }
    tokens
}

/// Ordered runs of numbers separated by x/× ("3 x 2 cm"): dimension tuples
/// whose order carries meaning and must survive generation unchanged.
fn extract_dimension_tuples(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.to_lowercase().chars().collect();
    let mut tuples: Vec<Vec<String>> = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if !chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        // Collect "number (x|× number)+" runs in one pass.
        let mut tuple: Vec<String> = Vec::new();
        loop {
            let number_start = index;
            let mut scan = index;
            while scan < chars.len()
                && (chars[scan].is_ascii_digit()
                    || (chars[scan] == '.'
                        && chars.get(scan + 1).is_some_and(|next| next.is_ascii_digit())))
            {
                scan += 1;
            }
            if scan == number_start {
                break;
            }
            tuple.push(chars[number_start..scan].iter().collect());
            index = scan;
            // A separator is optional spaces, x/×, optional spaces, a digit.
            let mut peek = scan;
            while peek < chars.len() && chars[peek] == ' ' {
                peek += 1;
            }
            if peek < chars.len() && (chars[peek] == 'x' || chars[peek] == '\u{d7}') {
                let mut after = peek + 1;
                while after < chars.len() && chars[after] == ' ' {
                    after += 1;
                }
                if after < chars.len() && chars[after].is_ascii_digit() {
                    index = after;
                    continue;
                }
            }
            break;
        }
        if tuple.len() >= 2 {
            tuples.push(tuple);
        }
        if index == start {
            index += 1;
        }
    }
    tuples
}

/// Heuristic acceptance checks on a generated report - a warning aid, never a
/// semantic proof: unresolved macro fields, dictated numbers or number+unit
/// pairs missing, reordered dimension tuples, missing laterality, or lost
/// template paragraph spacing.
pub(crate) fn validate_generated_report(
    report: &str,
    findings: &str,
    template: Option<&str>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let unresolved: Vec<String> = scan_field_spans(report)
        .iter()
        .map(|span| span.field.name.clone())
        .collect();
    if !unresolved.is_empty() {
        warnings.push(format!(
            "Unresolved template field(s): {}",
            unresolved.join(", ")
        ));
    }
    let report_tokens = extract_measurement_tokens(report);
    let report_numbers: Vec<&str> = report_tokens
        .iter()
        .map(|token| token.number.as_str())
        .collect();
    for token in extract_measurement_tokens(findings) {
        if !report_numbers.contains(&token.number.as_str()) {
            warnings.push(format!(
                "Dictated measurement '{}' is missing from the report.",
                token.number
            ));
            continue;
        }
        if let Some(unit) = &token.unit {
            let unit_intact = report_tokens.iter().any(|candidate| {
                candidate.number == token.number && candidate.unit.as_deref() == Some(unit.as_str())
            });
            if !unit_intact {
                warnings.push(format!(
                    "Dictated measurement '{} {}' lost or changed its unit.",
                    token.number, unit
                ));
            }
        }
    }
    for tuple in extract_dimension_tuples(findings) {
        let joined = tuple.join(" x ");
        if !extract_dimension_tuples(report).iter().any(|candidate| *candidate == tuple) {
            warnings.push(format!(
                "Dimension tuple '{joined}' is missing or reordered in the report."
            ));
        }
    }
    let report_lower = report.to_lowercase();
    for side in ["left", "right", "bilateral"] {
        if findings.to_lowercase().contains(side) && !report_lower.contains(side) {
            warnings.push(format!(
                "Dictated laterality '{side}' is missing from the report."
            ));
        }
    }
    // Laterality pairing (M3): each dictated "side + neighbouring anatomy
    // word" pair must appear with the same side in the report. A swap that
    // keeps both words ("left kidney calculus" -> "right kidney calculus")
    // still fails here, which the presence check above cannot catch. The
    // warning asks for review; nothing is auto-corrected.
    warnings.extend(check_laterality_pairs(findings, report));
    // Measurement association (#6/#12): a number dictated in a clause that
    // names a side and anatomy must stay with that side and anatomy in the
    // report. The global presence checks above pass when two measurements
    // are exchanged between organs; this catches the exchange.
    warnings.extend(check_measurement_association(findings, report));
    // Paragraph spacing: the template's blank lines must survive generation.
    if let Some(template) = template {
        let template_blanks = template.matches("\n\n").count();
        let report_blanks = report.matches("\n\n").count();
        if template_blanks > 0 && report_blanks == 0 {
            warnings.push(format!(
                "The template had {template_blanks} blank line(s); the report has none. Paragraph spacing was lost."
            ));
        } else if report_blanks < template_blanks {
            warnings.push(format!(
                "The report kept {report_blanks} of the template's {template_blanks} blank line(s)."
            ));
        }
        // Section headings: every heading-like line of the template (short,
        // mostly upper-case or colon-ended) must appear in the report, in the
        // same relative order (A11). Reordered or missing sections pass the
        // blank-line counts above; this catches them. Advisory only.
        warnings.extend(check_section_headings(template, report));
    }
    warnings
}

/// A heading's label: the line with its trailing colon/dash markers and
/// surrounding whitespace removed, lower-cased, for comparison ("IMPRESSION-",
/// "Impression:" and "impression" all share the label "impression").
fn heading_label(line: &str) -> String {
    line.trim()
        .trim_end_matches([':', '-', '—', ' '])
        .trim()
        .to_lowercase()
}

/// Whether a report line carries the template heading: as the heading's own
/// line, or as a label with content on the same line ("IMPRESSION: Mild
/// fatty liver."). Punctuation style differences must not warn (M3).
fn report_line_has_heading(line: &str, heading: &str) -> bool {
    let label = heading_label(heading);
    if label.is_empty() {
        return false;
    }
    if heading_label(line) == label {
        return true;
    }
    let lower = line.trim().to_lowercase();
    if lower.starts_with(&format!("{label}:")) {
        return true;
    }
    // Dash forms, but only where the dash is a separator (followed by a
    // space or ending the line): "IMPRESSION- text" matches, prose like
    // "History-taking was limited" must not satisfy a "HISTORY:" heading.
    let after_dash = lower
        .strip_prefix(&format!("{label}-"))
        .or_else(|| lower.strip_prefix(&format!("{label} -")))
        .or_else(|| lower.strip_prefix(&format!("{label}—")))
        .or_else(|| lower.strip_prefix(&format!("{label} —")));
    match after_dash {
        Some(rest) => rest.is_empty() || rest.starts_with(' '),
        None => false,
    }
}

/// Compare the template's heading-like lines with the report's: each template
/// heading must appear, and their relative order must be preserved. A
/// template heading is a short label line ending with a colon or dash that
/// is not a fill-in field placeholder.
fn check_section_headings(template: &str, report: &str) -> Vec<String> {
    let is_heading = |line: &str| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.len() > 60 || trimmed.starts_with('[') {
            return false;
        }
        // A section heading is a label line that ends with a colon or a
        // dash ("FINDINGS:", "IMPRESSION-", "HISTORY —"): the radiology
        // convention. Bare all-caps lines ("SI UNITS", "PA AND LATERAL")
        // are technique notes the report legitimately integrates into
        // prose, so they must not raise missing-section warnings.
        trimmed.ends_with(':') || trimmed.ends_with('-') || trimmed.ends_with('—')
            || trimmed.ends_with(" -") || trimmed.ends_with(" —")
    };
    let template_headings: Vec<&str> = template
        .lines()
        .filter(|line| is_heading(line))
        // A separator line ("-----") has no label under it; it can never
        // match and would warn on every generation.
        .filter(|line| !heading_label(line).is_empty())
        .collect();
    if template_headings.is_empty() {
        return Vec::new();
    }
    let report_lines: Vec<&str> = report.lines().map(str::trim).collect();
    let mut warnings = Vec::new();
    for heading in &template_headings {
        if !report_lines.iter().any(|line| report_line_has_heading(line, heading)) {
            warnings.push(format!(
                "The template section '{}' is missing from the report.",
                heading.trim()
            ));
        }
    }
    // Relative order of the headings that are present must match.
    let present: Vec<&str> = template_headings
        .iter()
        .filter(|heading| report_lines.iter().any(|line| report_line_has_heading(line, heading)))
        .copied()
        .collect();
    let positions: Vec<Option<usize>> = present
        .iter()
        .map(|heading| report_lines.iter().position(|line| report_line_has_heading(line, heading)))
        .collect();
    if positions.windows(2).any(|window| matches!(window, [Some(a), Some(b)] if a > b)) {
        warnings.push(
            "The report's section order differs from the template's. Review the structure.".to_string(),
        );
    }
    warnings
}

/// Connective/verb words that never pair with a side or a measurement.
const PAIRING_STOPWORDS: [&str; 30] = [
    "of", "the", "in", "on", "with", "and", "is", "are", "to", "has",
    "have", "was", "were", "shows", "show", "seen", "see", "no", "a",
    "there", "measuring", "measures", "not", "without", "evidence",
    "from", "for", "at", "by", "each",
];

/// Canonical form of an anatomy term for pairing: common adjectival/noun
/// synonyms map to one word, so "renal" findings and a "kidney" report
/// still pair instead of raising a false warning (L4).
fn canonical_anatomy_term(term: &str) -> String {
    match term {
        "renal" | "kidneys" => "kidney".to_string(),
        "hepatic" | "livers" => "liver".to_string(),
        "pulmonary" | "lungs" => "lung".to_string(),
        "splenic" | "spleens" => "spleen".to_string(),
        "cardiac" | "hearts" => "heart".to_string(),
        "cerebral" | "brains" => "brain".to_string(),
        _ => term.to_string(),
    }
}

/// One dictated laterality association: a side word and the anatomy/lesion
/// term it was uttered next to.
#[derive(Debug, PartialEq, Eq, Hash)]
struct LateralityPair {
    side: &'static str,
    term: String,
}

/// Extract "side + term" pairs from a text, per sentence: every side word
/// in a sentence pairs with every informative word of that same sentence.
/// "kidney on the left has a cyst" yields (left,kidney) and (left,cyst), so
/// word order in the sentence does not matter; the report must then place
/// each of those terms in some sentence with the same side. A stopword list
/// keeps connective/verb words out of the pairing.
fn extract_laterality_pairs(text: &str) -> Vec<LateralityPair> {
    const SIDES: [&str; 3] = ["left", "right", "bilateral"];
    let mut pairs = Vec::new();
    for sentence in text.split(|c| c == '.' || c == ';' || c == '\n') {
        let words: Vec<String> = sentence
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| word.to_ascii_lowercase())
            .collect();
        let mut sentence_sides: Vec<&str> = Vec::new();
        let mut informative: Vec<String> = Vec::new();
        for word in &words {
            if let Some(side) = SIDES.iter().find(|side| side == &word) {
                sentence_sides.push(side);
            } else if !PAIRING_STOPWORDS.contains(&word.as_str())
                // Only alphabetic terms pair with a side: numbers and units
                // ("2", "cm", "mm") are measurement noise, and warning about
                // "left 2" trains users to ignore the real swap warnings.
                && word.chars().all(|ch| ch.is_alphabetic())
            {
                informative.push(canonical_anatomy_term(word));
            }
        }
        if sentence_sides.is_empty() {
            continue;
        }
        for side in sentence_sides {
            for term in &informative {
                pairs.push(LateralityPair { side, term: term.clone() });
            }
        }
    }
    pairs
}

/// A laterality swap keeps both side words, so presence checks pass. This
/// check pairs each side with its neighbouring anatomy/lesion term in the
/// findings and requires the same pairing somewhere in the report: "left
/// renal calculus" findings cannot become "right renal calculus" silently.
/// Laterality is never auto-corrected - a mismatch is a review warning.
fn check_laterality_pairs(findings: &str, report: &str) -> Vec<String> {
    let findings_pairs = extract_laterality_pairs(findings);
    if findings_pairs.is_empty() {
        return Vec::new();
    }
    let report_pairs = extract_laterality_pairs(report);
    let mut warnings: Vec<String> = Vec::new();
    for pair in &findings_pairs {
        let intact = report_pairs
            .iter()
            .any(|candidate| candidate.side == pair.side && candidate.term == pair.term);
        if !intact {
            warnings.push(format!(
                "Dictated laterality may be altered: '{} {}' does not appear with that side in the report. Review left/right assignment.",
                pair.side, pair.term
            ));
        }
    }
    // The check is heuristic: a faithful report that distributes findings
    // across sentences can lose pairs. Cap the warnings so a burst cannot
    // bury the measurement/section warnings, and say "one or more" beyond
    // the first three so the review prompt stays readable.
    if warnings.len() > 3 {
        let extra = warnings.len() - 3;
        warnings.truncate(3);
        warnings.push(format!(
            "…and {extra} more laterality pairing(s) to review. Laterality was not verified automatically."
        ));
    }
    warnings
}

/// One clause of dictated findings: a single side, its measurements and the
/// anatomy/lesion terms named alongside them.
struct FindingClause {
    side: String,
    /// (number, unit) per measurement in the clause.
    measurements: Vec<(String, Option<String>)>,
    terms: Vec<String>,
}

/// Split text into clauses small enough to attribute a measurement to one
/// finding: sentences first, then commas, then " and " ("a 2 cm lesion in the
/// right kidney and a 3 cm nodule in the left adrenal" is two clauses).
fn split_finding_clauses(text: &str) -> Vec<String> {
    let mut clauses = Vec::new();
    for sentence in text.split(|c| c == '.' || c == ';' || c == '\n') {
        for comma_part in sentence.split(',') {
            for part in comma_part.split(" and ") {
                let part = part.trim().trim_start_matches("and ");
                if !part.is_empty() {
                    clauses.push(part.to_string());
                }
            }
        }
    }
    clauses
}

/// Parse one clause into its side, measurements and anatomy terms. Clauses
/// with no side, with more than one side (the measurement cannot be
/// attributed), or with no measurement are skipped — ambiguity must not
/// manufacture warnings.
fn parse_finding_clause(clause: &str) -> Option<FindingClause> {
    let words: Vec<String> = clause
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_ascii_lowercase())
        .collect();
    let sides: Vec<&str> = words
        .iter()
        .filter_map(|word| ["left", "right", "bilateral"].iter().find(|side| *side == word))
        .copied()
        .collect();
    if sides.len() != 1 {
        return None;
    }
    let measurements: Vec<(String, Option<String>)> = extract_measurement_tokens(clause)
        .into_iter()
        .map(|token| (token.number, token.unit))
        .collect();
    if measurements.is_empty() {
        return None;
    }
    let terms: Vec<String> = words
        .iter()
        .filter(|word| {
            !PAIRING_STOPWORDS.contains(&word.as_str())
                && word.chars().all(|ch| ch.is_alphabetic())
                && !["left", "right", "bilateral"].contains(&word.as_str())
        })
        .map(|word| canonical_anatomy_term(word))
        .collect();
    if terms.is_empty() {
        return None;
    }
    Some(FindingClause { side: sides[0].to_string(), measurements, terms })
}

/// A number's numeric value, so "2", "2.0" and "2.0" pair regardless of how
/// the report wrote the decimal.
fn numeric_value(number: &str) -> Option<f64> {
    number.parse::<f64>().ok()
}

/// Clause-level measurement validation: every dictated measurement must
/// appear in a report clause with the same side and at least one shared
/// anatomy term. Exchanging two measurements between organs ("2 cm right,
/// 3 cm left" -> "3 cm right, 2 cm left") passes the global presence check
/// but not this one. Advisory, capped like the other heuristic warnings.
fn check_measurement_association(findings: &str, report: &str) -> Vec<String> {
    let report_clauses: Vec<FindingClause> =
        split_finding_clauses(report).iter().filter_map(|c| parse_finding_clause(c)).collect();
    let mut warnings = Vec::new();
    for clause in split_finding_clauses(findings).iter().filter_map(|c| parse_finding_clause(c)) {
        for (number, unit) in &clause.measurements {
            let intact = report_clauses.iter().any(|candidate| {
                candidate.side == clause.side
                    && candidate.terms.iter().any(|term| clause.terms.contains(term))
                    && candidate.measurements.iter().any(|(report_number, report_unit)| {
                        numeric_value(report_number) == numeric_value(number)
                            && (unit.is_none() || report_unit.as_deref() == unit.as_deref())
                    })
            });
            if !intact {
                warnings.push(format!(
                    "Dictated measurement '{}' with '{}' may have moved to a different finding. Review the side and anatomy.",
                    number, clause.side
                ));
            }
        }
    }
    if warnings.len() > 3 {
        let extra = warnings.len() - 3;
        warnings.truncate(3);
        warnings.push(format!(
            "…and {extra} more measurement(s) to review against their finding."
        ));
    }
    warnings
}

// ---- Interface commands ----

/// Every report template's file name, sorted.
#[tauri::command]
#[specta::specta]
pub fn list_report_templates(app: AppHandle) -> Result<Vec<String>, String> {
    list_templates(&app)
}

/// One template's plain text and its fill-in macro fields.
#[tauri::command]
#[specta::specta]
pub fn read_report_template(app: AppHandle, name: String) -> Result<TemplateBody, String> {
    read_template_body(&app, &name)
}

/// A filled template: every macro field replaced with its value, in reading
/// order — the assembled text of the old macro popup.
#[tauri::command]
#[specta::specta]
pub fn fill_report_template(
    app: AppHandle,
    name: String,
    values: Vec<String>,
) -> Result<String, String> {
    let body = read_template_body(&app, &name)?;
    if values.len() != body.fields.len() {
        return Err(format!(
            "The template needs {} field values, {} were given.",
            body.fields.len(),
            values.len()
        ));
    }
    // A clinical choice field must be answered with one of its options: an
    // empty or off-list value (a silent default) is rejected here, not only
    // in the interface.
    for (field, value) in body.fields.iter().zip(values.iter()) {
        if let Some(options) = &field.options {
            let value = value.trim();
            if value.is_empty() {
                return Err(format!("Choose an option for [{}].", field.name));
            }
            if !options.iter().any(|option| option.eq_ignore_ascii_case(value)) {
                return Err(format!(
                    "'{value}' is not one of the options for [{}]: {}",
                    field.name,
                    options.join(", ")
                ));
            }
        }
    }
    Ok(fill_template(&body.text, &values))
}

/// The template a dictated request refers to, if any: the template picker
/// behind the "use chest template" voice command.
#[tauri::command]
#[specta::specta]
pub fn pick_report_template(app: AppHandle, query: String) -> Result<Option<String>, String> {
    let templates = list_templates(&app)?;
    // The same strict matching as auto-detection: a candidate must clear the
    // threshold and beat the runner-up by a margin, so "use CT brain template"
    // cannot silently choose between plain and contrast variants. No clear
    // match leaves the dictation in the editor as ordinary text.
    //
    // Example templates are never picked by voice (A2): their normal
    // statements are demonstrator text, not a verified patient template.
    // "use CT brain plain template" finding only the seeded EXAMPLE must
    // select nothing, leaving the dictation as ordinary text.
    let candidates: Vec<String> = templates
        .into_iter()
        .filter(|name| !is_example_template(name))
        .collect();
    Ok(pick_template_with_margin(&query, &candidates, 0.70, 0.15))
}

/// Generate a structured report from dictated findings, merged into a
/// template, with the post-processing provider's chat model.
#[tauri::command]
#[specta::specta]
pub async fn generate_report_from_template(
    app: AppHandle,
    findings: String,
    template_name: String,
) -> Result<GeneratedReport, String> {
    generate_report(&app, &findings, &template_name).await
}

/// Reveal the templates folder in the system file manager.
#[tauri::command]
#[specta::specta]
pub fn open_report_templates_folder(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = templates_dir(&app)?;
    app.opener()
        .open_path(dir.to_string_lossy().to_string(), None::<String>)
        .map_err(|error| format!("Could not open the templates folder: {error}"))
}

/// Point the template manager at another folder. An empty path returns to the
/// app data folder's own "Templates" directory.
#[tauri::command]
#[specta::specta]
pub fn change_report_templates_dir_setting(app: AppHandle, dir: String) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.report_templates_dir = dir.trim().to_string();
    crate::settings::write_settings(&app, settings);
    Ok(())
}

/// Replace the standing rules every report generation follows.
#[tauri::command]
#[specta::specta]
pub fn change_report_generation_rules_setting(app: AppHandle, rules: String) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.report_generation_rules = rules;
    crate::settings::write_settings(&app, settings);
    Ok(())
}

/// Replace the instruction appended to every report generation.
#[tauri::command]
#[specta::specta]
pub fn change_report_generation_instruction_setting(
    app: AppHandle,
    instruction: String,
) -> Result<(), String> {
    let mut settings = crate::settings::get_settings(&app);
    settings.report_generation_instruction = instruction;
    crate::settings::write_settings(&app, settings);
    Ok(())
}

/// Remove markdown that chat models add despite the rules: code fences,
/// bold markers, heading hashes.
/// Unwrap paired single-character emphasis markers (`*word*`, `_word_`),
/// keeping lone markers, pairs that span a line break, and underscore pairs
/// that do not wrap a word-like run (identifiers such as graft_stent).
fn strip_paired_marker(text: String, marker: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != marker {
            out.push(ch);
            continue;
        }
        // Collect what the marker wraps, up to a closing marker.
        let mut inner = String::new();
        let mut closed = false;
        while let Some(&next) = chars.peek() {
            if next == marker {
                chars.next();
                closed = true;
                break;
            }
            inner.push(next);
            chars.next();
        }
        let unwrappable = closed
            && !inner.contains('\n')
            && !inner.trim().is_empty()
            // Underscores wrap words only.
            && (marker != '_' || inner.chars().all(|ch| ch.is_alphanumeric()));
        if unwrappable {
            out.push_str(&inner);
        } else {
            out.push(marker);
            out.push_str(&inner);
            if closed {
                out.push(marker);
            }
        }
    }
    out
}

pub(crate) fn strip_markdown(text: &str) -> String {
    let mut out = text.trim().to_string();
    if let Some(stripped) = out.strip_prefix("```") {
        out = stripped
            .trim_start_matches(|ch: char| ch.is_alphanumeric() || ch == ' ' || ch == '\t')
            .to_string();
        if let Some(index) = out.find('\n') {
            out = out[index + 1..].to_string();
        }
    }
    if out.trim_end().ends_with("```") {
        let cut = out.trim_end().len() - 3;
        out = out[..cut].to_string();
    }
    while let Some(start) = out.find("**") {
        if let Some(end_rel) = out[start + 2..].find("**") {
            let end = start + 2 + end_rel;
            out = format!("{}{}{}", &out[..start], &out[start + 2..end], &out[end + 2..]);
        } else {
            break;
        }
    }
    // Inline code: `value` -> value.
    while let Some(start) = out.find('`') {
        if let Some(end_rel) = out[start + 1..].find('`') {
            let end = start + 1 + end_rel;
            out = format!("{}{}{}", &out[..start], &out[start + 1..end], &out[end + 1..]);
        } else {
            break;
        }
    }
    // Single-asterisk italics: *emphasis* -> emphasis. Only matched pairs
    // with no inner newline are unwrapped, so a lone asterisk (a medical
    // footmark) survives. First protect every asterisk that sits directly
    // between digits: it is a multiplication separator ("3*4*5 mm"), and
    // unwrapping the pair around "4" would silently corrupt the measurement
    // into "345 mm" (A4).
    let protected = protect_numeric_asterisks(&out);
    let unprotected = strip_paired_marker(protected, '*');
    out = restore_numeric_asterisks(unprotected);
    // Underscore italics _emphasis_ -> emphasis, but only as whole words:
    // identifiers like graft_stent keep their underscores.
    out = strip_paired_marker(out, '_');
    let mut lines = Vec::new();
    for line in out.split('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let without_hashes = trimmed.trim_start_matches('#');
        lines.push(without_hashes.trim_start());
    }
    lines.join("\n").trim().to_string()
}

/// Replace every `*` whose neighbours on both sides are digits with a
/// private-use sentinel, so emphasis stripping cannot swallow a
/// multiplication separator (A4). Also covers the middle star of `3*4*5`
/// and spaced `3 * 4` (digit, star, space, digit) forms.
fn protect_numeric_asterisks(text: &str) -> String {
    const SENTINEL: char = '\u{E8A0}'; // private use area
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (index, &ch) in chars.iter().enumerate() {
        if ch != '*' {
            out.push(ch);
            continue;
        }
        let before = chars[..index].iter().rev().find(|c| !c.is_whitespace());
        let after = chars[index + 1..].iter().find(|c| !c.is_whitespace());
        let between_digits = before.is_some_and(|c| c.is_ascii_digit())
            && after.is_some_and(|c| c.is_ascii_digit());
        out.push(if between_digits { SENTINEL } else { '*' });
    }
    out
}

/// Put the protected multiplication asterisks back.
fn restore_numeric_asterisks(text: String) -> String {
    text.replace('\u{E8A0}', "*")
}

/// Generate a structured report from dictated findings, merged into a
/// template, with the report-generation provider's chat model, then run the
/// heuristic acceptance checks.
pub async fn generate_report(
    app: &AppHandle,
    findings: &str,
    template_name: &str,
) -> Result<GeneratedReport, String> {
    let findings = findings.trim();
    if findings.is_empty() {
        return Err("Dictate or paste the findings first.".to_string());
    }
    let settings = crate::settings::get_settings(app);
    // Report generation has its own provider and model choice: a cheap model
    // can polish transcripts while a heavier one writes reports. Empty means
    // the same provider and model as AI polish.
    let provider_id = if settings.report_provider_id.trim().is_empty() {
        settings.post_process_provider_id.trim().to_string()
    } else {
        settings.report_provider_id.trim().to_string()
    };
    let provider = settings
        .post_process_providers
        .iter()
        .find(|provider| provider.id == provider_id)
        .cloned()
        .ok_or_else(|| "No provider is configured for report generation.".to_string())?;
    let model = settings
        .report_models
        .get(&provider.id)
        .or_else(|| settings.post_process_models.get(&provider.id))
        .cloned()
        .unwrap_or_default();
    if model.trim().is_empty() {
        return Err("Choose the report generation model first (Settings \u{2192} Post Process \u{2192} Report generation).".to_string());
    }
    let api_key = settings
        .post_process_api_keys
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();

    let mut warnings = Vec::new();
    let mut template_used: Option<String> = None;
    let mut template_text = String::new();
    let requested = template_name.trim();
    if !requested.is_empty() && !requested.starts_with("(Auto") && !requested.starts_with("(No") {
        let body = read_template_body(app, requested)
            .map_err(|error| format!("The template could not be read: {error}"))?;
        template_used = Some(body.name);
        template_text = body.text;
    } else {
        // Auto-detect only on a strong match, with a margin over the runner
        // up, so a similar but wrong template is not picked silently. Example
        // templates are excluded from auto-detection (A2): a report must not
        // silently adopt the seeded demonstrator's normal statements.
        let templates: Vec<String> = list_templates(app)?
            .into_iter()
            .filter(|name| !is_example_template(name))
            .collect();
        if let Some(picked) = pick_template_with_margin(findings, &templates, 0.70, 0.15) {
            match read_template_body(app, &picked) {
                Ok(body) => {
                    warnings.push(format!("Template auto-selected: {}", body.name));
                    template_used = Some(body.name);
                    template_text = body.text;
                }
                Err(error) => {
                    // Never fall back to generic generation in silence.
                    warnings.push(format!(
                        "The matched template '{picked}' could not be read ({error}); generated without one."
                    ));
                }
            }
        }
    }

    let rules = if settings.report_generation_rules.trim().is_empty() {
        default_report_rules()
    } else {
        // Custom rules are the user's style layer; the clinical safety
        // invariants of the default rules always apply below them, so no
        // custom rule set can remove "never invent/drop findings" or
        // "laterality must match" (A8).
        format!(
            "{}\n{}\n{}\n",
            settings.report_generation_rules.trim(),
            immutable_clinical_rules(),
            default_report_rules()
        )
    };
    let policy =
        UnaddressedTemplateLines::from_setting(&settings.report_unaddressed_lines);
    let instruction = settings.report_generation_instruction.trim().to_string();
    let instruction = if instruction.is_empty() {
        "Please generate the complete report by merging the dictated findings into the template structure.".to_string()
    } else {
        instruction
    };

    let system = report_system_prompt(&rules, policy);
    let user = if template_text.is_empty() {
        format!(
            "No template was selected. Write a complete, well-structured radiology report from these \
dictated findings.\n\nDictated Findings:\n{findings}\n\nInstruction: {instruction}"
        )
    } else {
        format!(
            "Template: {}\n\nTemplate Structure:\n{template_text}\n\nDictated Findings:\n\
{findings}\n\nInstruction: {instruction}",
            template_used.clone().unwrap_or_default()
        )
    };

    // Apple Intelligence is a local Swift dictation-side path with no HTTP
    // chat endpoint; report generation needs a cloud chat model.
    if provider.id == crate::settings::APPLE_INTELLIGENCE_PROVIDER_ID {
        return Err(
            "Apple Intelligence cannot generate reports. Choose a cloud provider for report generation."
                .to_string(),
        );
    }
    let disable_reasoning = matches!(provider.id.as_str(), "custom" | "openrouter");
    let reply = crate::llm_client::send_chat_completion_with_system(
        &provider,
        api_key,
        &model,
        user,
        Some(system),
        disable_reasoning,
    )
    .await
    .map_err(|error| format!("Report generation failed: {error}"))?
    .ok_or_else(|| "The model returned an empty report.".to_string())?;
    let report = strip_markdown(&strip_think_block(&reply));
    if report.is_empty() {
        return Err("The model returned an empty report.".to_string());
    }
    let template_for_check = if template_text.is_empty() {
        None
    } else {
        Some(template_text.as_str())
    };
    warnings.extend(validate_generated_report(&report, findings, template_for_check));
    Ok(GeneratedReport { report, warnings, template_used })
}

/// Remove the reasoning block some chat models prepend to their reply.
pub(crate) fn strip_think_block(text: &str) -> String {
    let mut cleaned = text.to_string();
    loop {
        let (Some(start), Some(end)) = (cleaned.find("<think>"), cleaned.find("</think>")) else {
            // An opening tag without its closing one means the output was
            // truncated mid-reasoning: everything from it on is reasoning,
            // not report, so it is removed instead of passed through (#13).
            if let Some(start) = cleaned.find("<think>") {
                cleaned.truncate(start);
            } else if let Some(stray) = cleaned.find("</think>") {
                // A stray closing tag without an opening one.
                cleaned.replace_range(stray..stray + "</think>".len(), "");
                continue;
            }
            break;
        };
        if end < start {
            // A stray closing tag ahead of any opening one: remove it and
            // keep scanning.
            cleaned.replace_range(end..end + "</think>".len(), "");
            continue;
        }
        cleaned = format!("{}{}", &cleaned[..start], &cleaned[end + "</think>".len()..]);
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_parse_and_fill() {
        let text = "CT [Region] ([contrast])\nHistory: [Clinical history]\n[Side] kidney shows [normal/abnormal] enhancement.\n[not a field because it is far too long to be one and should stay as written]";
        let fields = parse_template_fields(text);
        assert_eq!(
            fields,
            vec![
                TemplateField { name: "Region".into(), options: None },
                TemplateField { name: "contrast".into(), options: None },
                TemplateField { name: "Clinical history".into(), options: None },
                TemplateField { name: "Side".into(), options: None },
                TemplateField { name: "normal/abnormal".into(), options: Some(vec!["normal".into(), "abnormal".into()]) },
            ]
        );
        let filled = fill_template(
            text,
            &[
                "KUB".into(),
                "plain".into(),
                "trauma".into(),
                "Right".into(),
                "normal".into(),
            ],
        );
        assert!(filled.starts_with("CT KUB (plain)\nHistory: trauma\nRight kidney shows normal enhancement."));
        assert!(filled.contains("should stay as written]"));
    }

    #[test]
    fn literal_brackets_are_never_fields() {
        // References and notation stay verbatim (RD33-08).
        let text = "FDG uptake ([1], [1,2]) seen with [18F]FDG and [2023] imaging";
        assert!(parse_template_fields(text).is_empty());
        assert_eq!(fill_template(text, &[]), text);
        // So does an unmatched opening bracket: the rest of the template
        // survives it (RD33-07).
        let malformed = "[Side] kidney\n[Impression";
        assert_eq!(
            fill_template(malformed, &["Right".to_string()]),
            "Right kidney\n[Impression"
        );
        // A field is still found when it is glued to nothing.
        let fields = parse_template_fields("[Side] kidney");
        assert_eq!(fields, vec![TemplateField { name: "Side".into(), options: None }]);
    }

    #[test]
    fn prompt_policies_do_not_contradict_each_other() {
        let rules = default_report_rules();
        let keep = report_system_prompt(&rules, UnaddressedTemplateLines::KeepTemplate);
        let mark = report_system_prompt(&rules, UnaddressedTemplateLines::NotDictated);
        // KeepTemplate permits the template's unaddressed verified defaults
        // and only forbids examples/other reports.
        assert!(keep.contains("stay as written"));
        assert!(keep.contains("Never copy patient-specific content from examples"));
        assert!(keep.contains("this template's own unaddressed verified-default lines"));
        // The blanket contradiction is gone.
        assert!(!keep.contains("or the template that the dictation does not state"));
        // NotDictated marks untouched lines instead.
        assert!(mark.contains("[not dictated]"));
        assert!(!mark.contains("verified-default lines, exactly as written"));
    }

    #[test]
    fn validation_catches_changed_measurements() {
        let findings = "mass measures 5 mm";
        // "15" must not count as "5" (bounded tokens).
        let report = "mass measures 15 cm";
        let warnings = validate_generated_report(report, findings, None);
        assert!(warnings.iter().any(|warning| warning.contains("'5'")));
        // A changed unit is flagged even when the number survives.
        let warnings = validate_generated_report("mass measures 5 cm", findings, None);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("'5 mm' lost or changed"))
        );
        // A faithful report stays silent.
        assert!(validate_generated_report("mass measures 5 mm", findings, None).is_empty());
    }

    #[test]
    fn validation_catches_reordered_dimensions() {
        let findings = "lesion measures 3 x 2 cm";
        assert!(
            validate_generated_report("lesion measures 2 x 3 cm", findings, None)
                .iter()
                .any(|warning| warning.contains("3 x 2"))
        );
        assert!(
            validate_generated_report("lesion measures 3 x 2 cm", findings, None)
                .is_empty()
        );
    }

    #[test]
    fn validation_catches_lost_paragraph_spacing() {
        let template = "FINDINGS\n\nNormal study.\n\nIMPRESSION\n\nNil.";
        let findings = "small cyst";
        // All blank lines gone.
        let report = "FINDINGS\nSmall cyst.\nIMPRESSION\nNil.";
        let warnings = validate_generated_report(report, findings, Some(template));
        assert!(warnings.iter().any(|warning| warning.contains("blank line")));
        // Spacing preserved: no warning.
        let report = "FINDINGS\n\nSmall cyst.\n\nIMPRESSION\n\nNil.";
        assert!(validate_generated_report(report, findings, Some(template)).is_empty());
        // No template: no spacing check.
        assert!(validate_generated_report("FINDINGS\nSmall cyst.", findings, None).is_empty());
    }

    #[test]
    fn validation_catches_reordered_and_missing_sections() {
        let template = "HISTORY:\n\nDetail.\n\nFINDINGS:\n\nDetail.\n\nIMPRESSION-\n\nNil.";
        let findings = "small cyst";
        // Sections reordered: both present, order wrong.
        let report = "IMPRESSION-\n\nSmall cyst.\n\nHISTORY:\n\nDetail.\n\nFINDINGS:";
        let warnings = validate_generated_report(report, findings, Some(template));
        assert!(
            warnings.iter().any(|warning| warning.contains("section order")),
            "reordered sections must warn: {warnings:?}"
        );
        // A section dropped entirely.
        let report = "HISTORY:\n\nDetail.\n\nFINDINGS:\n\nSmall cyst.";
        let warnings = validate_generated_report(report, findings, Some(template));
        assert!(
            warnings.iter().any(|warning| warning.contains("'IMPRESSION-' is missing")),
            "missing section must warn: {warnings:?}"
        );
        // Order preserved, all present: no structural warnings.
        let report = "HISTORY:\n\nDetail.\n\nFINDINGS:\n\nSmall cyst.\n\nIMPRESSION-\n\nNil.";
        let warnings = validate_generated_report(report, findings, Some(template));
        assert!(
            warnings.iter().all(|warning| !warning.contains("section") && !warning.contains("blank")),
            "intact structure must not warn: {warnings:?}"
        );
        // A bare all-caps technique line ("SI UNITS", "PA AND LATERAL") is
        // not a section heading: it must not raise missing-section warnings
        // when the report integrates it as prose.
        let template = "PA AND LATERAL\n\nDetail.";
        let report = "Technique: PA and lateral chest radiograph was obtained.";
        let warnings = validate_generated_report(report, findings, Some(template));
        assert!(
            warnings.iter().all(|warning| !warning.contains("section")),
            "technique caps line must not warn as a missing section: {warnings:?}"
        );
    }

    #[test]
    fn laterality_swap_is_flagged_even_when_both_words_survive() {
        // A single dictated finding whose side flipped: both "left" and
        // "right" appear in the report, so the presence check passes, but the
        // pair check catches it.
        let findings = "left renal calculus";
        let report = "right renal calculus";
        let warnings = validate_generated_report(report, findings, None);
        assert!(
            warnings.iter().any(|warning| warning.contains("Review left/right")),
            "a swapped side must warn: {warnings:?}"
        );
        // Sides intact: no warning.
        let findings = "left renal calculus";
        let report = "There is a left renal calculus.";
        assert!(
            validate_generated_report(report, findings, None)
                .iter()
                .all(|warning| !warning.contains("Review left/right"))
        );
        // "kidney on the left" word order pairs with the term before it.
        let findings = "kidney on the left has a cyst";
        let report = "The left kidney has a cyst.";
        assert!(
            validate_generated_report(report, findings, None)
                .iter()
                .all(|warning| !warning.contains("Review left/right")),
            "post-side term must pair: {:?}",
            validate_generated_report(report, findings, None)
        );
        // Bilateral -> unilateral: "bilateral" disappeared from the report.
        let findings = "bilateral renal calculi";
        let report = "left renal calculi";
        let warnings = validate_generated_report(report, findings, None);
        assert!(
            warnings.iter().any(|warning| warning.contains("laterality 'bilateral' is missing")),
            "bilateral->unilateral must warn: {warnings:?}"
        );
    }

    #[test]
    fn percent_and_symbol_units_are_validated() {
        // "45%" now parses as a number+unit pair, so a unit substitution
        // warns (a bare-number check cannot tell % from mm).
        let findings = "stenosis is 45%";
        let warnings = validate_generated_report("stenosis is 45 mm", findings, None);
        assert!(warnings.iter().any(|warning| warning.contains("'45 %' lost or changed")));
        // Spelled-out and symbol percent are the same unit.
        assert!(validate_generated_report("stenosis is 45 percent", findings, None).is_empty());
        assert!(validate_generated_report("stenosis is 45%", findings, None).is_empty());
        // Comma grouping is normalized, not a false missing number.
        let findings = "attenuation of 1,000 HU";
        assert!(validate_generated_report("attenuation of 1000 HU", findings, None).is_empty());
        assert!(validate_generated_report("attenuation of 1,000 HU", findings, None).is_empty());
    }

    #[test]
    fn measurement_exchange_between_organs_is_flagged() {
        // Both numbers survive, both sides survive — only their assignment
        // swapped. The global presence checks pass; the clause association
        // must not.
        let findings = "A 2 cm lesion in the right kidney and a 3 cm nodule in the left adrenal.";
        let swapped = "A 2 cm lesion in the left kidney and a 3 cm nodule in the right adrenal.";
        let warnings = validate_generated_report(swapped, findings, None);
        assert!(
            warnings.iter().any(|warning| warning.contains("moved to a different finding")),
            "a measurement exchanged between organs must warn: {warnings:?}"
        );
        // A faithful report — even rephrased with a synonym — stays silent.
        let faithful = "Right renal lesion measures 2 cm. Left adrenal nodule measures 3 cm.";
        let warnings = validate_generated_report(faithful, findings, None);
        assert!(
            warnings.iter().all(|warning| !warning.contains("moved to a different finding")),
            "a faithful report must not warn: {warnings:?}"
        );
    }

    #[test]
    fn heading_punctuation_differences_do_not_warn() {
        // The same heading with different punctuation styles must match:
        // template "IMPRESSION-" vs report "IMPRESSION:" on its own line or
        // with content on the same line.
        let template = "FINDINGS:\n\nDetail.\n\nIMPRESSION-\n\nNil.";
        let report = "FINDINGS:\n\nDetail.\n\nIMPRESSION: Mild fatty liver.";
        let warnings = validate_generated_report(report, "small cyst", Some(template));
        assert!(
            warnings.iter().all(|warning| !warning.contains("is missing from the report")),
            "heading punctuation style must not warn: {warnings:?}"
        );
        // Mixed case too.
        let report = "Findings:\n\nDetail.\n\nImpression: Nil.";
        let warnings = validate_generated_report(report, "small cyst", Some(template));
        assert!(
            warnings.iter().all(|warning| !warning.contains("is missing from the report")),
            "heading case must not warn: {warnings:?}"
        );
        // A genuinely missing section still warns.
        let report = "FINDINGS:\n\nDetail.";
        let warnings = validate_generated_report(report, "small cyst", Some(template));
        assert!(warnings.iter().any(|warning| warning.contains("'IMPRESSION-' is missing")));
    }

    #[test]
    fn unterminated_think_block_is_not_passed_through() {
        // Built by concatenation so this file's own review markers cannot
        // nest inside the test source.
        let open = "<thi".to_string() + "nk>";
        let close = "</thi".to_string() + "nk>";
        // A complete block is removed.
        assert_eq!(strip_think_block(&format!("{open} reasoning {close}Report text.")), "Report text.");
        // An opening tag without its closing one means truncated output:
        // everything from it on is reasoning, not report.
        assert_eq!(strip_think_block(&format!("Report text.{open} trailing reasoning")), "Report text.");
        // A stray closing tag is removed too.
        assert_eq!(strip_think_block(&format!("Report text.{close}")), "Report text.");
        // Multiple complete blocks all go.
        assert_eq!(strip_think_block(&format!("{open} a {close}{open} b {close}Report")), "Report");
        // No markers: unchanged.
        assert_eq!(strip_think_block("Report text."), "Report text.");
    }

    #[test]
    fn renal_and_kidney_pair_as_synonyms() {
        // "renal" findings and a "kidney" report are the same anatomy:
        // no false laterality warning.
        let findings = "left renal calculus";
        let report = "There is a calculus in the left kidney.";
        let warnings = validate_generated_report(report, findings, None);
        assert!(
            warnings.iter().all(|warning| !warning.contains("Review left/right")),
            "synonym anatomy must not false-warn: {warnings:?}"
        );
    }

    #[test]
    fn blank_line_warning_shows_the_count_not_the_braces() {
        let template = "FINDINGS\n\nNormal study.\n\nIMPRESSION\n\nNil.";
        let findings = "small cyst";
        let report = "FINDINGS\nSmall cyst.\nIMPRESSION\nNil.";
        let warnings = validate_generated_report(report, findings, Some(template));
        let blank_warning = warnings
            .iter()
            .find(|warning| warning.contains("blank line"))
            .expect("the blank-line warning must exist");
        assert!(blank_warning.contains("3 blank line"));
        assert!(!blank_warning.contains("{template_blanks}"), "{blank_warning}");
    }

    #[test]
    fn multiplication_asterisks_survive_markdown_stripping() {
        assert_eq!(strip_markdown("3*4*5 mm"), "3*4*5 mm");
        assert_eq!(strip_markdown("measuring 3 * 4 * 5 mm"), "measuring 3 * 4 * 5 mm");
        assert_eq!(strip_markdown("5 * 2 cm"), "5 * 2 cm");
        // Emphasis still unwraps when no digit neighbours the marker.
        assert_eq!(strip_markdown("*emphasis* stays"), "emphasis stays");
        // A pair adjacent to digits but not between them still unwraps:
        // "*4 cm*" is emphasis around a measurement, not multiplication.
        assert_eq!(strip_markdown("size *4 cm* seen"), "size 4 cm seen");
    }

    #[test]
    fn example_templates_are_excluded_from_automatic_selection() {
        let templates = vec![
            "EXAMPLE - CT BRAIN (plain).txt".to_string(),
            "CT CHEST.txt".to_string(),
        ];
        // The voice query that scored ~0.778 against the example name must
        // pick nothing when the example is the only candidate.
        let candidates: Vec<String> = templates
            .iter()
            .filter(|name| !is_example_template(name))
            .cloned()
            .collect();
        assert!(pick_template_with_margin("use CT brain plain template", &candidates, 0.70, 0.15).is_none());
        assert!(is_example_template("EXAMPLE - CT BRAIN (plain).txt"));
        assert!(!is_example_template("CT BRAIN (plain).txt"));
    }

    #[test]
    fn docx_cell_paragraphs_keep_their_line_breaks() {
        // Two paragraphs plus an empty one inside one table cell: each is a
        // line of its own, never glued.
        let xml = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Left kidney</w:t></w:r></w:p><w:p/><w:p><w:r><w:t>Calculus</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let text = docx_xml_plain_text(xml).unwrap();
        assert!(text.contains("Left kidney"));
        assert!(text.contains("\nCalculus"), "paragraph break inside a cell must survive: {text:?}");
    }

    #[test]
    fn template_decoding_honours_bom_and_ansi() {
        // UTF-8 BOM.
        let bytes = b"\xEF\xBB\xBFCT BRAIN".to_vec();
        assert_eq!(decode_template_bytes(&bytes), "CT BRAIN");
        // UTF-16 LE with BOM.
        let text = "Hémodilution";
        let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_template_bytes(&bytes), text);
        // UTF-16 BE with BOM.
        let mut bytes: Vec<u8> = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_template_bytes(&bytes), text);
        // ANSI/CP1252 without BOM: é = 0xE9, and the specials range uses
        // the CP1252 table — a typographic apostrophe (0x92) and en dash
        // (0x96) decode as real characters, not Latin-1 control garbage.
        let bytes: Vec<u8> = vec![b'C', 0xE9, b'c', b'o', b'e', b'u', b'r'];
        assert_eq!(decode_template_bytes(&bytes), "C\u{e9}coeur");
        // True CP1252: 0x91 = right single quote (the Windows smart
        // apostrophe), 0x96 = em dash, 0x95 = en dash.
        assert_eq!(
            decode_template_bytes(&[b'k', b'i', b'd', b'n', b'e', 0x91, b's', b' ', 0x96]),
            "kidne\u{2019}s \u{2014}"
        );
        assert_eq!(decode_template_bytes(&[0x95]), "\u{2013}");
    }

    #[test]
    fn markdown_italics_and_inline_code_are_stripped() {
        assert_eq!(strip_markdown("*emphasis* stays"), "emphasis stays");
        assert_eq!(strip_markdown("_italic_ word"), "italic word");
        // Identifiers and lone markers survive.
        assert_eq!(strip_markdown("graft_stent marker"), "graft_stent marker");
        assert_eq!(strip_markdown("5 * 2 asterisk"), "5 * 2 asterisk");
        assert_eq!(strip_markdown("code `value` here"), "code value here");
        // **bold** still unwraps.
        assert_eq!(strip_markdown("**bold** text"), "bold text");
    }

    #[test]
    fn rtf_codepage_and_surrogate_escapes_decode() {
        // CP1252 accents and symbols.
        assert!(strip_rtf_markup("\\'e9crit \\'b5 \\'b1").contains("\u{e9}crit \u{b5} \u{b1}"));
        // A surrogate pair becomes one character. RTF \u takes signed decimal
        // code units: 0xD83D = 55357 and 0xDE80 = 56960.
        assert!(
            strip_rtf_markup("\\u55357?\\u56960?").contains("\u{1f680}")
        );
        // Raw CR/LF between control words is noise, not text.
        assert_eq!(
            strip_rtf_markup("{\\rtf1\\ansi\r\nCT\\par\r\nBRAIN}"),
            "CT\nBRAIN"
        );
    }

    #[test]
    fn strict_auto_pick_requires_a_margin() {
        let templates = vec![
            "CT BRAIN (plain).txt".to_string(),
            "CT BRAIN (contrast).txt".to_string(),
        ];
        // Two near-identical candidates with no margin: no auto-pick.
        assert_eq!(
            pick_template_with_margin("ct brain plain", &templates, 0.70, 0.15),
            Some("CT BRAIN (plain).txt".to_string())
        );
        assert_eq!(
            pick_template_with_margin("ct brain", &templates, 0.70, 0.15),
            None
        );
        // A contained name still wins outright.
        assert_eq!(
            pick_template_with_margin("use the CT BRAIN (plain) study", &templates, 0.70, 0.15),
            Some("CT BRAIN (plain).txt".to_string())
        );
    }

    #[test]
    fn template_query_and_picking() {
        let templates = vec![
            "CT BRAIN (plain).txt".to_string(),
            "CT KUB.docx".to_string(),
            "US ABDOMEN.docx".to_string(),
        ];
        // The name inside the dictation wins.
        assert_eq!(
            pick_template("load CT KUB template", &templates),
            Some("CT KUB.docx".to_string())
        );
        // A close-but-not-contained name still matches.
        assert_eq!(
            pick_template("use the ct brain plain", &templates),
            Some("CT BRAIN (plain).txt".to_string())
        );
        // Nothing similar enough stays unmatched.
        assert_eq!(pick_template("open the chest xray", &templates), None);
        // Separators normalize: underscores read as spaces.
        assert_eq!(
            pick_template("CT_KUB.docx please", &templates),
            Some("CT KUB.docx".to_string())
        );
    }

    #[test]
    fn html_and_rtf_templates_reduce_to_text() {
        // Block tags end lines; bold markup drops without a trace.
        assert_eq!(strip_html_tags("<p>CT <b>BRAIN</b></p>"), "\nCT BRAIN\n");
        // A lone "<" stays literal; entities decode.
        assert_eq!(strip_html_tags("lesion &lt; 5 mm"), "lesion < 5 mm");
        assert_eq!(strip_html_tags("size &#8804; 2 cm &#x2265; 1 cm"), "size \u{2264} 2 cm \u{2265} 1 cm");
        // Script contents never reach the template.
        assert_eq!(strip_html_tags("<script>noise()</script>CT"), "CT");
        // RTF layout and escapes survive.
        let rtf = "{\\rtf1\\ansi CT \\par BRAIN \\u8804? 2 cm \\tab x}";
        assert!(strip_rtf_markup(rtf).contains("CT \nBRAIN"));
        assert!(strip_rtf_markup(rtf).contains("\u{2264} 2 cm"));
        assert!(strip_rtf_markup(rtf).contains("\tx"));
        // Destination groups (font tables) drop entirely.
        let with_fonts = "{\\fonttbl{\\f0 Arial;}}CT";
        assert_eq!(strip_rtf_markup(with_fonts), "CT");
    }

    #[test]
    fn docx_body_flattens_paragraphs_and_tables() {
        let xml = "<w:document><w:body>\
                   <w:p><w:r><w:t>CT BRAIN (plain)</w:t><w:br/><w:tab/><w:t>layout</w:t></w:r></w:p>\
                   <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Region</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Region</w:t></w:r></w:p></w:tc></w:tr></w:tbl>\
                   <w:p/>\
                   <w:p><w:r><w:t>IMPRESSION-</w:t></w:r></w:p>\
                   </w:body></w:document>";
        // Hard break, tab, repeated cells and blank paragraphs all survive.
        assert_eq!(
            docx_xml_plain_text(xml).unwrap(),
            "CT BRAIN (plain)\n\tlayout\nRegion | Region\n\nIMPRESSION-"
        );
    }

    #[test]
    fn docx_body_rejects_malformed_xml() {
        assert!(docx_xml_plain_text("<w:broken").is_err());
    }

    #[test]
    fn markdown_is_stripped_from_reports() {
        assert_eq!(
            strip_markdown("```\n**CT BRAIN**: impression\n```"),
            "CT BRAIN: impression"
        );
        assert_eq!(strip_markdown("### Heading\nBody **bold**."), "Heading\nBody bold.");
        assert_eq!(strip_think_block("<think>reasoning</think>Report"), "Report");
    }
}
