//! Knowledge folders: point the app at a folder (a NAS share, a documents
//! folder…), it reads the documents, and the assistant can then quote them.
//! Text is split into chunks, each chunk gets an embedding vector from a small
//! local model, and questions are matched to chunks by cosine similarity.
use crate::{ollama, store};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Mutex};

const TEXT_EXT: &[&str] = &["txt", "md", "markdown", "csv", "tsv", "json", "log", "rst", "yml", "yaml", "xml", "ini", "tex", "rtf"];
/// Spreadsheets, read sheet by sheet.
const SHEET_EXT: &[&str] = &["xlsx", "xlsm", "xls", "ods"];
/// Office files that are zip archives of XML: (extension, files inside holding the text, paragraph end tag).
const ZIPPED: &[(&str, &str, &str)] = &[("docx", "word/document.xml", "</w:p>"), ("pptx", "ppt/slides/slide", "</a:p>"), ("odt", "content.xml", "</text:p>"), ("odp", "content.xml", "</text:p>")];
const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_FILES: usize = 20_000;
const CHUNK_CHARS: usize = 1400;
const CHUNK_OVERLAP: usize = 200;
const SKIP_DIRS: &[&str] = &["node_modules", "#recycle", "@eaDir", "$RECYCLE.BIN", "System Volume Information"];
/// Passages scoring below this are not similar enough to be worth quoting.
const MIN_SIMILARITY: f32 = 0.5;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Source {
    pub id: String,
    pub path: String,
    pub name: String,
    pub enabled: bool,
    pub files: usize,
    pub chunks: usize,
    pub indexed_at: Option<String>,
    pub error: Option<String>,
    /// Files that could not be read, as (file, reason).
    pub skipped: Vec<(String, String)>,
}

/// Progress of a folder being read.
#[derive(Clone, Default)]
pub struct Job {
    pub phase: String,
    pub done: u64,
    pub total: u64,
    pub current: String,
}

#[derive(Serialize, Deserialize, Default)]
struct IndexMeta {
    embed_model: String,
    dim: usize,
    /// (path, "size:modified") per file; unchanged files are not re-read.
    files: Vec<(String, String)>,
    /// (index into `files`, text) per chunk.
    chunks: Vec<(usize, String)>,
}

struct Index {
    meta: IndexMeta,
    /// All chunk vectors, flattened; each is unit length.
    vectors: Vec<f32>,
}

static JOBS: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(Default::default);
static CACHE: LazyLock<Mutex<HashMap<String, Arc<Index>>>> = LazyLock::new(Default::default);

pub struct Hit {
    pub file: String,
    pub text: String,
}

pub fn sources() -> Vec<Source> {
    store::read("knowledge/sources.json").unwrap_or_default()
}

fn save_sources(list: &[Source]) {
    let _ = store::write("knowledge/sources.json", &list);
}

fn update_source(id: &str, change: impl FnOnce(&mut Source)) {
    let mut list = sources();
    if let Some(source) = list.iter_mut().find(|s| s.id == id) {
        change(source);
        save_sources(&list);
    }
}

pub fn job(id: &str) -> Option<Job> {
    JOBS.lock().unwrap().get(id).cloned()
}

