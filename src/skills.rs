//! Agent 技能（SKILL.md 格式）：每个技能是一个文件夹，里面有带 YAML 头的 SKILL.md，
//! 头里写 `name` 和 `description`，正文是操作说明，文件夹里还可以有脚本、模板等。
//!
//! Agent 的系统提示里只列技能名字和说明；模型调用 `use_skill` 读正文，
//! `read_skill_file` 读技能里的其他文件。可从文件夹、zip 或 GitHub 链接导入。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_SKILL_FILE: u64 = 2 * 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    /// 文件夹名，作为技能 ID
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub files: Vec<String>,
    pub source: String,
}

#[derive(Default, Deserialize, Serialize)]
struct State {
    #[serde(default)]
    disabled: Vec<String>,
    #[serde(default)]
    sources: BTreeMap<String, String>,
}

/// 解析 SKILL.md 的 YAML 头（只取简单的 `key: value`，支持多行 `|`/`>` 折叠的 description）。
pub fn parse_front_matter(text: &str) -> (BTreeMap<String, String>, String) {
    let text = text.trim_start_matches('\u{feff}');
    let mut map = BTreeMap::new();
    let Some(rest) = text.strip_prefix("---") else { return (map, text.to_string()) };
    let Some(end) = rest.find("\n---") else { return (map, text.to_string()) };
    let header = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(['-', '\r', '\n']).to_string();
    let mut current: Option<String> = None;
    for line in header.lines() {
        if line.trim().is_empty() { continue; }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if indented {
            if let Some(key) = &current {
                let entry = map.entry(key.clone()).or_insert_with(String::new);
                if !entry.is_empty() { entry.push(' '); }
                entry.push_str(line.trim());
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_string();
            let mut value = value.trim().to_string();
            if value == "|" || value == ">" || value == "|-" || value == ">-" { value.clear(); }
            let value = value.trim_matches(|c| c == '"' || c == '\'').to_string();
            map.insert(key.clone(), value);
            current = Some(key);
        }
    }
    (map, body)
}

fn safe_id(name: &str) -> String {
    let id: String = name.trim().chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let id = id.trim_matches('-').to_string();
    if id.is_empty() { "skill".to_string() } else { id.chars().take(64).collect() }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && !id.contains(['/', '\\']) && id != "." && id != ".."
}

/// 把用户/模型给的相对路径限制在技能文件夹里。
pub fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let rel = Path::new(relative);
    if rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err("只能读取技能文件夹里的文件".to_string());
    }
    Ok(root.join(rel))
}

pub struct SkillStore {
    root: PathBuf,
}

impl SkillStore {
    pub fn new(root: impl Into<PathBuf>) -> Self { Self { root: root.into() } }
    pub fn dir(&self) -> &Path { &self.root }

    fn state(&self) -> State {
        fs::read(self.root.join(".mod-skills.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save_state(&self, state: &State) -> Result<(), String> {
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        fs::write(self.root.join(".mod-skills.json"), serde_json::to_vec_pretty(state).unwrap_or_default()).map_err(|e| format!("保存技能状态失败：{e}"))
    }

    pub fn list(&self) -> Result<Vec<Skill>, String> {
        let state = self.state();
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&self.root) else { return Ok(out) };
        for entry in entries.flatten() {
            let path = entry.path();
            let skill_md = path.join("SKILL.md");
            if !path.is_dir() || !skill_md.is_file() { continue; }
            let id = entry.file_name().to_string_lossy().to_string();
            let text = fs::read_to_string(&skill_md).unwrap_or_default();
            let (meta, body) = parse_front_matter(&text);
            let description = meta.get("description").cloned().unwrap_or_else(|| body.lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).unwrap_or("").chars().take(200).collect());
            let mut files = Vec::new();
            list_files(&path, &path, &mut files, 0);
            out.push(Skill {
                name: meta.get("name").cloned().filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()),
                description,
                enabled: !state.disabled.contains(&id),
                files,
                source: state.sources.get(&id).cloned().unwrap_or_default(),
                id,
            });
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        let mut state = self.state();
        state.disabled.retain(|d| d != id);
        if !enabled { state.disabled.push(id.to_string()); }
        self.save_state(&state)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        if !valid_id(id) { return Err("技能 ID 无效".to_string()); }
        let path = self.root.join(id);
        if path.join("SKILL.md").is_file() {
            fs::remove_dir_all(&path).map_err(|e| format!("删除技能失败：{e}"))?;
        }
        let mut state = self.state();
        state.disabled.retain(|d| d != id);
        state.sources.remove(id);
        self.save_state(&state)
    }

    /// 按名字或 ID 找到技能，返回 SKILL.md 正文。
    pub fn read(&self, name: &str) -> Result<(Skill, String), String> {
        let skill = self.list()?.into_iter().find(|s| s.enabled && (s.id == name || s.name == name)).ok_or_else(|| format!("没有叫「{name}」的已启用技能"))?;
        let text = fs::read_to_string(self.root.join(&skill.id).join("SKILL.md")).map_err(|e| e.to_string())?;
        let (_, body) = parse_front_matter(&text);
        Ok((skill, body))
    }

