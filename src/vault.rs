//! A vault is a plain folder of `.md` files. This module scans it, keeps the
//! notes in memory, resolves links, and does all file operations.

use crate::markdown::{self, Link, LinkKind, LinkResolver};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct Note {
    /// Path relative to the vault root, with `/` separators, including `.md`.
    pub rel: String,
    pub stem: String,
    pub content: String,
    pub links: Vec<Link>,
    pub mtime: Option<SystemTime>,
    /// The file on disk used CRLF line endings; we edit with LF and write CRLF back.
    pub crlf: bool,
    /// The file had a UTF-8 BOM.
    pub bom: bool,
    /// The file was neither UTF-8 nor Big5 (shown lossily; saving is refused).
    pub lossy: bool,
    /// The file is Big5 (common for older Traditional Chinese files); saved back as Big5.
    pub big5: bool,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
}

impl Note {
    fn build(rel: String, r: ReadResult, mtime: Option<SystemTime>) -> Note {
        let mut n = Note {
            stem: stem_of(&rel),
            rel,
            links: Vec::new(),
            content: String::new(),
            mtime,
            crlf: r.crlf,
            bom: r.bom,
            lossy: r.lossy,
            big5: r.big5,
            aliases: Vec::new(),
            tags: Vec::new(),
        };
        n.set_content(r.content);
        n
    }

    pub fn set_content(&mut self, content: String) {
        self.links = markdown::extract_links(&content);
        self.aliases = markdown::frontmatter(&content).map(|f| f.aliases()).unwrap_or_default();
        self.tags = markdown::tags(&content);
        self.content = content;
    }
}

pub struct Vault {
    pub root: PathBuf,
    /// Keyed by lowercase rel path for stable, case-insensitive ordering.
    pub notes: BTreeMap<String, Note>,
    pub folders: BTreeSet<String>,
    stems: HashMap<String, Vec<String>>,
    /// lowercase alias (from front matter) -> rel paths
    aliases: HashMap<String, Vec<String>>,
    /// `.canvas` files (rel paths)
    pub canvases: BTreeSet<String>,
    /// Every other file (images, PDFs …), rel paths.
    pub others: BTreeSet<String>,
    /// lowercase file name -> rel path, for images and other non-note files.
    attachments: HashMap<String, Vec<String>>,
    /// Bumped on every change, so the UI can refresh caches.
    pub version: u64,
}

pub fn key(rel: &str) -> String {
    rel.to_lowercase()
}

pub fn stem_of(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name.rfind('.') {
        Some(i) if name[i..].eq_ignore_ascii_case(".md") => name[..i].to_string(),
        _ => name.to_string(),
    }
}

pub fn parent_of(rel: &str) -> &str {
    match rel.rfind('/') {
        Some(i) => &rel[..i],
        None => "",
    }
}

pub fn join_folder(a: &str, b: &str) -> String {
    join_rel(a.trim_matches('/'), b.trim_matches('/'))
}

fn join_rel(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") }
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

fn is_md(path: &Path) -> bool {
    path.extension().map_or(false, |e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// Characters Windows does not allow in file names.
pub fn invalid_name(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() {
        return Some("名稱不能是空的".into());
    }
    if n.chars().any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        return Some("名稱不能包含 \\ / : * ? \" < > |".into());
    }
    if n.ends_with('.') || n.starts_with('.') {
        return Some("名稱不能以「.」開頭或結尾".into());
    }
    let upper = n.to_uppercase();
    let base = upper.split('.').next().unwrap_or("");
    let base = base.trim_end();
    let numbered = |p: &str| base.strip_prefix(p).map_or(false, |d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit())
        || base.strip_prefix(p).map_or(false, |d| matches!(d, "¹" | "²" | "³"));
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base) || numbered("COM") || numbered("LPT") {
        return Some("這是 Windows 保留的名稱".into());
    }
    None
}

/// A folder path inside the vault ("" = root): every part must be a valid name.
pub fn invalid_folder(folder: &str) -> Option<String> {
    if folder.is_empty() {
        return None;
    }
    for part in folder.split('/') {
        if let Some(e) = invalid_name(part) {
            return Some(format!("資料夾「{part}」：{e}"));
        }
    }
    None
}

/// Note names also must not contain characters that break `[[links]]`.
pub fn invalid_note_name(name: &str) -> Option<String> {
    if let Some(e) = invalid_name(name) {
        return Some(e);
    }
    if name.chars().any(|c| matches!(c, '#' | '^' | '[' | ']' | '|')) {
        return Some("筆記名稱不能包含 # ^ [ ] |（會讓連結失效）".into());
    }
    None
}

pub struct ReadResult {
    pub content: String,
    pub crlf: bool,
    pub bom: bool,
    pub lossy: bool,
    pub big5: bool,
}

pub fn read_note_file(path: &Path) -> io::Result<ReadResult> {
    let bytes = fs::read(path)?;
    let (bytes, bom) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(b) => (b.to_vec(), true),
        None => (bytes, false),
    };
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) || bytes.contains(&0) {
        // UTF-16 or binary: show it, but never write it back
        let enc = if bytes.starts_with(&[0xFE, 0xFF]) { encoding_rs::UTF_16BE } else { encoding_rs::UTF_16LE };
        let text = if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
            enc.decode(&bytes).0.into_owned()
        } else {
            String::from_utf8_lossy(&bytes).replace('\0', "")
        };
        let crlf = text.contains("\r\n");
        let content = if crlf { text.replace("\r\n", "\n") } else { text };
        return Ok(ReadResult { content, crlf, bom, lossy: true, big5: false });
    }
    let (text, lossy, big5) = match String::from_utf8(bytes) {
        Ok(s) => (s, false, false),
        Err(e) => {
            let bytes = e.into_bytes();
            match encoding_rs::BIG5.decode_without_bom_handling_and_without_replacement(&bytes) {
                Some(s) => (s.into_owned(), false, true),
                None => (String::from_utf8_lossy(&bytes).into_owned(), true, false),
            }
        }
    };
    let crlf = text.contains("\r\n");
    let content = if crlf { text.replace("\r\n", "\n") } else { text };
    Ok(ReadResult { content, crlf, bom, lossy, big5 })
}

/// Write via a temporary file and rename, so a crash never leaves half a note.
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".sumi-tmp");
    let tmp = PathBuf::from(tmp);
    {
        use std::io::Write;
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        // make sure the bytes are on disk before the old file is replaced (power cut)
        f.sync_all()?;
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            // Some sync tools / antivirus keep the target open; fall back to a direct write.
            let _ = fs::remove_file(&tmp);
            fs::write(path, data).map_err(|_| e)
        }
    }
}