fn set_job(id: &str, change: impl FnOnce(&mut Job)) {
    if let Some(job) = JOBS.lock().unwrap().get_mut(id) {
        change(job);
    }
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// True for the kinds of file the app can read text from.
pub fn supported(path: &Path) -> bool {
    let ext = extension(path);
    TEXT_EXT.contains(&ext.as_str()) || SHEET_EXT.contains(&ext.as_str()) || ZIPPED.iter().any(|z| z.0 == ext) || matches!(ext.as_str(), "pdf" | "html" | "htm")
}

pub fn strip_tags(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut inside = false;
    for c in markup.chars() {
        match c {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&nbsp;", " ")
}

/// The readable text of a document, whatever its format.
pub fn extract_text(path: &Path) -> Result<String, String> {
    match extension(path).as_str() {
        "pdf" => {
            // The PDF library can panic on malformed files; contain that.
            let owned = path.to_path_buf();
            std::panic::catch_unwind(move || pdf_extract::extract_text(&owned))
                .map_err(|_| "unreadable PDF".to_string())?
                .map_err(|e| e.to_string())
        }
        ext if ZIPPED.iter().any(|z| z.0 == ext) => {
            // Word, PowerPoint and OpenDocument files are zip archives; the text is in XML inside.
            let (_, inside, paragraph_end) = ZIPPED.iter().find(|z| z.0 == ext).unwrap();
            let file = fs::File::open(path).map_err(|e| e.to_string())?;
            let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
            let mut names: Vec<String> = archive.file_names().filter(|n| n.starts_with(inside) && n.ends_with(".xml")).map(String::from).collect();
            // Slides in their order: slide2 before slide10.
            names.sort_by_key(|n| (n.len(), n.clone()));
            let mut text = String::new();
            for name in names {
                let mut xml = String::new();
                archive.by_name(&name).map_err(|e| e.to_string())?.read_to_string(&mut xml).map_err(|e| e.to_string())?;
                text.push_str(&strip_tags(&xml.replace(paragraph_end, "\n").replace("<w:tab/>", "\t").replace("<w:br/>", "\n")));
                text.push('\n');
            }
            Ok(text)
        }
        ext if SHEET_EXT.contains(&ext) => {
            use calamine::Reader;
            let mut workbook = calamine::open_workbook_auto(path).map_err(|e| e.to_string())?;
            let mut text = String::new();
            for sheet in workbook.sheet_names().to_vec() {
                let Ok(range) = workbook.worksheet_range(&sheet) else { continue };
                text.push_str(&format!("Sheet: {sheet}\n"));
                for row in range.rows() {
                    let cells: Vec<String> = row.iter().map(|cell| cell.to_string()).collect();
                    // Skip rows with nothing in them.
                    if cells.iter().any(|c| !c.trim().is_empty()) {
                        text.push_str(cells.join("\t").trim_end());
                        text.push('\n');
                    }
                }
                text.push('\n');
            }
            Ok(text)
        }
        "html" | "htm" => {
            let raw = String::from_utf8_lossy(&fs::read(path).map_err(|e| e.to_string())?).to_string();
            let script = regex::Regex::new(r"(?is)<(script|style)\b.*?</(script|style)>").unwrap();
            Ok(strip_tags(&script.replace_all(&raw, " ")))
        }
        _ => Ok(String::from_utf8_lossy(&fs::read(path).map_err(|e| e.to_string())?).to_string()),
    }
}

/// Split text into overlapping pieces, cutting at paragraph or sentence ends
/// where possible.
pub fn chunk_text(text: &str) -> Vec<String> {
    let spaces = regex::Regex::new(r"[ \t]+").unwrap();
    let blank_lines = regex::Regex::new(r"\n{3,}").unwrap();
    let text = text.replace('\r', "");
    let clean = spaces.replace_all(&text, " ");
    let clean = blank_lines.replace_all(&clean, "\n\n");
    let chars: Vec<char> = clean.trim().chars().collect();

    let mut chunks = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + CHUNK_CHARS).min(chars.len());
        if end < chars.len() {
            let window = &chars[start..end];
            let cut = (CHUNK_CHARS / 2..window.len().saturating_sub(1))
                .rev()
                .find(|&i| window[i] == '\n' || (window[i] == '.' && window[i + 1] == ' '));
            if let Some(cut) = cut {
                end = start + cut + 1;
            }
        }
        let piece: String = chars[start..end].iter().collect();
        if piece.trim().chars().count() > 40 {
            chunks.push(piece.trim().to_string());
        }
        if end >= chars.len() {
            break;
        }
        start = end - CHUNK_OVERLAP;
    }
    chunks
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        // An unreadable folder (permissions) is skipped; the rest carries on.
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if supported(&path) {
                found.push(path);
                if found.len() >= MAX_FILES {
                    return found;
                }
            }
        }
    }
    found
}

