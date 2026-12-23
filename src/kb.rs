//! 本地知识库（RAG）：导入文档 → 抽取文字 → 切块 → （可选）嵌入向量 → 混合检索。
//!
//! - 支持 TXT / Markdown / 代码 / CSV / JSON / HTML / DOCX / PPTX / XLSX / PDF。
//! - 检索 = BM25 关键词（中文按二元组切词）+ 余弦相似度（有嵌入向量时）。
//! - 没有嵌入模型时只用关键词检索，仍然可以工作。
//! - 所有资料只保存在本机的数据目录里。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Embedder<'a> = &'a dyn Fn(&[String]) -> Result<Vec<Vec<f32>>, String>;

const CHUNK_CHARS: usize = 700;
const CHUNK_OVERLAP: usize = 120;
const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KbFile {
    pub id: String,
    pub name: String,
    pub path: String,
    pub chunks: usize,
    pub chars: usize,
    pub added_at: u64,
    #[serde(default)]
    pub embedded: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeBase {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    #[serde(default)]
    pub files: Vec<KbFile>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Chunk {
    file_id: String,
    name: String,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vector: Option<Vec<f32>>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KbHit {
    pub kb_id: String,
    pub kb_name: String,
    pub file_id: String,
    pub name: String,
    pub text: String,
    pub score: f32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddReport {
    pub added: Vec<String>,
    pub skipped: Vec<String>,
}

pub struct KbStore {
    root: PathBuf,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn new_id(prefix: &str) -> String {
    let mut bytes = [0u8; 6];
    let _ = getrandom::getrandom(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}{}{hex}", now_ms() % 100_000_000)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl KbStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.json")
    }

    fn chunks_path(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("知识库 ID 无效".to_string());
        }
        Ok(self.root.join(format!("{id}.chunks.json")))
    }

    pub fn list(&self) -> Result<Vec<KnowledgeBase>, String> {
        match fs::read_to_string(self.index_path()) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("知识库索引损坏：{e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(format!("读取知识库索引失败：{e}")),
        }
    }

    fn save_list(&self, list: &[KnowledgeBase]) -> Result<(), String> {
        fs::create_dir_all(&self.root).map_err(|e| format!("创建知识库目录失败：{e}"))?;
        let tmp = self.root.join("index.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(list).unwrap_or_default())
            .map_err(|e| format!("保存知识库索引失败：{e}"))?;
        fs::rename(&tmp, self.index_path()).map_err(|e| format!("保存知识库索引失败：{e}"))
    }

    fn load_chunks(&self, id: &str) -> Result<Vec<Chunk>, String> {
        match fs::read(self.chunks_path(id)?) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("知识库数据损坏：{e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(format!("读取知识库数据失败：{e}")),
        }
    }

    fn save_chunks(&self, id: &str, chunks: &[Chunk]) -> Result<(), String> {
        fs::create_dir_all(&self.root).map_err(|e| format!("创建知识库目录失败：{e}"))?;
        let path = self.chunks_path(id)?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(chunks).unwrap_or_default())
            .map_err(|e| format!("保存知识库数据失败：{e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("保存知识库数据失败：{e}"))
    }

    pub fn create(&self, name: &str) -> Result<KnowledgeBase, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("知识库名字不能为空，且不超过 60 个字".to_string());
        }
        let mut list = self.list()?;
        let kb = KnowledgeBase { id: new_id("kb"), name: name.to_string(), created_at: now_ms(), files: Vec::new() };
        list.push(kb.clone());
        self.save_list(&list)?;
        Ok(kb)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("知识库名字不能为空，且不超过 60 个字".to_string());
        }
        let mut list = self.list()?;
        let kb = list.iter_mut().find(|k| k.id == id).ok_or("找不到这个知识库")?;
        kb.name = name.to_string();
        self.save_list(&list)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut list = self.list()?;
        list.retain(|k| k.id != id);
        self.save_list(&list)?;
        let path = self.chunks_path(id)?;
        if path.exists() {
            fs::remove_file(path).map_err(|e| format!("删除知识库数据失败：{e}"))?;
        }
        Ok(())
    }

    pub fn remove_file(&self, id: &str, file_id: &str) -> Result<(), String> {
        let mut list = self.list()?;
        let kb = list.iter_mut().find(|k| k.id == id).ok_or("找不到这个知识库")?;
        kb.files.retain(|f| f.id != file_id);
        let mut chunks = self.load_chunks(id)?;
        chunks.retain(|c| c.file_id != file_id);
        self.save_chunks(id, &chunks)?;
        self.save_list(&list)
    }

    /// 导入文件（或文件夹里的全部支持的文件）。同一路径再次导入会替换旧内容。
    pub fn add_paths(&self, id: &str, paths: &[PathBuf], embed: Option<Embedder>) -> Result<AddReport, String> {
        let mut list = self.list()?;
        let kb_index = list.iter().position(|k| k.id == id).ok_or("找不到这个知识库")?;
        let mut chunks = self.load_chunks(id)?;
        let mut report = AddReport { added: Vec::new(), skipped: Vec::new() };
        let mut files = Vec::new();
        for path in paths {
            collect_files(path, &mut files, 0);
        }
        for path in files {
            let display = path.display().to_string();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| display.clone());
            let text = match extract_text(&path) {
                Ok(text) if !text.trim().is_empty() => text,
                Ok(_) => {
                    report.skipped.push(format!("{name}：没有可读的文字"));
                    continue;
                }
                Err(error) => {
                    report.skipped.push(format!("{name}：{error}"));
                    continue;
                }
            };
            let pieces = chunk_text(&text, CHUNK_CHARS, CHUNK_OVERLAP);
            let vectors = match embed {
                Some(embed) => {
                    let mut all = Vec::with_capacity(pieces.len());
                    let mut failed = None;
                    for batch in pieces.chunks(16) {
                        let inputs: Vec<String> = batch.iter().map(|p| format!("{name}\n{p}")).collect();
                        match embed(&inputs) {
                            Ok(v) if v.len() == batch.len() => all.extend(v),
                            Ok(_) => { failed = Some("嵌入数量不一致".to_string()); break; }
                            Err(e) => { failed = Some(e); break; }
                        }
                    }
                    if let Some(e) = failed { report.skipped.push(format!("{name}：嵌入失败，改用关键词检索（{e}）")); None } else { Some(all) }
                }
                None => None,
            };
            // 替换同一路径的旧文件
            let kb = &mut list[kb_index];
            if let Some(old) = kb.files.iter().find(|f| f.path == display).map(|f| f.id.clone()) {
                kb.files.retain(|f| f.id != old);
                chunks.retain(|c| c.file_id != old);
            }
            let file_id = new_id("f");
            let embedded = vectors.is_some();
            for (i, piece) in pieces.iter().enumerate() {
                chunks.push(Chunk {
                    file_id: file_id.clone(),
                    name: name.clone(),
                    text: piece.clone(),
                    vector: vectors.as_ref().and_then(|v| v.get(i).cloned()),
                });
            }
            kb.files.push(KbFile { id: file_id, name: name.clone(), path: display, chunks: pieces.len(), chars: text.chars().count(), added_at: now_ms(), embedded });
            report.added.push(name);
        }
        self.save_chunks(id, &chunks)?;
        self.save_list(&list)?;
        Ok(report)
    }

    /// 重新导入原文件（文件改过后刷新）。
    pub fn refresh(&self, id: &str, embed: Option<Embedder>) -> Result<AddReport, String> {
        let list = self.list()?;
        let kb = list.iter().find(|k| k.id == id).ok_or("找不到这个知识库")?;
        let paths: Vec<PathBuf> = kb.files.iter().map(|f| PathBuf::from(&f.path)).filter(|p| p.exists()).collect();
        self.add_paths(id, &paths, embed)
    }

    /// 在若干知识库里检索最相关的 k 段。
    pub fn search(&self, ids: &[String], query: &str, k: usize, query_vector: Option<&[f32]>) -> Result<Vec<KbHit>, String> {
        let list = self.list()?;
        let query_terms = tokenize(query);
        let mut hits = Vec::new();
        for kb in list.iter().filter(|kb| ids.iter().any(|id| id == &kb.id)) {
            let chunks = self.load_chunks(&kb.id)?;
            if chunks.is_empty() {
                continue;
            }
            let docs: Vec<Vec<String>> = chunks.iter().map(|c| tokenize(&format!("{} {}", c.name, c.text))).collect();
            let lexical = bm25(&query_terms, &docs);
            let max_lex = lexical.iter().cloned().fold(0.0f32, f32::max);
            for (i, chunk) in chunks.iter().enumerate() {
                let lex = if max_lex > 0.0 { lexical[i] / max_lex } else { 0.0 };
                let sem = match (query_vector, &chunk.vector) {
                    (Some(q), Some(v)) => Some(crate::openai::cosine(q, v)),
                    _ => None,
                };
                let score = match sem {
                    Some(s) => 0.7 * s + 0.3 * lex,
                    None => lex,
                };
                if score > 0.05 {
                    hits.push(KbHit { kb_id: kb.id.clone(), kb_name: kb.name.clone(), file_id: chunk.file_id.clone(), name: chunk.name.clone(), text: chunk.text.clone(), score });
                }
            }
        }
        hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        hits.truncate(k.clamp(1, 20));
        Ok(hits)
    }
}