/// A fingerprint of a file's bytes, to notice changes made by other programs
/// even when timestamps do not change (FAT32, sync tools, a rescan).
pub fn file_sig(path: &Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let bytes = fs::read(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    Some(h.finish())
}

/// What a rename or move did.
#[derive(Debug, Default)]
pub struct Moved {
    pub rel: String,
    /// notes whose links were rewritten
    pub updated: usize,
    /// notes whose links could not be rewritten (read-only encoding, write error)
    pub failed: Vec<String>,
}

impl Vault {
    pub fn disk_sig(&self, rel: &str) -> Option<u64> {
        file_sig(&self.abs(rel))
    }

    pub fn open(root: &Path) -> io::Result<Vault> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let root = strip_verbatim(root);
        if !root.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "不是資料夾"));
        }
        let mut v = Vault {
            root,
            notes: BTreeMap::new(),
            folders: BTreeSet::new(),
            stems: HashMap::new(),
            aliases: HashMap::new(),
            canvases: BTreeSet::new(),
            others: BTreeSet::new(),
            attachments: HashMap::new(),
            version: 0,
        };
        v.rescan();
        Ok(v)
    }

    /// Absolute path of a vault-relative path. Parts that could leave the
    /// vault (`..`, drive letters, absolute paths) are dropped.
    pub fn abs(&self, rel: &str) -> PathBuf {
        let mut p = self.root.clone();
        for part in rel.split(['/', '\\']) {
            if part.is_empty() || part == "." || part == ".." || part.contains(':') {
                continue;
            }
            p.push(part);
        }
        p
    }

    fn rel_of(&self, path: &Path) -> Option<String> {
        let r = path.strip_prefix(&self.root).ok()?;
        let parts: Vec<String> = r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        Some(parts.join("/"))
    }

    /// Re-read the whole folder from disk.
    pub fn rescan(&mut self) {
        let mut notes = BTreeMap::new();
        let mut folders = BTreeSet::new();
        let mut attachments: HashMap<String, Vec<String>> = HashMap::new();
        let mut canvases = BTreeSet::new();
        let mut others = BTreeSet::new();
        let walker = walkdir::WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !is_hidden(&e.file_name().to_string_lossy()));
        for entry in walker.flatten() {
            if entry.depth() == 0 {
                continue;
            }
            let Some(rel) = self.rel_of(entry.path()) else { continue };
            if entry.file_type().is_dir() {
                folders.insert(rel);
            } else if entry.file_type().is_file() {
                if is_md(entry.path()) {
                    let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
                    // Reuse what we already have if the file did not change.
                    let k = key(&rel);
                    if let Some(old) = self.notes.remove(&k) {
                        if old.mtime.is_some() && old.mtime == mtime && old.rel == rel {
                            notes.insert(k, old);
                            continue;
                        }
                    }
                    match read_note_file(entry.path()) {
                        Ok(r) => {
                            notes.insert(k, Note::build(rel, r, mtime));
                        }
                        Err(_) => continue,
                    }
                } else {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.ends_with(".canvas") {
                        canvases.insert(rel.clone());
                    } else if !name.ends_with(".sumi-tmp") {
                        others.insert(rel.clone());
                    }
                    attachments.entry(name).or_default().push(rel);
                }
            }
        }
        self.notes = notes;
        self.folders = folders;
        self.attachments = attachments;
        self.canvases = canvases;
        self.others = others;
        self.rebuild_stems();
        self.version += 1;
    }

    fn rebuild_stems(&mut self) {
        self.stems.clear();
        self.aliases.clear();
        for n in self.notes.values() {
            self.stems.entry(n.stem.to_lowercase()).or_default().push(n.rel.clone());
            for a in &n.aliases {
                self.aliases.entry(a.to_lowercase()).or_default().push(n.rel.clone());
            }
        }
        for v in self.stems.values_mut() {
            v.sort_by_key(|r| (r.matches('/').count(), r.len()));
        }
    }

    pub fn get(&self, rel: &str) -> Option<&Note> {
        self.notes.get(&key(rel))
    }

    pub fn contains(&self, rel: &str) -> bool {
        self.notes.contains_key(&key(rel))
    }

    /// Resolve a wiki-link target such as `會議紀錄`, `專案/會議紀錄` or `會議紀錄.md`.
    pub fn resolve_wiki(&self, target: &str, from: Option<&str>) -> Option<String> {
        let t = target.trim().replace('\\', "/");
        // a leading "/" means a path from the vault root, never a bare name
        let rooted = t.starts_with('/');
        let t = t.trim_start_matches('/');
        let t_no_ext = if t.to_lowercase().ends_with(".md") { &t[..t.len() - 3] } else { t };
        if rooted {
            return self.notes.get(&format!("{}.md", t_no_ext).to_lowercase()).map(|n| n.rel.clone());
        }
        if t_no_ext.contains('/') {
            let want = format!("{}.md", t_no_ext).to_lowercase();
            if let Some(n) = self.notes.get(&want) {
                return Some(n.rel.clone());
            }
            let suffix = format!("/{want}");
            return self.notes.values().find(|n| key(&n.rel).ends_with(&suffix)).map(|n| n.rel.clone());
        }
        let key_l = t_no_ext.to_lowercase();
        let cands = match self.stems.get(&key_l) {
            Some(c) => c,
            None => self.aliases.get(&key_l)?,
        };
        if cands.len() > 1 {
            if let Some(from) = from {
                let folder = parent_of(from).to_lowercase();
                if let Some(c) = cands.iter().find(|c| parent_of(c).to_lowercase() == folder) {
                    return Some(c.clone());
                }
            }
        }
        cands.first().cloned()
    }

    /// Resolve a relative markdown link (`../a/b.md`) from the note `from`.
    pub fn resolve_relative(&self, dest: &str, from: &str) -> Option<String> {
        let rel = normalize_rel(parent_of(from), dest)?;
        if let Some(n) = self.notes.get(&key(&rel)) {
            return Some(n.rel.clone());
        }
        // Obsidian also writes vault-absolute paths in markdown links.
        let rel2 = normalize_rel("", dest)?;
        self.notes.get(&key(&rel2)).map(|n| n.rel.clone())
    }

    pub fn resolve_link(&self, link: &Link, from: &str) -> Option<String> {
        match link.kind {
            LinkKind::Wiki => self.resolve_wiki(&link.target, Some(from)),
            LinkKind::Markdown => self.resolve_relative(&link.target, from),
        }
    }

    /// Notes that link to `rel`: (source rel, line number, line text).
    pub fn backlinks(&self, rel: &str) -> Vec<(String, usize, String)> {
        let mut out = Vec::new();
        for n in self.notes.values() {
            if n.rel == rel {
                continue;
            }
            let mut seen_lines = BTreeSet::new();
            for l in &n.links {
                if self.resolve_link(l, &n.rel).as_deref() == Some(rel) && seen_lines.insert(l.line) {
                    let text = n.content.lines().nth(l.line).unwrap_or("").trim().to_string();
                    out.push((n.rel.clone(), l.line, text));
                }
            }
        }
        out
    }

    /// Notes that mention `stem` as plain text without linking to it.
    pub fn unlinked_mentions(&self, rel: &str) -> Vec<(String, usize, String)> {
        let stem = stem_of(rel);
        if stem.chars().count() < 2 {
            return Vec::new();
        }
        let needle = stem.to_lowercase();
        let mut out = Vec::new();
        for n in self.notes.values() {
            if n.rel == rel {
                continue;
            }
            let linked: BTreeSet<usize> =
                n.links.iter().filter(|l| self.resolve_link(l, &n.rel).as_deref() == Some(rel)).map(|l| l.line).collect();
            for (i, line) in n.content.lines().enumerate() {
                if !linked.contains(&i) && line.to_lowercase().contains(&needle) {
                    out.push((n.rel.clone(), i, line.trim().to_string()));
                    if out.len() > 200 {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// Fuzzy-ish file name match for the quick switcher.
    pub fn quick_find(&self, query: &str, limit: usize) -> Vec<String> {
        let q = query.trim().to_lowercase();
        let mut scored: Vec<(i64, &Note)> = self
            .notes
            .values()
            .filter_map(|n| {
                if q.is_empty() {
                    return Some((0, n));
                }
                let s = n.stem.to_lowercase();
                let r = key(&n.rel);
                let alias_hit = n.aliases.iter().any(|a| a.to_lowercase().contains(&q));
                if s == q {
                    Some((1000, n))
                } else if s.starts_with(&q) {
                    Some((800 - s.len() as i64, n))
                } else if s.contains(&q) {
                    Some((600 - s.len() as i64, n))
                } else if r.contains(&q) {
                    Some((400 - r.len() as i64, n))
                } else if alias_hit {
                    Some((500 - s.len() as i64, n))
                } else if subsequence(&q, &s) {
                    Some((200 - s.len() as i64, n))
                } else {
                    None
                }
            })
            .collect();
        if q.is_empty() {
            scored.sort_by(|a, b| b.1.mtime.cmp(&a.1.mtime));
        } else {
            scored.sort_by(|a, b| b.0.cmp(&a.0));
        }
        scored.into_iter().take(limit).map(|(_, n)| n.rel.clone()).collect()
    }

    pub fn all_tags(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for n in self.notes.values() {
            for t in &n.tags {
                let e = out.entry(t.clone()).or_default();
                if !e.contains(&n.rel) {
                    e.push(n.rel.clone());
                }
            }
        }
        out
    }

    /// Save a note's text. Updates the in-memory index too.
    pub fn save(&mut self, rel: &str, content: &str) -> io::Result<()> {
        let k = key(rel);
        let (crlf, bom, lossy, big5) = self.notes.get(&k).map(|n| (n.crlf, n.bom, n.lossy, n.big5)).unwrap_or((false, false, false, false));
        if lossy {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "這個檔案的編碼無法辨識，為避免損壞內容，不會存檔"));
        }
        let text = if crlf { content.replace('\n', "\r\n") } else { content.to_string() };
        let mut data = Vec::with_capacity(text.len() + 16);
        if big5 {
            let (bytes, _, had_errors) = encoding_rs::BIG5.encode(&text);
            if had_errors {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "這篇是 Big5 編碼，但內容有 Big5 無法表示的字（例如表情符號）。請先用「轉成 UTF-8」再存檔。",
                ));
            }
            data.extend_from_slice(&bytes);
        } else {
            if bom {
                data.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            data.extend_from_slice(text.as_bytes());
        }
        let old = self.notes.get(&k).map(|n| n.content.clone());
        let path = self.abs(rel);
        if let Some(old) = old {
            if old != content {
                self.snapshot(rel, &old);
            }
        }
        atomic_write(&path, &data)?;
        let mtime = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        let note = self.notes.entry(k).or_insert_with(|| {
            Note::build(rel.to_string(), ReadResult { content: String::new(), crlf, bom, lossy: false, big5 }, None)
        });
        note.set_content(content.to_string());
        note.mtime = mtime;
        self.rebuild_stems();
        self.version += 1;
        Ok(())
    }

    /// If the file changed on disk since we read it, reload it. Returns true if reloaded.
    pub fn reload_if_changed(&mut self, rel: &str) -> bool {
        self.rescan_note(rel)
    }

    /// Read one note again and update the index if its text or encoding
    /// changed. Compares content, not timestamps (FAT32 and some sync tools
    /// keep the old modification time).
    pub fn rescan_note(&mut self, rel: &str) -> bool {
        let path = self.abs(rel);
        let k = key(rel);
        if !self.notes.contains_key(&k) {
            return false;
        }
        let Ok(r) = read_note_file(&path) else { return false };
        let mtime = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        let n = self.notes.get_mut(&k).unwrap();
        n.mtime = mtime;
        if n.content == r.content && n.crlf == r.crlf && n.bom == r.bom && n.lossy == r.lossy && n.big5 == r.big5 {
            return false;
        }
        n.crlf = r.crlf;
        n.bom = r.bom;
        n.lossy = r.lossy;
        n.big5 = r.big5;
        n.set_content(r.content);
        self.rebuild_stems();
        self.version += 1;
        true
    }

    /// Create a new empty (or given) note in `folder`, picking a free name.
    pub fn create_note(&mut self, folder: &str, base_name: &str, content: &str) -> io::Result<String> {
        let base = base_name.trim().trim_end_matches(".md");
        if let Some(e) = invalid_note_name(base).or_else(|| invalid_folder(folder)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
        let mut name = format!("{base}.md");
        let mut i = 1;
        while self.contains(&join_rel(folder, &name)) || self.abs(&join_rel(folder, &name)).exists() {
            name = format!("{base} {i}.md");
            i += 1;
        }
        let rel = join_rel(folder, &name);
        let path = self.abs(&rel);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
            if !folder.is_empty() {
                // make sure parent folders show in the tree
                let mut acc = String::new();
                for part in folder.split('/') {
                    acc = join_rel(&acc, part);
                    self.folders.insert(acc.clone());
                }
            }
        }
        // Never overwrite: create_new fails if something appeared meanwhile.
        use std::io::Write;
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        f.write_all(content.as_bytes())?;
        drop(f);
        let mtime = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        self.notes.insert(
            key(&rel),
            Note::build(rel.clone(), ReadResult { content: content.to_string(), crlf: false, bom: false, lossy: false, big5: false }, mtime),
        );
        self.rebuild_stems();
        self.version += 1;
        Ok(rel)
    }

    pub fn create_folder(&mut self, parent: &str, name: &str) -> io::Result<String> {
        if let Some(e) = invalid_name(name).or_else(|| invalid_folder(parent)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
        let rel = join_rel(parent, name.trim());
        fs::create_dir_all(self.abs(&rel))?;
        self.folders.insert(rel.clone());
        self.version += 1;
        Ok(rel)
    }

    /// Rename/move a note. If `update_links`, rewrite `[[links]]` in other
    /// notes that pointed to it. Returns (new rel, number of notes updated).
    pub fn rename_note(&mut self, rel: &str, new_folder: &str, new_stem: &str, update_links: bool) -> io::Result<Moved> {
        let check = if new_stem.trim() == stem_of(rel) { invalid_name(new_stem.trim()) } else { invalid_note_name(new_stem.trim()) };
        if let Some(e) = check.or_else(|| invalid_folder(new_folder)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
        let new_stem = new_stem.trim();
        let new_stem = new_stem.strip_suffix(".md").unwrap_or(new_stem);
        // keep the file's own extension (.md or .markdown)
        let ext = rel.rsplit_once('.').map(|(_, e)| e).filter(|e| e.eq_ignore_ascii_case("markdown")).unwrap_or("md");
        let new_rel = join_rel(new_folder, &format!("{new_stem}.{ext}"));
        if new_rel == rel {
            return Ok(Moved { rel: new_rel, ..Default::default() });
        }
        let case_only = key(&new_rel) == key(rel);
        if !case_only && (self.contains(&new_rel) || self.abs(&new_rel).exists()) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "已經有同名的筆記"));
        }
        let before = if update_links { Some(self.link_snapshot()) } else { None };
        let old_path = self.abs(rel);
        let new_path = self.abs(&new_rel);
        if let Some(d) = new_path.parent() {
            fs::create_dir_all(d)?;
        }
        fs::rename(&old_path, &new_path)?;
        // From here on the file HAS moved: nothing below may return an error.
        self.move_history(rel, &new_rel);
        let mut note = self.notes.remove(&key(rel)).expect("note in index");
        note.rel = new_rel.clone();
        note.stem = stem_of(&new_rel);
        note.mtime = fs::metadata(&new_path).ok().and_then(|m| m.modified().ok());
        self.notes.insert(key(&new_rel), note);
        self.rebuild_stems();
        self.version += 1;
        let mut out = Moved { rel: new_rel.clone(), ..Default::default() };
        if let Some(b) = before {
            let (o, n) = (rel.to_string(), new_rel.clone());
            let map = move |r: &str| if r == o { n.clone() } else { r.to_string() };
            (out.updated, out.failed) = self.relink(b, &map);
            out.failed.extend(self.relink_canvases(&map));
        }
        Ok(out)
    }

    /// Where every link of every note points right now.
    fn link_snapshot(&self) -> HashMap<String, Vec<Option<String>>> {
        self.notes.values().map(|n| (n.rel.clone(), n.links.iter().map(|l| self.resolve_link(l, &n.rel)).collect())).collect()
    }

    /// After files moved (old rel -> `map`), rewrite every link whose target
    /// changed so it points where it pointed before. Returns notes updated.
    fn relink(&mut self, before: HashMap<String, Vec<Option<String>>>, map: &dyn Fn(&str) -> String) -> (usize, Vec<String>) {
        let mut updated = 0;
        let mut failed = Vec::new();
        for (old, prev) in &before {
            let rel = map(old);
            let Some(n) = self.get(&rel) else { continue };
            if n.links.len() != prev.len() {
                continue;
            }
            let mut edits: Vec<(usize, usize, String)> = Vec::new();
            for (l, p) in n.links.iter().zip(prev) {
                let Some(p) = p else { continue }; // was not resolving: leave it alone
                let expected = map(p);
                if self.resolve_link(l, &rel).as_deref() == Some(expected.as_str()) {
                    continue;
                }
                if let Some(t) = self.relinked_text(l, &n.content[l.start..l.end], &expected, &rel) {
                    edits.push((l.start, l.end, t));
                }
            }
            if !edits.is_empty() {
                let mut c = n.content.clone();
                for (s, e, t) in edits.into_iter().rev() {
                    c.replace_range(s..e, &t);
                }
                // best effort: one note that cannot be written must not stop the others
                match self.save(&rel, &c) {
                    Ok(()) => updated += 1,
                    Err(_) => failed.push(rel.clone()),
                }
            }
        }
        failed.sort();
        (updated, failed)
    }

    /// Point `file` cards in every canvas at the new paths. Returns canvases that failed.
    fn relink_canvases(&mut self, map: &dyn Fn(&str) -> String) -> Vec<String> {
        let mut failed = Vec::new();
        let canvases: Vec<String> = self.canvases.iter().cloned().collect();
        for c in canvases {
            let path = self.abs(&c);
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let Ok(mut root) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            let mut changed = false;
            if let Some(nodes) = root.get_mut("nodes").and_then(|n| n.as_array_mut()) {
                for n in nodes {
                    if n.get("type").and_then(|t| t.as_str()) != Some("file") {
                        continue;
                    }
                    let Some(f) = n.get("file").and_then(|f| f.as_str()).map(str::to_string) else { continue };
                    let new = map(&f);
                    if new != f {
                        n["file"] = serde_json::Value::String(new);
                        changed = true;
                    }
                }
            }
            if changed {
                let out = serde_json::to_string_pretty(&root).unwrap_or(text);
                if atomic_write(&path, out.as_bytes()).is_err() {
                    failed.push(c);
                }
            }
        }
        failed
    }

    /// The shortest wiki target that resolves to `target` from `from`.
    fn best_wiki_target(&self, target: &str, from: &str) -> String {
        let stem = stem_of(target);
        if self.resolve_wiki(&stem, Some(from)).as_deref() == Some(target) {
            return stem;
        }
        let path = target.strip_suffix(".md").unwrap_or(target).to_string();
        if self.resolve_wiki(&path, Some(from)).as_deref() == Some(target) {
            return path;
        }
        format!("/{path}")
    }

    fn relinked_text(&self, l: &Link, span: &str, target: &str, from: &str) -> Option<String> {
        match l.kind {
            LinkKind::Wiki => {
                let embed = span.starts_with('!');
                let inner = span.get(if embed { 3 } else { 2 }..span.len().checked_sub(2)?)?;
                let p = markdown::split_wiki(inner);
                let pipe = if inner.contains("\\|") { "\\|" } else { "|" };
                let mut out = String::new();
                if embed {
                    out.push('!');
                }
                out.push_str("[[");
                out.push_str(&self.best_wiki_target(target, from));
                if let Some(h) = &p.heading {
                    out.push('#');
                    out.push_str(h);
                }
                if let Some(a) = &p.alias {
                    out.push_str(pipe);
                    out.push_str(a);
                }
                out.push_str("]]");
                Some(out)
            }
            LinkKind::Markdown => {
                let mid = span.find("](")?;
                let label = &span[1..mid];
                let inner = span[mid + 2..].strip_suffix(')')?;
                let lead = inner.len() - inner.trim_start().len();
                let inner_t = inner.trim_start();
                // keep the destination's raw anchor and everything after it (a "title")
                let (raw_dest, rest, angle) = if let Some(r) = inner_t.strip_prefix('<') {
                    let end = r.find('>')?;
                    (&r[..end], &r[end + 1..], true)
                } else {
                    let end = inner_t.find(char::is_whitespace).unwrap_or(inner_t.len());
                    (&inner_t[..end], &inner_t[end..], false)
                };
                let anchor = raw_dest.split_once('#').map(|(_, h)| format!("#{h}")).unwrap_or_default();
                let rel_path = relative_path(parent_of(from), target);
                let dest = if angle { format!("<{rel_path}{anchor}>") } else { format!("{}{anchor}", rel_path.replace(' ', "%20")) };
                Some(format!("[{label}]({}{dest}{rest})", &inner[..lead]))
            }
        }
    }

    pub fn move_folder(&mut self, folder: &str, new_parent: &str, new_name: &str) -> io::Result<Moved> {
        if let Some(e) = invalid_name(new_name).or_else(|| invalid_folder(new_parent)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
        let new_rel = join_rel(new_parent, new_name.trim());
        if key(&new_rel).starts_with(&format!("{}/", key(folder))) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "不能把資料夾移到它自己裡面"));
        }
        if self.abs(&new_rel).exists() && key(&new_rel) != key(folder) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "已經有同名的資料夾"));
        }
        let before = self.link_snapshot();
        let moved_notes: Vec<String> = self.notes.values().map(|n| n.rel.clone()).filter(|r| r.starts_with(&format!("{folder}/"))).collect();
        fs::rename(self.abs(folder), self.abs(&new_rel))?;
        self.rescan();
        let (old_prefix, new_prefix) = (format!("{folder}/"), format!("{new_rel}/"));
        let map = move |r: &str| match r.strip_prefix(&old_prefix) {
            Some(rest) => format!("{new_prefix}{rest}"),
            None => r.to_string(),
        };
        for r in &moved_notes {
            self.move_history(r, &map(r));
        }
        let mut out = Moved { rel: new_rel, ..Default::default() };
        (out.updated, out.failed) = self.relink(before, &map);
        out.failed.extend(self.relink_canvases(&map));
        Ok(out)
    }

    /// Move a note or folder into `<vault>/.trash`, like Obsidian does, so it can be recovered.
    pub fn trash(&mut self, rel: &str) -> io::Result<()> {
        let src = self.abs(rel);
        let trash = self.root.join(".trash");
        fs::create_dir_all(&trash)?;
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let mut dest = trash.join(name);
        let mut i = 1;
        while dest.exists() {
            let (stem, ext) = match name.rfind('.') {
                Some(p) if p > 0 => (&name[..p], &name[p..]),
                _ => (name, ""),
            };
            dest = trash.join(format!("{stem} ({i}){ext}"));
            i += 1;
        }
        fs::rename(&src, &dest)?;
        self.rescan();
        Ok(())
    }

    pub fn note_count(&self) -> usize {
        self.notes.len()
    }
}