fn load_index(id: &str) -> Option<Arc<Index>> {
    if let Some(index) = CACHE.lock().unwrap().get(id) {
        return Some(index.clone());
    }
    let meta: IndexMeta = store::read(&format!("knowledge/{id}.json"))?;
    let bytes = fs::read(store::file(&format!("knowledge/{id}.vec"))).unwrap_or_default();
    let vectors = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let index = Arc::new(Index { meta, vectors });
    CACHE.lock().unwrap().insert(id.to_string(), index.clone());
    Some(index)
}

fn normalise(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter_mut().for_each(|x| *x /= norm);
    v
}

/// Make sure the small search model is installed, downloading it if needed.
fn ensure_embed_model(id: &str) -> Result<String, String> {
    let model = store::settings().embed_model;
    let installed = ollama::list()?;
    if installed.iter().any(|m| m.name == model || m.name == format!("{model}:latest")) {
        return Ok(model);
    }
    set_job(id, |j| j.phase = "Downloading the search model".into());
    ollama::pull(&model, &AtomicBool::new(false), |done, total, _| {
        set_job(id, |j| {
            j.done = done;
            j.total = total;
        })
    })?;
    Ok(model)
}

fn index_source(source: &Source) -> Result<(), String> {
    let id = source.id.as_str();
    let root = Path::new(&source.path);
    if !root.is_dir() {
        return Err("Folder not reachable. If it is on a NAS, check that the share is connected.".into());
    }
    let model = ensure_embed_model(id)?;
    set_job(id, |j| {
        j.phase = "Looking for documents".into();
        j.done = 0;
        j.total = 0;
    });
    let files = walk(root);

    // Reuse the chunks of files that have not changed since the last run.
    let previous = load_index(id).filter(|p| p.meta.embed_model == model && p.meta.dim > 0);
    let mut reusable: HashMap<&str, (&str, Vec<usize>)> = HashMap::new();
    if let Some(prev) = &previous {
        for (i, (file_index, _)) in prev.meta.chunks.iter().enumerate() {
            let (path, stamp) = &prev.meta.files[*file_index];
            reusable.entry(path.as_str()).or_insert((stamp.as_str(), Vec::new())).1.push(i);
        }
    }

    let mut meta = IndexMeta { embed_model: model.clone(), ..Default::default() };
    let mut vectors: Vec<f32> = Vec::new();
    let mut skipped = Vec::new();
    set_job(id, |j| {
        j.phase = "Reading documents".into();
        j.total = files.len() as u64;
    });

    for file in &files {
        let shown = file.strip_prefix(root).unwrap_or(file).to_string_lossy().to_string();
        set_job(id, |j| j.current = shown.clone());
        let path_text = file.to_string_lossy().to_string();

        let outcome = (|| -> Result<(), String> {
            let stat = fs::metadata(file).map_err(|e| e.to_string())?;
            if stat.len() > MAX_FILE_BYTES {
                return Err("larger than 25 MB".into());
            }
            let modified = stat.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            let stamp = format!("{}:{modified}", stat.len());
            let file_index = meta.files.len();

            if let (Some(prev), Some((old_stamp, chunk_ids))) = (&previous, reusable.get(path_text.as_str())) {
                if *old_stamp == stamp {
                    meta.files.push((path_text.clone(), stamp));
                    for &i in chunk_ids {
                        meta.chunks.push((file_index, prev.meta.chunks[i].1.clone()));
                        vectors.extend_from_slice(&prev.vectors[i * prev.meta.dim..(i + 1) * prev.meta.dim]);
                    }
                    return Ok(());
                }
            }

            let chunks = chunk_text(&extract_text(file)?);
            if chunks.is_empty() {
                return Err("no readable text (a scanned image?)".into());
            }
            let name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
            let mut embedded = Vec::with_capacity(chunks.len());
            for batch in chunks.chunks(16) {
                let input: Vec<String> = batch.iter().map(|c| format!("search_document: {name}\n{c}")).collect();
                embedded.extend(ollama::embed(&model, &input)?);
            }
            if embedded.len() != chunks.len() {
                return Err("the search model returned an incomplete result".into());
            }
            meta.files.push((path_text.clone(), stamp));
            for (text, vector) in chunks.into_iter().zip(embedded) {
                meta.dim = vector.len();
                meta.chunks.push((file_index, text));
                vectors.extend(normalise(vector));
            }
            Ok(())
        })();
        if let Err(reason) = outcome {
            skipped.push((shown, reason.chars().take(120).collect()));
        }
        set_job(id, |j| j.done += 1);
    }

    store::write(&format!("knowledge/{id}.json"), &meta)?;
    let bytes: Vec<u8> = vectors.iter().flat_map(|v| v.to_le_bytes()).collect();
    fs::write(store::file(&format!("knowledge/{id}.vec")), bytes).map_err(|e| e.to_string())?;

    let (file_count, chunk_count) = (meta.files.len(), meta.chunks.len());
    CACHE.lock().unwrap().insert(id.to_string(), Arc::new(Index { meta, vectors }));
    update_source(id, |s| {
        s.files = file_count;
        s.chunks = chunk_count;
        s.skipped = skipped;
        s.indexed_at = Some(chrono::Local::now().format("%Y-%m-%d %H:%M").to_string());
        s.error = None;
    });
    Ok(())
}