fn supported_extension(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(
        ext.as_str(),
        "txt" | "md" | "markdown" | "csv" | "tsv" | "json" | "jsonl" | "yaml" | "yml" | "toml" | "ini" | "log" | "xml" | "html" | "htm"
            | "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "java" | "kt" | "go" | "c" | "h" | "cpp" | "hpp" | "cs" | "rb" | "php" | "swift" | "sh" | "ps1" | "bat" | "sql" | "css" | "vue" | "lua" | "r" | "m" | "scala" | "dart"
            | "docx" | "pptx" | "xlsx" | "pdf" | "rtf"
    )
}

fn collect_files(path: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 8 || out.len() > 5000 {
        return;
    }
    if path.is_dir() {
        let Ok(entries) = fs::read_dir(path) else { return };
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for entry in entries {
            let hidden = entry.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(false);
            let skip = entry.file_name().map(|n| matches!(n.to_string_lossy().as_ref(), "node_modules" | "target" | "__pycache__")).unwrap_or(false);
            if !hidden && !skip {
                collect_files(&entry, out, depth + 1);
            }
        }
    } else if path.is_file() && supported_extension(path) {
        out.push(path.to_path_buf());
    }
}

/// 从一个文件抽出纯文字。
pub fn extract_text(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("读不到文件：{e}"))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("文件超过 200 MB".to_string());
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "docx" => office_text(path, |name| name == "word/document.xml" || name.starts_with("word/footnotes") , "w:p"),
        "pptx" => office_text(path, |name| name.starts_with("ppt/slides/slide") && name.ends_with(".xml"), "a:p"),
        "xlsx" => office_text(path, |name| name == "xl/sharedStrings.xml" || (name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")), "si"),
        "pdf" => pdf_text(path),
        "html" | "htm" => Ok(strip_html(&read_text_lossy(path)?)),
        "rtf" => Ok(strip_rtf(&read_text_lossy(path)?)),
        _ => read_text_lossy(path),
    }
}