    pub fn read_file(&self, name: &str, relative: &str) -> Result<String, String> {
        let (skill, _) = self.read(name)?;
        let root = self.root.join(&skill.id);
        let path = safe_join(&root, relative)?;
        let meta = fs::metadata(&path).map_err(|_| format!("技能里没有文件 {relative}"))?;
        if meta.len() > MAX_SKILL_FILE { return Err("文件太大（超过 2 MB）".to_string()); }
        let bytes = fs::read(&path).map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    /// 从文件夹导入：文件夹本身是技能，或者它的子文件夹里有多个技能。
    pub fn import_dir(&self, source: &Path, origin: &str) -> Result<Vec<String>, String> {
        let mut found = Vec::new();
        find_skill_dirs(source, &mut found, 0);
        if found.is_empty() { return Err("这个位置里没有找到 SKILL.md".to_string()); }
        let mut imported = Vec::new();
        let mut state = self.state();
        for dir in found {
            let text = fs::read_to_string(dir.join("SKILL.md")).unwrap_or_default();
            let (meta, _) = parse_front_matter(&text);
            let fallback = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "skill".into());
            let id = safe_id(meta.get("name").map(String::as_str).filter(|n| !n.is_empty()).unwrap_or(&fallback));
            let target = self.root.join(&id);
            if target.exists() { fs::remove_dir_all(&target).map_err(|e| format!("替换旧技能失败：{e}"))?; }
            copy_dir(&dir, &target, 0)?;
            state.sources.insert(id.clone(), origin.to_string());
            imported.push(id);
        }
        self.save_state(&state)?;
        Ok(imported)
    }

    pub fn import_zip(&self, zip_path: &Path, origin: &str) -> Result<Vec<String>, String> {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        extract_zip(zip_path, tmp.path())?;
        self.import_dir(tmp.path(), origin)
    }

    /// 从 GitHub 链接导入：`https://github.com/owner/repo`、`.../tree/branch/sub/dir` 或任何 .zip 链接。
    pub fn import_url(&self, url: &str) -> Result<Vec<String>, String> {
        let (zip_url, subdir) = github_zip_url(url)?;
        let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(300)).user_agent(concat!("MOD/", env!("CARGO_PKG_VERSION"))).build().map_err(|e| e.to_string())?;
        let mut response = client.get(&zip_url).send().map_err(|e| format!("下载失败：{e}"))?;
        if !response.status().is_success() { return Err(format!("下载 {zip_url} 失败：HTTP {}", response.status())); }
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let zip_file = tmp.path().join("skill.zip");
        let mut out = fs::File::create(&zip_file).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = response.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            total += n as u64;
            if total > MAX_ZIP_BYTES { return Err("压缩包超过 64 MB".to_string()); }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        drop(out);
        let extracted = tmp.path().join("x");
        extract_zip(&zip_file, &extracted)?;
        let mut root = extracted.clone();
        // GitHub 压缩包外层有一个 repo-branch 文件夹
        if let Ok(mut entries) = fs::read_dir(&extracted) {
            if let (Some(Ok(only)), None) = (entries.next(), entries.next()) {
                if only.path().is_dir() { root = only.path(); }
            }
        }
        if let Some(sub) = subdir { root = safe_join(&root, &sub)?; }
        self.import_dir(&root, url)
    }
}

/// 把 GitHub 网页链接换成 codeload 压缩包地址，返回（压缩包地址，子目录）。
pub fn github_zip_url(url: &str) -> Result<(String, Option<String>), String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "链接无效".to_string())?;
    if parsed.scheme() != "https" { return Err("只支持 https 链接".to_string()); }
    if parsed.path().to_ascii_lowercase().ends_with(".zip") { return Ok((parsed.to_string(), None)); }
    if parsed.host_str() != Some("github.com") { return Err("只支持 github.com 链接或 .zip 下载链接".to_string()); }
    let parts: Vec<&str> = parsed.path().trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 { return Err("GitHub 链接需要包含 owner/repo".to_string()); }
    let (owner, repo) = (parts[0], parts[1].trim_end_matches(".git"));
    if parts.len() >= 4 && (parts[2] == "tree" || parts[2] == "blob") {
        let branch = parts[3];
        let mut sub = parts[4..].join("/");
        if sub.ends_with("SKILL.md") { sub = sub.trim_end_matches("SKILL.md").trim_end_matches('/').to_string(); }
        return Ok((format!("https://codeload.github.com/{owner}/{repo}/zip/refs/heads/{branch}"), if sub.is_empty() { None } else { Some(sub) }));
    }
    Ok((format!("https://codeload.github.com/{owner}/{repo}/zip/HEAD"), None))
}

fn find_skill_dirs(path: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 5 || out.len() > 200 { return; }
    if path.join("SKILL.md").is_file() { out.push(path.to_path_buf()); return; }
    let Ok(entries) = fs::read_dir(path) else { return };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(true)).collect();
    dirs.sort();
    for d in dirs { find_skill_dirs(&d, out, depth + 1); }
}