// ---------------------------------------------------------------- search queries

/// One part of a search query.
#[derive(Debug, Clone)]
enum Term {
    Text(String),
    Tag(String),
    Path(String),
    File(String),
    Regex(regex::Regex),
}

#[derive(Debug, Clone)]
pub struct Query {
    terms: Vec<(Term, bool)>, // (term, negated)
}

impl Query {
    /// Parse `word "exact phrase" -excluded tag:#x path:folder file:name /regex/`.
    pub fn parse(q: &str) -> Query {
        let mut terms = Vec::new();
        let chars: Vec<char> = q.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            let mut neg = false;
            if chars[i] == '-' && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
                neg = true;
                i += 1;
            }
            // operator?
            let mut op = String::new();
            let mut j = i;
            while j < chars.len() && chars[j].is_alphabetic() && chars[j].is_ascii() {
                op.push(chars[j]);
                j += 1;
            }
            let has_op = j < chars.len() && chars[j] == ':' && ["tag", "path", "file"].contains(&op.to_lowercase().as_str());
            if has_op {
                i = j + 1;
            }
            // value: quoted, /regex/, or up to whitespace
            let value: String;
            let mut is_regex = false;
            if i < chars.len() && chars[i] == '"' {
                let end = chars[i + 1..].iter().position(|&c| c == '"').map(|p| i + 1 + p).unwrap_or(chars.len());
                value = chars[i + 1..end].iter().collect();
                i = (end + 1).min(chars.len());
            } else if !has_op && i < chars.len() && chars[i] == '/' && chars[i + 1..].iter().any(|&c| c == '/') {
                let end = chars[i + 1..].iter().position(|&c| c == '/').map(|p| i + 1 + p).unwrap();
                value = chars[i + 1..end].iter().collect();
                is_regex = true;
                i = end + 1;
            } else {
                let start = i;
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
                value = chars[start..i].iter().collect();
            }
            if value.is_empty() {
                continue;
            }
            let term = if is_regex {
                match regex::RegexBuilder::new(&value).case_insensitive(true).size_limit(1 << 20).build() {
                    Ok(r) => Term::Regex(r),
                    Err(_) => Term::Text(value.to_lowercase()),
                }
            } else if has_op {
                match op.to_lowercase().as_str() {
                    "tag" => Term::Tag(value.trim_start_matches('#').to_lowercase()),
                    "path" => Term::Path(value.to_lowercase()),
                    _ => Term::File(value.to_lowercase()),
                }
            } else if let Some(t) = value.strip_prefix('#').filter(|t| !t.is_empty()) {
                Term::Tag(t.to_lowercase())
            } else {
                Term::Text(value.to_lowercase())
            };
            terms.push((term, neg));
        }
        Query { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    fn note_matches(&self, n: &Note, title_l: &str, body_l: &str) -> bool {
        self.terms.iter().all(|(t, neg)| {
            let hit = match t {
                Term::Text(s) => title_l.contains(s) || body_l.contains(s),
                Term::Tag(tag) => n.tags.iter().any(|x| {
                    let x = x.to_lowercase();
                    x == *tag || x.starts_with(&format!("{tag}/"))
                }),
                Term::Path(p) => key(&n.rel).contains(p),
                Term::File(f) => title_l.contains(f),
                Term::Regex(r) => r.is_match(&n.content) || r.is_match(&n.stem),
            };
            hit != *neg
        })
    }

    fn line_matches(&self, line_l: &str, line: &str) -> bool {
        self.terms.iter().any(|(t, neg)| {
            !*neg
                && match t {
                    Term::Text(s) => line_l.contains(s),
                    Term::Tag(tag) => line_l.contains(&format!("#{tag}")),
                    Term::Regex(r) => r.is_match(line),
                    _ => false,
                }
        })
    }

    fn first_text(&self) -> String {
        for (t, neg) in &self.terms {
            if let (Term::Text(s), false) = (t, neg) {
                return s.clone();
            }
        }
        String::new()
    }
}