fn read_text_lossy(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取失败：{e}"))?;
    if bytes.iter().take(8000).filter(|b| **b == 0).count() > 0 {
        return Err("看起来是二进制文件".to_string());
    }
    let text = String::from_utf8(bytes.clone()).unwrap_or_else(|_| String::from_utf8_lossy(&bytes).to_string());
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// 读取 Office Open XML 文件里的文字：段落元素 `para_tag` 结束时换行。
fn office_text(path: &Path, pick: impl Fn(&str) -> bool, para_tag: &str) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|e| format!("打不开：{e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("不是有效的 Office 文件：{e}"))?;
    let mut names: Vec<String> = (0..archive.len()).filter_map(|i| archive.by_index(i).ok().map(|f| f.name().to_string())).filter(|n| pick(n)).collect();
    names.sort_by_key(|n| natural_key(n));
    let mut out = String::new();
    for name in names {
        let mut xml = String::new();
        if let Ok(mut entry) = archive.by_name(&name) {
            if entry.size() > MAX_FILE_BYTES { continue; }
            let _ = entry.read_to_string(&mut xml);
        }
        out.push_str(&xml_text(&xml, para_tag));
        out.push('\n');
    }
    Ok(out)
}

fn natural_key(name: &str) -> (String, u64) {
    let digits: String = name.chars().filter(|c| c.is_ascii_digit()).collect();
    (name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c.is_ascii_alphabetic()).to_string(), digits.parse().unwrap_or(0))
}