/// Read (or re-read) a folder in the background. `wake` is called whenever
/// there is progress to show.
pub fn start_indexing(id: &str, wake: impl Fn() + Send + 'static) {
    let Some(source) = sources().into_iter().find(|s| s.id == id) else { return };
    {
        let mut jobs = JOBS.lock().unwrap();
        if jobs.contains_key(id) {
            return;
        }
        jobs.insert(id.to_string(), Job { phase: "Starting".into(), ..Default::default() });
    }
    std::thread::spawn(move || {
        if let Err(error) = index_source(&source) {
            update_source(&source.id, |s| s.error = Some(error));
        }
        JOBS.lock().unwrap().remove(&source.id);
        wake();
    });
}

pub fn add_source(folder: &str) -> Result<Source, String> {
    let path = PathBuf::from(folder.trim());
    if folder.trim().is_empty() || !path.is_dir() {
        return Err("That folder does not exist or is not reachable from this PC.".into());
    }
    let path_text = path.to_string_lossy().to_string();
    let mut list = sources();
    if list.iter().any(|s| s.path == path_text) {
        return Err("This folder has already been added.".into());
    }
    let source = Source {
        id: format!("{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff),
        name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path_text.clone()),
        path: path_text,
        enabled: true,
        ..Default::default()
    };
    list.push(source.clone());
    save_sources(&list);
    Ok(source)
}

pub fn remove_source(id: &str) {
    save_sources(&sources().into_iter().filter(|s| s.id != id).collect::<Vec<_>>());
    store::remove(&format!("knowledge/{id}.json"));
    store::remove(&format!("knowledge/{id}.vec"));
    CACHE.lock().unwrap().remove(id);
}

pub fn set_enabled(id: &str, enabled: bool) {
    update_source(id, |s| s.enabled = enabled);
}