// ---------------------------------------------------------------- per-vault settings

/// Settings stored inside the vault (`.sumi/settings.json`). On first open
/// they are taken from Obsidian's own settings when those exist.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(default)]
pub struct VaultSettings {
    pub daily_folder: String,
    /// Moment.js style, like Obsidian: YYYY-MM-DD
    pub daily_format: String,
    pub daily_template: String,
    pub templates_folder: String,
    pub attachments_folder: String,
    pub bookmarks: Vec<String>,
}

impl Default for VaultSettings {
    fn default() -> Self {
        VaultSettings {
            daily_folder: String::new(),
            daily_format: "YYYY-MM-DD".into(),
            daily_template: String::new(),
            templates_folder: "templates".into(),
            attachments_folder: "attachments".into(),
            bookmarks: Vec::new(),
        }
    }
}

fn json_str(v: &serde_json::Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|s| s.trim().trim_matches('/').to_string()).filter(|s| !s.is_empty())
}

impl VaultSettings {
    pub fn load(root: &Path) -> VaultSettings {
        let p = root.join(".sumi").join("settings.json");
        if let Some(s) = fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()) {
            return s;
        }
        let mut s = VaultSettings::default();
        let obs = root.join(".obsidian");
        let read = |name: &str| fs::read_to_string(obs.join(name)).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        if let Some(v) = read("daily-notes.json") {
            if let Some(f) = json_str(&v, "folder") {
                s.daily_folder = f;
            }
            if let Some(f) = json_str(&v, "format") {
                s.daily_format = f;
            }
            if let Some(f) = json_str(&v, "template") {
                s.daily_template = f;
            }
        }
        if let Some(v) = read("templates.json") {
            if let Some(f) = json_str(&v, "folder") {
                s.templates_folder = f;
            }
        }
        if let Some(v) = read("app.json") {
            if let Some(f) = json_str(&v, "attachmentFolderPath") {
                if f != "." && !f.starts_with("./") {
                    s.attachments_folder = f;
                }
            }
        }
        if let Some(v) = read("bookmarks.json") {
            if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
                for it in items {
                    if it.get("type").and_then(|t| t.as_str()) == Some("file") {
                        if let Some(p) = it.get("path").and_then(|x| x.as_str()) {
                            s.bookmarks.push(p.to_string());
                        }
                    }
                }
            }
        }
        s
    }

    pub fn save(&self, root: &Path) -> io::Result<()> {
        let p = root.join(".sumi").join("settings.json");
        let data = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        atomic_write(&p, data.as_bytes())
    }
}