fn list_files(root: &Path, dir: &Path, out: &mut Vec<String>, depth: usize) {
    if depth > 6 || out.len() > 300 { return; }
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() { list_files(root, &p, out, depth + 1); }
        else if let Ok(rel) = p.strip_prefix(root) { out.push(rel.to_string_lossy().replace('\\', "/")); }
    }
}

fn copy_dir(from: &Path, to: &Path, depth: usize) -> Result<(), String> {
    if depth > 10 { return Ok(()); }
    fs::create_dir_all(to).map_err(|e| format!("创建技能文件夹失败：{e}"))?;
    for entry in fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        let target = to.join(entry.file_name());
        if file_type.is_dir() {
            if entry.file_name() == ".git" { continue; }
            copy_dir(&entry.path(), &target, depth + 1)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).map_err(|e| format!("复制技能文件失败：{e}"))?;
        }
    }
    Ok(())
}

/// 安全解压：拒绝路径穿越和符号链接。
pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("不是有效的 zip：{e}"))?;
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else { return Err("压缩包里有不安全的路径".to_string()) };
        if entry.is_symlink() { continue; }
        total += entry.size();
        if total > MAX_ZIP_BYTES * 4 { return Err("解压后超过 256 MB".to_string()); }
        let out = dest.join(rel);
        if entry.is_dir() { fs::create_dir_all(&out).map_err(|e| e.to_string())?; continue; }
        if let Some(parent) = out.parent() { fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
        let mut file = fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut file).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 给 Agent 系统提示用的技能清单。
pub fn prompt_listing(skills: &[Skill]) -> String {
    let enabled: Vec<&Skill> = skills.iter().filter(|s| s.enabled).collect();
    if enabled.is_empty() { return String::new(); }
    let mut s = String::from("你可以使用下面这些技能。任务和某个技能相关时，先调用 use_skill 读它的完整说明，再按说明做；技能里的其他文件用 read_skill_file 读取。\n");
    for skill in enabled { s.push_str(&format!("- {}：{}\n", skill.name, skill.description.chars().take(300).collect::<String>())); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_skill(dir: &Path, name: &str) {
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: >\n  Make PDF\n  reports\n---\n# How\nRun scripts/build.py\n")).unwrap();
        fs::write(dir.join("scripts/build.py"), "print('hi')").unwrap();
    }

    #[test]
    fn front_matter_parsing() {
        let (meta, body) = parse_front_matter("---\nname: pdf\ndescription: \"Fill forms\"\n---\nBody");
        assert_eq!(meta["name"], "pdf");
        assert_eq!(meta["description"], "Fill forms");
        assert_eq!(body.trim(), "Body");
        let (meta, body) = parse_front_matter("# no header");
        assert!(meta.is_empty());
        assert_eq!(body, "# no header");
    }

    #[test]
    fn import_list_read_toggle_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        write_skill(&src.join("a"), "pdf-report");
        write_skill(&src.join("b"), "slides");
        let store = SkillStore::new(tmp.path().join("skills"));
        let ids = store.import_dir(&src, "local").unwrap();
        assert_eq!(ids.len(), 2);
        let list = store.list().unwrap();
        assert_eq!(list[0].name, "pdf-report");
        assert_eq!(list[0].description, "Make PDF reports");
        assert!(list[0].files.contains(&"scripts/build.py".to_string()));
        let (_, body) = store.read("pdf-report").unwrap();
        assert!(body.contains("Run scripts"));
        assert_eq!(store.read_file("pdf-report", "scripts/build.py").unwrap(), "print('hi')");
        assert!(store.read_file("pdf-report", "../b/SKILL.md").is_err());
        store.set_enabled("slides", false).unwrap();
        assert!(store.read("slides").is_err());
        assert!(prompt_listing(&store.list().unwrap()).contains("pdf-report"));
        assert!(!prompt_listing(&store.list().unwrap()).contains("slides"));
        store.delete("slides").unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(store.delete("../x").is_err());
    }

    #[test]
    fn zip_import_and_github_urls() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("s.zip");
        {
            let mut zip = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            zip.start_file::<_, ()>("repo-main/skills/x/SKILL.md", o).unwrap();
            zip.write_all(b"---\nname: x-skill\ndescription: d\n---\nbody").unwrap();
            zip.finish().unwrap();
        }
        let store = SkillStore::new(tmp.path().join("skills"));
        assert_eq!(store.import_zip(&zip_path, "zip").unwrap(), vec!["x-skill"]);
        assert_eq!(github_zip_url("https://github.com/anthropics/skills").unwrap().0, "https://codeload.github.com/anthropics/skills/zip/HEAD");
        let (u, sub) = github_zip_url("https://github.com/a/b/tree/main/skills/pdf").unwrap();
        assert_eq!(u, "https://codeload.github.com/a/b/zip/refs/heads/main");
        assert_eq!(sub.as_deref(), Some("skills/pdf"));
        assert!(github_zip_url("http://github.com/a/b").is_err());
        assert!(github_zip_url("https://gitlab.com/a/b").is_err());
    }
}