/// Best-matching passages across all enabled folders.
pub fn search(query: &str, limit: usize) -> Result<Vec<Hit>, String> {
    let active: Vec<Source> = sources().into_iter().filter(|s| s.enabled && s.chunks > 0).collect();
    if active.is_empty() {
        return Ok(Vec::new());
    }
    let model = store::settings().embed_model;
    let q = normalise(ollama::embed(&model, &[format!("search_query: {query}")])?.into_iter().next().unwrap_or_default());

    let mut scored: Vec<(f32, Hit)> = Vec::new();
    for source in &active {
        let Some(index) = load_index(&source.id) else { continue };
        if index.meta.embed_model != model || index.meta.dim != q.len() {
            continue; // read with a different search model; needs an update
        }
        for (i, (file_index, text)) in index.meta.chunks.iter().enumerate() {
            let vector = &index.vectors[i * index.meta.dim..(i + 1) * index.meta.dim];
            let similarity: f32 = vector.iter().zip(&q).map(|(a, b)| a * b).sum();
            if similarity >= MIN_SIMILARITY {
                scored.push((similarity, Hit { file: index.meta.files[*file_index].0.clone(), text: text.clone() }));
            }
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(scored.into_iter().take(limit).map(|(_, hit)| hit).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_chunk() {
        let chunks = chunk_text("The invoice for October is due on the 15th of November, payable by bank transfer.");
        assert_eq!(chunks.len(), 1);
    }

    #[test]
    fn long_text_is_split_with_overlap_and_nothing_lost() {
        let sentence = "The quarterly report covers revenue, costs and staffing in detail. ";
        let text = sentence.repeat(80);
        let chunks = chunk_text(&text);
        assert!(chunks.len() > 2);
        assert!(chunks.iter().all(|c| c.chars().count() <= CHUNK_CHARS));
        // Each chunk ends at a sentence boundary rather than mid-word.
        assert!(chunks[..chunks.len() - 1].iter().all(|c| c.ends_with('.')));
    }

    #[test]
    fn handles_accented_text_without_panicking() {
        let text = "Réunion prévue à l'hôtel — détails à confirmer avec l'équipe. ".repeat(60);
        assert!(!chunk_text(&text).is_empty());
    }

    /// Write a zip archive (the container of Office files) from (name, content) pairs.
    fn office_file(path: &Path, parts: &[(&str, &str)]) {
        use std::io::Write;
        let mut archive = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, content) in parts {
            archive.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            archive.write_all(content.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
    }

    #[test]
    fn word_powerpoint_and_excel_files_are_read() {
        let dir = std::env::temp_dir().join(format!("localpilot-office-test-{}", rand::random::<u32>()));
        fs::create_dir_all(&dir).unwrap();

        office_file(&dir.join("letter.docx"), &[("word/document.xml", "<w:document><w:body><w:p><w:r><w:t>Dear Karim,</w:t></w:r></w:p><w:p><w:r><w:t>Rent &amp; charges are due Friday.</w:t></w:r></w:p></w:body></w:document>")]);
        let letter = extract_text(&dir.join("letter.docx")).unwrap();
        assert!(letter.contains("Dear Karim,") && letter.contains("Rent & charges are due Friday."), "{letter}");

        // Slides come out in order, including past slide 9.
        let slide = |text: &str| format!("<p:sld><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:sld>");
        office_file(&dir.join("deck.pptx"), &[("ppt/slides/slide10.xml", &slide("Closing remarks")), ("ppt/slides/slide2.xml", &slide("Quarterly results")), ("ppt/slides/_rels/slide2.xml.rels", "<x/>")]);
        let deck = extract_text(&dir.join("deck.pptx")).unwrap();
        assert!(deck.find("Quarterly results").unwrap() < deck.find("Closing remarks").unwrap(), "{deck}");

        office_file(
            &dir.join("budget.xlsx"),
            &[
                ("[Content_Types].xml", r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
                ("_rels/.rels", r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
                ("xl/workbook.xml", r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
                ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
                ("xl/worksheets/sheet1.xml", r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Rent</t></is></c><c r="B2"><v>2350</v></c></row></sheetData></worksheet>"#),
            ],
        );
        let budget = extract_text(&dir.join("budget.xlsx")).unwrap();
        assert!(budget.contains("Sheet: Budget") && budget.contains("Item\tAmount") && budget.contains("Rent\t2350"), "{budget}");

        for name in ["letter.docx", "deck.pptx", "budget.xlsx", "notes.ODT", "data.csv"] {
            assert!(supported(Path::new(name)), "{name}");
        }
        assert!(!supported(Path::new("song.mp3")));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn tags_are_stripped_and_entities_decoded() {
        assert_eq!(strip_tags("<p>Fish &amp; chips</p>").trim(), "Fish & chips");
    }
}