/// Convert an Obsidian/Moment date format (YYYY-MM-DD, dddd …) to chrono's.
pub fn moment_to_chrono(fmt: &str) -> String {
    let tokens: &[(&str, &str)] = &[
        ("YYYY", "%Y"),
        ("YY", "%y"),
        ("MMMM", "%B"),
        ("MMM", "%b"),
        ("MM", "%m"),
        ("M", "%-m"),
        ("DDDD", "%j"),
        ("DD", "%d"),
        ("Do", "%-d"),
        ("D", "%-d"),
        ("dddd", "%A"),
        ("ddd", "%a"),
        ("HH", "%H"),
        ("H", "%-H"),
        ("hh", "%I"),
        ("mm", "%M"),
        ("ss", "%S"),
        ("A", "%p"),
        ("ww", "%V"),
        ("w", "%-V"),
        ("E", "%u"),
    ];
    let mut out = String::new();
    let mut rest = fmt;
    'outer: while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            // [literal]
            if let Some(end) = r.find(']') {
                out.push_str(&r[..end].replace('%', "%%"));
                rest = &r[end + 1..];
                continue;
            }
        }
        for (tok, rep) in tokens {
            if let Some(r) = rest.strip_prefix(tok) {
                out.push_str(rep);
                rest = r;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap();
        if c == '%' {
            out.push_str("%%");
        } else {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Fill `{{title}}`, `{{date}}`, `{{time}}`, `{{date:FORMAT}}` in a template.
pub fn fill_template(tpl: &str, title: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let re = regex::Regex::new(r"\{\{\s*(title|date|time)(?::([^}]*))?\s*\}\}").unwrap();
    re.replace_all(tpl, |c: &regex::Captures| {
        let kind = &c[1];
        let fmt = c.get(2).map(|m| m.as_str().trim());
        match (kind, fmt) {
            ("title", _) => title.to_string(),
            ("date", Some(f)) | ("time", Some(f)) if !f.is_empty() => now.format(&moment_to_chrono(f)).to_string(),
            ("date", _) => now.format("%Y-%m-%d").to_string(),
            _ => now.format("%H:%M").to_string(),
        }
    })
    .into_owned()
}

impl Vault {
    /// Full-text search with operators (see [`Query::parse`]).
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let q = Query::parse(query);
        if q.is_empty() {
            return Vec::new();
        }
        let first = q.first_text();
        let mut hits = Vec::new();
        for n in self.notes.values() {
            let title_l = n.stem.to_lowercase();
            let body_l = n.content.to_lowercase();
            if !q.note_matches(n, &title_l, &body_l) {
                continue;
            }
            let mut lines = Vec::new();
            for (i, line) in n.content.lines().enumerate() {
                if q.line_matches(&line.to_lowercase(), line) {
                    lines.push((i, snippet(line, &first, 120)));
                    if lines.len() >= 5 {
                        break;
                    }
                }
            }
            let title_hit = !first.is_empty() && title_l.contains(&first);
            hits.push(SearchHit { rel: n.rel.clone(), title_hit, lines });
        }
        hits.sort_by(|a, b| b.title_hit.cmp(&a.title_hit).then_with(|| key(&a.rel).cmp(&key(&b.rel))));
        hits.truncate(limit);
        hits
    }

    /// Note-to-note links for the graph: (source rel, target rel).
    pub fn edges(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for n in self.notes.values() {
            let mut seen = BTreeSet::new();
            for l in &n.links {
                if let Some(t) = self.resolve_link(l, &n.rel) {
                    if t != n.rel && seen.insert(t.clone()) {
                        out.push((n.rel.clone(), t));
                    }
                }
            }
        }
        out
    }

    /// Wiki targets that do not resolve to any note: (source rel, target text).
    pub fn unresolved(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for n in self.notes.values() {
            for l in &n.links {
                if l.kind == LinkKind::Wiki && !(l.embed && markdown::is_image_name(&l.target)) && self.resolve_link(l, &n.rel).is_none() {
                    out.push((n.rel.clone(), l.target.clone()));
                }
            }
        }
        out
    }

    /// Create a non-note file (e.g. `.canvas`) with a free name.
    pub fn create_file(&mut self, folder: &str, base: &str, ext: &str, content: &str) -> io::Result<String> {
        if let Some(e) = invalid_name(base).or_else(|| invalid_folder(folder)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
        let mut name = format!("{base}.{ext}");
        let mut i = 1;
        while self.abs(&join_rel(folder, &name)).exists() {
            name = format!("{base} {i}.{ext}");
            i += 1;
        }
        let rel = join_rel(folder, &name);
        let path = self.abs(&rel);
        if let Some(d) = path.parent() {
            fs::create_dir_all(d)?;
        }
        use std::io::Write;
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        f.write_all(content.as_bytes())?;
        self.rescan();
        Ok(rel)
    }

    /// Rename/move any non-note file (canvas, image …).
    pub fn rename_file(&mut self, rel: &str, new_folder: &str, new_name: &str) -> io::Result<String> {
        if let Some(e) = invalid_name(new_name).or_else(|| invalid_folder(new_folder)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, e));
        }
        let new_rel = join_rel(new_folder, new_name.trim());
        if new_rel == rel {
            return Ok(new_rel);
        }
        if self.abs(&new_rel).exists() && key(&new_rel) != key(rel) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "已經有同名的檔案"));
        }
        let dest = self.abs(&new_rel);
        if let Some(d) = dest.parent() {
            fs::create_dir_all(d)?;
        }
        fs::rename(self.abs(rel), dest)?;
        self.rescan();
        Ok(new_rel)
    }

    /// Re-save a Big5 note as UTF-8.
    pub fn convert_to_utf8(&mut self, rel: &str) -> io::Result<()> {
        let k = key(rel);
        let Some(n) = self.notes.get_mut(&k) else { return Ok(()) };
        n.big5 = false;
        n.bom = false;
        let content = n.content.clone();
        // write directly; a snapshot of the old bytes is kept by save()
        self.save(rel, &content)
    }

    /// `.sumi/history/<short name>-<hash>`: always a short, unique folder name,
    /// whatever the depth of the note's path (Windows limits names to 255 characters).
    fn history_dir(&self, rel: &str) -> PathBuf {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key(rel).hash(&mut h);
        let short: String = stem_of(rel).chars().filter(|c| invalid_name(&c.to_string()).is_none()).take(40).collect();
        self.root.join(".sumi").join("history").join(format!("{short}-{:016x}", h.finish()))
    }

    /// The pre-0.2 folder name (whole path flattened), still read for old snapshots.
    fn legacy_history_dir(&self, rel: &str) -> PathBuf {
        let safe: String = rel.chars().map(|c| if c == '/' { '~' } else { c }).collect();
        self.root.join(".sumi").join("history").join(safe)
    }

    /// Keep a note's history when it is renamed or moved.
    fn move_history(&self, old: &str, new: &str) {
        let (a, b) = (self.history_dir(old), self.history_dir(new));
        if a == b {
            return;
        }
        for src in [a, self.legacy_history_dir(old)] {
            if let Ok(rd) = fs::read_dir(&src) {
                if fs::create_dir_all(&b).is_err() {
                    return;
                }
                for e in rd.flatten() {
                    let dest = b.join(e.file_name());
                    if !dest.exists() {
                        let _ = fs::rename(e.path(), dest);
                    }
                }
                let _ = fs::remove_dir(&src);
            }
        }
    }

    /// Keep an older copy of a note (at most one every 5 minutes, 30 per note).
    pub fn snapshot(&self, rel: &str, old: &str) {
        self.snapshot_inner(rel, old, false)
    }

    /// Keep a copy now, even if one was taken a moment ago (used before a restore).
    pub fn snapshot_now(&self, rel: &str, content: &str) {
        self.snapshot_inner(rel, content, true)
    }

    fn snapshot_inner(&self, rel: &str, old: &str, force: bool) {
        let dir = self.history_dir(rel);
        let mut now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut existing = self.snapshots(rel);
        if let Some((t, p)) = existing.first() {
            if !force && now.saturating_sub(*t) < 300 {
                return;
            }
            if fs::read_to_string(p).map_or(false, |c| c == old) {
                return; // identical to the newest copy
            }
            if *t >= now {
                now = *t + 1; // keep file names unique
            }
        }
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let _ = fs::write(dir.join("note.txt"), rel); // which note this folder belongs to
        let _ = fs::write(dir.join(format!("{now}.md")), old);
        existing.insert(0, (now, dir.join(format!("{now}.md"))));
        for (_, p) in existing.iter().skip(30) {
            let _ = fs::remove_file(p);
        }
    }

    /// Saved older versions of a note, newest first: (unix seconds, file).
    pub fn snapshots(&self, rel: &str) -> Vec<(u64, PathBuf)> {
        let mut v: Vec<(u64, PathBuf)> = [self.history_dir(rel), self.legacy_history_dir(rel)]
            .iter()
            .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten())
            .filter_map(|e| {
                let p = e.path();
                let t: u64 = p.file_stem()?.to_str()?.parse().ok()?;
                Some((t, p))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        v
    }

    pub fn is_lossy(&self, rel: &str) -> bool {
        self.get(rel).map_or(false, |n| n.lossy)
    }
}