/// 提取 XML 里的文本节点，`para_tag` 结束时、`<w:tab/>`/`<w:br/>` 处换行或空格。
pub fn xml_text(xml: &str, para_tag: &str) -> String {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Text(t)) => out.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0)),
            Ok(Event::CData(t)) => out.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0)),
            Ok(Event::GeneralRef(r)) => {
                if let Ok(Some(c)) = r.resolve_char_ref() { out.push(c); }
                else if let Some(v) = quick_xml::escape::resolve_predefined_entity(r.as_ref()) { out.push_str(v); }
            }
            Ok(Event::End(e)) => {
                let name = e.name().as_ref().to_string();
                if name == para_tag || name == "row" { out.push('\n'); }
                else if name == "c" || name == "v" { out.push('\t'); }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name().as_ref().to_string();
                if name.ends_with(":tab") { out.push('\t'); } else if name.ends_with(":br") { out.push('\n'); }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn pdf_text(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取失败：{e}"))?;
    let result = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes));
    match result {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(e)) => Err(format!("PDF 解析失败：{e}")),
        Err(_) => Err("PDF 解析失败（文件结构不受支持）".to_string()),
    }
}

pub fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            for skip in ["<script", "<style"] {
                if lower[i..].starts_with(skip) {
                    let close = if skip == "<script" { "</script>" } else { "</style>" };
                    if let Some(end) = lower[i..].find(close) { i += end + close.len(); }
                }
            }
            if i >= bytes.len() { break; }
            if bytes[i] == b'<' {
                let tag_end = html[i..].find('>').map(|p| i + p + 1).unwrap_or(bytes.len());
                let tag = &lower[i..tag_end];
                if tag.starts_with("<p") || tag.starts_with("<br") || tag.starts_with("<div") || tag.starts_with("<li") || tag.starts_with("<h") || tag.starts_with("<tr") { out.push('\n'); }
                i = tag_end;
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

fn strip_rtf(rtf: &str) -> String {
    let mut out = String::new();
    let mut chars = rtf.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut word = String::new();
                while let Some(&n) = chars.peek() { if n.is_ascii_alphabetic() { word.push(n); chars.next(); } else { break; } }
                while let Some(&n) = chars.peek() { if n.is_ascii_digit() || n == '-' { chars.next(); } else { break; } }
                if chars.peek() == Some(&' ') { chars.next(); }
                if word == "par" || word == "line" { out.push('\n'); }
                if word.is_empty() { if let Some(n) = chars.next() { if n != '\'' { out.push(n); } } }
            }
            '{' | '}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// 按段落切块，每块约 `size` 个字符，相邻块重叠 `overlap` 个字符。
pub fn chunk_text(text: &str, size: usize, overlap: usize) -> Vec<String> {
    let normalized: String = text.replace("\r\n", "\n").replace('\r', "\n");
    let paragraphs: Vec<&str> = normalized.split("\n\n").flat_map(|p| p.split('\n')).map(str::trim).filter(|p| !p.is_empty()).collect();
    let mut chunks = Vec::new();
    let mut current = String::new();
    let push = |current: &mut String, chunks: &mut Vec<String>| {
        if !current.trim().is_empty() {
            chunks.push(current.trim().to_string());
            let tail: String = current.chars().rev().take(overlap).collect::<Vec<_>>().into_iter().rev().collect();
            *current = tail;
        }
    };
    for paragraph in paragraphs {
        let chars: Vec<char> = paragraph.chars().collect();
        if chars.len() > size {
            push(&mut current, &mut chunks);
            current.clear();
            let step = size.saturating_sub(overlap).max(1);
            let mut start = 0;
            while start < chars.len() {
                let end = (start + size).min(chars.len());
                chunks.push(chars[start..end].iter().collect());
                if end == chars.len() { break; }
                start += step;
            }
            continue;
        }
        if current.chars().count() + chars.len() + 1 > size {
            push(&mut current, &mut chunks);
        }
        if !current.is_empty() { current.push('\n'); }
        current.push_str(paragraph);
    }
    if !current.trim().is_empty() {
        let trimmed = current.trim().to_string();
        if chunks.last().map(|last| !last.ends_with(&trimmed)).unwrap_or(true) { chunks.push(trimmed); }
    }
    chunks
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

/// 分词：拉丁字母/数字按单词（小写），中日韩文字按单字 + 二元组。
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut prev_cjk: Option<char> = None;
    for c in text.chars() {
        if is_cjk(c) {
            if !word.is_empty() { tokens.push(std::mem::take(&mut word)); }
            tokens.push(c.to_string());
            if let Some(p) = prev_cjk { tokens.push(format!("{p}{c}")); }
            prev_cjk = Some(c);
        } else if c.is_alphanumeric() || c == '_' {
            prev_cjk = None;
            word.extend(c.to_lowercase());
        } else {
            prev_cjk = None;
            if !word.is_empty() { tokens.push(std::mem::take(&mut word)); }
        }
    }
    if !word.is_empty() { tokens.push(word); }
    tokens
}

/// BM25 打分（k1 = 1.4, b = 0.75）。
pub fn bm25(query: &[String], docs: &[Vec<String>]) -> Vec<f32> {
    let n = docs.len() as f32;
    if docs.is_empty() || query.is_empty() { return vec![0.0; docs.len()]; }
    let avg = docs.iter().map(|d| d.len()).sum::<usize>() as f32 / n;
    let mut df: HashMap<&str, f32> = HashMap::new();
    let mut unique_query: Vec<&str> = query.iter().map(String::as_str).collect();
    unique_query.sort();
    unique_query.dedup();
    for term in &unique_query {
        df.insert(term, docs.iter().filter(|d| d.iter().any(|t| t == term)).count() as f32);
    }
    docs.iter().map(|doc| {
        let len = doc.len() as f32;
        unique_query.iter().map(|term| {
            let tf = doc.iter().filter(|t| t == term).count() as f32;
            if tf == 0.0 { return 0.0; }
            let d = df[term];
            let idf = ((n - d + 0.5) / (d + 0.5) + 1.0).ln();
            idf * tf * 2.4 / (tf + 1.4 * (0.25 + 0.75 * len / avg.max(1.0)))
        }).sum()
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn tokenize_mixes_words_and_cjk_bigrams() {
        let t = tokenize("Rust 知识库 test");
        assert!(t.contains(&"rust".to_string()));
        assert!(t.contains(&"知识".to_string()));
        assert!(t.contains(&"识库".to_string()));
        assert!(t.contains(&"test".to_string()));
    }

    #[test]
    fn chunking_respects_size_and_overlap() {
        let text = (0..50).map(|i| format!("第{i}段内容，这里是一些文字。")).collect::<Vec<_>>().join("\n");
        let chunks = chunk_text(&text, 100, 20);
        assert!(chunks.len() > 3);
        assert!(chunks.iter().all(|c| c.chars().count() <= 130));
        let long = "字".repeat(250);
        let chunks = chunk_text(&long, 100, 20);
        assert_eq!(chunks.len(), 3);
    }

    #[test]
    fn html_and_xml_text_extraction() {
        let html = strip_html("<p>a&amp;b</p><script>x()</script><b>c</b>");
        assert!(html.contains("a&b") && html.contains('c') && !html.contains("x()"));
        let xml = r#"<w:document><w:body><w:p><w:r><w:t>你好</w:t></w:r><w:r><w:tab/><w:t>世界</w:t></w:r></w:p><w:p><w:r><w:t>A &amp; B</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(xml_text(xml, "w:p"), "你好\t世界\nA & B\n");
    }

    #[test]
    fn store_roundtrip_add_search_remove() {
        let dir = tempfile::tempdir().unwrap();
        let store = KbStore::new(dir.path().join("kb"));
        let kb = store.create("手册").unwrap();
        let doc = dir.path().join("guide.md");
        fs::write(&doc, "# 安装\n\n运行 MOD 之前先安装引擎。\n\n# 量化\n\nQ4_K_M 是常用的量化类型，体积和质量比较平衡。").unwrap();
        // 一个简单的 docx
        let docx = dir.path().join("note.docx");
        {
            let mut zip = zip::ZipWriter::new(fs::File::create(&docx).unwrap());
            zip.start_file::<_, ()>("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(br#"<w:document><w:body><w:p><w:r><w:t>Vulkan graphics backend works on AMD cards</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
            zip.finish().unwrap();
        }
        let embed = |inputs: &[String]| -> Result<Vec<Vec<f32>>, String> {
            Ok(inputs.iter().map(|s| crate::openai::normalize(vec![s.contains("量化") as i32 as f32, 1.0])).collect())
        };
        let report = store.add_paths(&kb.id, &[doc.clone(), docx.clone()], Some(&embed)).unwrap();
        assert_eq!(report.added.len(), 2, "{:?}", report.skipped);
        let hits = store.search(&[kb.id.clone()], "量化类型", 3, None).unwrap();
        assert!(hits[0].text.contains("Q4_K_M"));
        let hits = store.search(&[kb.id.clone()], "AMD vulkan", 3, None).unwrap();
        assert_eq!(hits[0].name, "note.docx");
        let q = crate::openai::normalize(vec![1.0, 1.0]);
        let hits = store.search(&[kb.id.clone()], "量化", 1, Some(&q)).unwrap();
        assert!(hits[0].text.contains("量化"));
        store.rename(&kb.id, "新名字").unwrap();
        let list = store.list().unwrap();
        assert_eq!(list[0].name, "新名字");
        let file_id = list[0].files[0].id.clone();
        store.remove_file(&kb.id, &file_id).unwrap();
        assert_eq!(store.list().unwrap()[0].files.len(), 1);
        // 再次导入同一路径不会重复
        store.add_paths(&kb.id, std::slice::from_ref(&docx), None).unwrap();
        assert_eq!(store.list().unwrap()[0].files.len(), 1);
        store.delete(&kb.id).unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn rejects_binary_and_bad_ids() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("x.txt");
        fs::write(&bin, [0u8, 1, 2, 0, 0]).unwrap();
        assert!(extract_text(&bin).is_err());
        let store = KbStore::new(dir.path());
        assert!(store.chunks_path("../x").is_err());
    }
}