/// Relative path from a folder to a file, both vault-relative (`../a/b.md`).
pub fn relative_path(from_folder: &str, to: &str) -> String {
    let f: Vec<&str> = from_folder.split('/').filter(|p| !p.is_empty()).collect();
    let t: Vec<&str> = to.split('/').filter(|p| !p.is_empty()).collect();
    let common = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_string(); f.len() - common];
    parts.extend(t[common..].iter().map(|s| s.to_string()));
    parts.join("/")
}

pub struct SearchHit {
    pub rel: String,
    pub title_hit: bool,
    pub lines: Vec<(usize, String)>,
}

fn subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().filter(|c| !c.is_whitespace()).all(|c| it.any(|h| h == c))
}

/// Cut a long line around the first match.
fn snippet(line: &str, term: &str, max_chars: usize) -> String {
    let chars: Vec<char> = line.trim().chars().collect();
    if chars.len() <= max_chars {
        return chars.into_iter().collect();
    }
    let lower: String = chars.iter().collect::<String>().to_lowercase();
    let pos_byte = lower.find(term).unwrap_or(0);
    let pos_char = lower[..pos_byte].chars().count().min(chars.len());
    let start = pos_char.saturating_sub(max_chars / 3);
    let end = (start + max_chars).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    if start > 0 {
        s.insert(0, '…');
    }
    if end < chars.len() {
        s.push('…');
    }
    s
}

/// Join `dest` (which may contain `..`) onto `folder`, returning a vault-relative path.
fn normalize_rel(folder: &str, dest: &str) -> Option<String> {
    let dest = dest.replace('\\', "/");
    let mut parts: Vec<&str> = if dest.starts_with('/') { Vec::new() } else { folder.split('/').filter(|p| !p.is_empty()).collect() };
    for p in dest.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            x => parts.push(x),
        }
    }
    Some(parts.join("/"))
}

/// On Windows, canonicalize() returns `\\?\C:\...`; strip that for display and file:// URIs.
fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest.to_string());
    }
    p
}

pub fn file_uri(path: &Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    if p.starts_with("//") {
        format!("file:{p}")
    } else if p.starts_with('/') {
        format!("file://{p}")
    } else {
        format!("file:///{p}")
    }
}

/// Adapter used by the preview: resolves links relative to the open note.
pub struct PreviewResolver<'a> {
    pub vault: &'a Vault,
    pub from: &'a str,
}

impl LinkResolver for PreviewResolver<'_> {
    fn note_exists(&self, target: &str) -> bool {
        self.vault.resolve_wiki(target, Some(self.from)).is_some()
    }

    fn attachment_uri(&self, name: &str) -> Option<String> {
        if !markdown::is_image_name(name) {
            return None;
        }
        // relative to the note, then vault root, then by file name anywhere
        if let Some(rel) = normalize_rel(parent_of(self.from), name) {
            let p = self.vault.abs(&rel);
            if p.is_file() {
                return Some(file_uri(&p));
            }
        }
        let p = self.vault.abs(name.trim_start_matches('/'));
        if p.is_file() {
            return Some(file_uri(&p));
        }
        let fname = name.rsplit('/').next().unwrap_or(name).to_lowercase();
        let rel = self.vault.attachments.get(&fname)?.first()?;
        Some(file_uri(&self.vault.abs(rel)))
    }

    fn note_text(&self, target: &str) -> Option<(String, String)> {
        let rel = self.vault.resolve_wiki(target, Some(self.from))?;
        let n = self.vault.get(&rel)?;
        Some((n.stem.clone(), n.content.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_vault(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sumi-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("專案")).unwrap();
        fs::create_dir_all(d.join(".obsidian")).unwrap();
        fs::write(d.join("首頁.md"), "連到 [[會議紀錄]] 和 [[專案/計畫|計畫]]\n提到 會議紀錄 但沒連結").unwrap();
        fs::write(d.join("專案/計畫.md"), "回 [首頁](../首頁.md)\r\n第二行 [[會議紀錄#決議]]\r\n").unwrap();
        fs::write(d.join("會議紀錄.md"), "# 會議\n決議：採用 IFRS 16").unwrap();
        fs::write(d.join(".obsidian/app.json"), "{}").unwrap();
        fs::write(d.join("專案/圖.png"), [0u8; 4]).unwrap();
        d
    }

    #[test]
    fn scan_resolve_backlinks_search() {
        let d = tmp_vault("a");
        let v = Vault::open(&d).unwrap();
        assert_eq!(v.note_count(), 3);
        assert!(v.folders.contains("專案"));
        assert!(!v.folders.iter().any(|f| f.starts_with('.')));
        assert_eq!(v.resolve_wiki("會議紀錄", None).as_deref(), Some("會議紀錄.md"));
        assert_eq!(v.resolve_wiki("計畫", None).as_deref(), Some("專案/計畫.md"));
        assert_eq!(v.resolve_wiki("專案/計畫", None).as_deref(), Some("專案/計畫.md"));
        let bl = v.backlinks("會議紀錄.md");
        assert_eq!(bl.len(), 2, "{:?}", bl);
        let bl = v.backlinks("首頁.md");
        assert_eq!(bl.len(), 1);
        assert_eq!(bl[0].0, "專案/計畫.md");
        let um = v.unlinked_mentions("會議紀錄.md");
        assert_eq!(um.len(), 1);
        let hits = v.search("ifrs 決議", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "會議紀錄.md");
        assert_eq!(v.quick_find("會議", 5)[0], "會議紀錄.md");
        let r = PreviewResolver { vault: &v, from: "首頁.md" };
        assert!(r.attachment_uri("圖.png").unwrap().starts_with("file://"));
        assert!(v.get("專案/計畫.md").unwrap().crlf);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn aliases_big5_query_snapshots() {
        let d = tmp_vault("c");
        fs::write(d.join("別名.md"), "---\naliases: [AKA, 另一個名字]\ntags: [財報]\n---\n內容 #稅務/營業稅").unwrap();
        let (big5, _, _) = encoding_rs::BIG5.encode("舊檔案 [[首頁]]\r\n");
        fs::write(d.join("舊.md"), &big5).unwrap();
        let mut v = Vault::open(&d).unwrap();
        assert_eq!(v.resolve_wiki("aka", None).as_deref(), Some("別名.md"));
        assert_eq!(v.resolve_wiki("另一個名字", None).as_deref(), Some("別名.md"));
        assert_eq!(v.quick_find("另一", 3)[0], "別名.md");
        let old = v.get("舊.md").unwrap();
        assert!(old.big5 && !old.lossy && old.content.contains("舊檔案"));
        assert!(v.backlinks("首頁.md").iter().any(|b| b.0 == "舊.md"));
        // save back as Big5
        v.save("舊.md", "改過 [[首頁]]\n").unwrap();
        let bytes = fs::read(d.join("舊.md")).unwrap();
        assert!(String::from_utf8(bytes.clone()).is_err());
        assert_eq!(encoding_rs::BIG5.decode(&bytes).0, "改過 [[首頁]]\r\n");
        assert!(v.save("舊.md", "表情 😀").is_err());
        v.convert_to_utf8("舊.md").unwrap();
        assert!(fs::read_to_string(d.join("舊.md")).unwrap().starts_with("改過"));
        // snapshots: the first save kept the original
        assert!(!v.snapshots("舊.md").is_empty());
        // query operators
        assert_eq!(v.search("tag:財報", 10).len(), 1);
        assert_eq!(v.search("#稅務", 10).len(), 1);
        assert_eq!(v.search("tag:稅務", 10).len(), 1, "nested tag parent matches");
        assert_eq!(v.search("path:專案", 10).len(), 1);
        assert_eq!(v.search("file:會議", 10).len(), 1);
        assert_eq!(v.search("\"採用 IFRS\"", 10).len(), 1);
        assert_eq!(v.search("會議 -IFRS", 10).iter().filter(|h| h.rel == "會議紀錄.md").count(), 0);
        assert_eq!(v.search("/ifrs\\s+16/", 10).len(), 1);
        assert_eq!(v.search("/[unclosed/", 10).len(), 0);
        assert!(!v.edges().is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn paths_cannot_leave_the_vault() {
        let d = tmp_vault("d");
        let mut v = Vault::open(&d).unwrap();
        assert!(v.abs("../x.md").starts_with(&v.root));
        assert!(v.abs("C:/Windows/x.md").starts_with(&v.root));
        assert!(v.abs("a\\..\\..\\x").starts_with(&v.root));
        assert!(v.create_note("../..", "壞", "").is_err());
        assert!(v.create_note("a/../..", "壞", "").is_err());
        assert!(v.create_note("", "a#b", "").is_err());
        assert!(v.create_folder("..", "x").is_err());
        assert!(v.rename_note("首頁.md", "..", "首頁", false).is_err());
        assert!(v.create_file("..", "x", "canvas", "{}").is_err());
        // UTF-16 / binary are read-only
        fs::write(d.join("u16.md"), [0xFFu8, 0xFE, b'h', 0, b'i', 0]).unwrap();
        v.rescan();
        let n = v.get("u16.md").unwrap();
        assert!(n.lossy && n.content == "hi");
        assert!(v.save("u16.md", "x").is_err());
        // forced snapshots are unique and skip duplicates
        v.snapshot_now("首頁.md", "A");
        v.snapshot_now("首頁.md", "A");
        v.snapshot_now("首頁.md", "B");
        assert_eq!(v.snapshots("首頁.md").len(), 2);
        let _ = fs::remove_dir_all(&d);
    }

    /// Random renames/moves must keep every link pointing at the same note and
    /// keep disk and memory in sync.
    #[test]
    fn random_renames_keep_links_resolving() {
        let d = std::env::temp_dir().join(format!("sumi-rr-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for f in ["甲", "乙", "甲/子"] {
            fs::create_dir_all(d.join(f)).unwrap();
        }
        let names = ["筆記", "Note", "會計", "稅務", "筆記"];
        let folders = ["", "甲", "乙", "甲/子"];
        let mut seed: u64 = std::env::var("SUMI_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(12345);
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        // same stem in several folders on purpose
        for (i, n) in names.iter().enumerate() {
            let folder = folders[i % folders.len()];
            let links: Vec<String> = names.iter().map(|t| format!("[[{t}]] [[{t}#h|別]] `[[{t}]]`")).collect();
            let p = if folder.is_empty() { d.join(format!("{n}.md")) } else { d.join(folder).join(format!("{n}.md")) };
            fs::write(p, format!("# h\n{}\r\n", links.join(" "))).unwrap();
        }
        let mut v = Vault::open(&d).unwrap();
        let mut renamed = 0;
        let snapshot = |v: &Vault| -> Vec<(String, Vec<Option<String>>)> {
            v.notes.values().map(|n| (n.rel.clone(), n.links.iter().map(|l| v.resolve_link(l, &n.rel)).collect())).collect()
        };
        for round in 0..40 {
            let before = snapshot(&v);
            let rels: Vec<String> = v.notes.values().map(|n| n.rel.clone()).collect();
            let rel = rels[(next() % rels.len() as u64) as usize].clone();
            let new_stem = if round % 2 == 0 { names[(next() % names.len() as u64) as usize].to_string() } else { format!("{}{}", names[(next() % names.len() as u64) as usize], round) };
            let folder = folders[(next() % folders.len() as u64) as usize];
            if round % 7 == 3 {
                // move a whole folder and check every resolving link still resolves to the moved file
                let before = snapshot(&v);
                let Ok(nf) = v.move_folder("甲/子", if round % 2 == 0 { "乙" } else { "" }, "子").map(|m| m.rel) else { continue };
                let after = snapshot(&v);
                let map = |r: &str| match r.strip_prefix("甲/子/") { Some(x) => format!("{nf}/{x}"), None => r.to_string() };
                for (src, targets) in &before {
                    let now = &after.iter().find(|(s, _)| *s == map(src)).unwrap().1;
                    let expected: Vec<Option<String>> = targets.iter().map(|t| t.as_deref().map(map)).collect();
                    assert_eq!(now, &expected, "folder move broke links in {src}");
                }
                v.move_folder(&nf, "甲", "子").unwrap();
                continue;
            }
            let Ok(new_rel) = v.rename_note(&rel, folder, &new_stem, true).map(|m| m.rel) else { continue };
            // every link that pointed at `rel` now points at `new_rel`; all others unchanged
            renamed += 1;
            let after = snapshot(&v);
            let map = |r: &Option<String>| if r.as_deref() == Some(rel.as_str()) { Some(new_rel.clone()) } else { r.clone() };
            for (src, targets) in &before {
                let src2 = if *src == rel { new_rel.clone() } else { src.clone() };
                let now = &after.iter().find(|(s, _)| *s == src2).unwrap().1;
                let expected: Vec<Option<String>> = targets.iter().map(map).collect();
                assert_eq!(now, &expected, "round {round}: links in {src2} changed meaning after renaming {rel} -> {new_rel}");
            }
            // disk == memory, CRLF kept, code spans untouched
            for n in v.notes.values() {
                let disk = fs::read_to_string(v.abs(&n.rel)).unwrap();
                assert_eq!(disk.replace("\r\n", "\n"), n.content);
                assert!(disk.contains("\r\n"));
                assert!(n.content.contains("`[[筆記]]`"), "code span was rewritten in {}", n.rel);
            }
        }
        assert!(renamed > 20, "only {renamed} renames ran");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn moment_formats() {
        let now = chrono::TimeZone::with_ymd_and_hms(&chrono::Local, 2026, 3, 5, 9, 7, 0).unwrap();
        assert_eq!(now.format(&moment_to_chrono("YYYY-MM-DD")).to_string(), "2026-03-05");
        assert_eq!(now.format(&moment_to_chrono("YYYY/M/D [週]E")).to_string(), "2026/3/5 週4");
        assert_eq!(fill_template("# {{title}}\n{{date}} {{time}} {{date:YYYY年MM月}}", "T", now), "# T\n2026-03-05 09:07 2026年03月");
    }

    #[test]
    fn create_rename_updates_links_trash() {
        let d = tmp_vault("b");
        let mut v = Vault::open(&d).unwrap();
        let m = v.rename_note("會議紀錄.md", "專案", "週會紀錄", true).unwrap();
        let (new_rel, updated) = (m.rel, m.updated);
        assert_eq!(new_rel, "專案/週會紀錄.md");
        assert_eq!(updated, 2);
        assert!(v.get("首頁.md").unwrap().content.contains("[[週會紀錄]]"));
        let plan = fs::read_to_string(d.join("專案/計畫.md")).unwrap();
        assert!(plan.contains("[[週會紀錄#決議]]\r\n"), "{plan}");
        assert_eq!(v.backlinks("專案/週會紀錄.md").len(), 2);

        let n = v.create_note("", "未命名", "").unwrap();
        assert_eq!(n, "未命名.md");
        let n2 = v.create_note("", "未命名", "").unwrap();
        assert_eq!(n2, "未命名 1.md");
        v.save(&n2, "hello [[首頁]]").unwrap();
        assert_eq!(v.backlinks("首頁.md").len(), 2);
        v.trash(&n2).unwrap();
        assert!(!v.contains(&n2));
        assert!(d.join(".trash/未命名 1.md").exists());
        assert!(v.rename_note("未命名.md", "", "首頁", false).is_err());
        assert!(invalid_name("a:b").is_some());
        let _ = fs::remove_dir_all(&d);
    }
}
