//! Markdown helpers: wiki-link parsing, code masking, headings and the
//! preview transform that turns `[[links]]` into clickable links.

use regex::Regex;
use std::sync::OnceLock;

/// Scheme used for internal note links in the rendered preview.
pub const NOTE_SCHEME: &str = "sumi-note:";

fn wiki_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(!?)\[\[([^\[\]\n]+?)\]\]").unwrap())
}

fn md_link_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // [text](dest) or ![alt](dest); dest may be <...>
    RE.get_or_init(|| Regex::new(r"(!?)\[([^\]\n]*)\]\((<[^>\n]+>|[^)\s]+)(?:\s+[^)]*)?\)").unwrap())
}

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[\s(（，。、])#([\p{L}\p{N}_/\-]+)").unwrap())
}

/// Replace every byte that sits inside a fenced code block or an inline code
/// span with a space. Byte offsets stay identical to the input, so regex
/// matches found in the masked text can be applied to the original.
pub fn mask_code(text: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let mut out: Vec<u8> = text.as_bytes().to_vec();
    // Let a real CommonMark parser find code: fences inside quotes/callouts and
    // list items, indented code blocks and inline code spans.
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (ev, range) in Parser::new_ext(text, opts).into_offset_iter() {
        match ev {
            Event::Start(Tag::CodeBlock(_)) | Event::Code(_) => {
                let end = range.end.min(out.len());
                mask(&mut out, range.start, end)
            }
            _ => {}
        }
    }
    // Only whole characters inside code were replaced by ASCII spaces, so this is valid UTF-8.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Code and `%%comments%%` blanked out (same byte length as the input).
pub fn mask_code_and_comments(text: &str) -> String {
    let masked = mask_code(text);
    let mut out = masked.clone().into_bytes();
    for m in comment_re().find_iter(&masked) {
        mask(&mut out, m.start(), m.end());
    }
    String::from_utf8(out).unwrap_or(masked)
}

/// Code, comments and every link span blanked out: what is left is plain prose.
pub fn mask_code_and_links(text: &str) -> String {
    let masked = mask_code_and_comments(text);
    let mut out = masked.clone().into_bytes();
    for m in wiki_re().find_iter(&masked) {
        mask(&mut out, m.start(), m.end());
    }
    for m in md_link_re().find_iter(&masked) {
        mask(&mut out, m.start(), m.end());
    }
    String::from_utf8(out).unwrap_or(masked)
}

fn mask(out: &mut [u8], start: usize, end: usize) {
    for b in &mut out[start..end] {
        if *b != b'\n' && *b != b'\r' {
            *b = b' ';
        }
    }
}

/// The parts of a `[[target#heading|alias]]` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiParts {
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
}

pub fn split_wiki(inner: &str) -> WikiParts {
    let (main, alias) = match inner.split_once('|') {
        // inside tables Obsidian writes `[[note\|alias]]`
        Some((m, a)) => (m.strip_suffix('\\').unwrap_or(m), Some(a.trim().to_string())),
        None => (inner, None),
    };
    let (target, heading) = match main.split_once('#') {
        Some((t, h)) => (t, Some(h.trim().to_string())),
        None => (main, None),
    };
    WikiParts {
        target: target.trim().to_string(),
        heading,
        alias: alias.filter(|a| !a.is_empty()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    Wiki,
    Markdown,
}

/// An outgoing link found in a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub kind: LinkKind,
    /// For wiki links: the target name. For markdown links: the decoded relative path.
    pub target: String,
    pub embed: bool,
    /// 0-based line number.
    pub line: usize,
    /// Byte range of the whole link in the note text.
    pub start: usize,
    pub end: usize,
}

fn line_of(text: &str, byte: usize) -> usize {
    text.as_bytes()[..byte].iter().filter(|&&b| b == b'\n').count()
}

/// Find all wiki links and links to `.md` files outside code.
pub fn extract_links(text: &str) -> Vec<Link> {
    let masked = mask_code(text);
    let mut links = Vec::new();
    for cap in wiki_re().captures_iter(&masked) {
        let m = cap.get(0).unwrap();
        let inner = &text[cap.get(2).unwrap().range()];
        let parts = split_wiki(inner);
        if parts.target.is_empty() {
            continue; // [[#heading]] points into the same note
        }
        links.push(Link {
            kind: LinkKind::Wiki,
            target: parts.target,
            embed: !cap.get(1).unwrap().as_str().is_empty(),
            line: line_of(text, m.start()),
            start: m.start(),
            end: m.end(),
        });
    }
    for cap in md_link_re().captures_iter(&masked) {
        let m = cap.get(0).unwrap();
        if !cap.get(1).unwrap().as_str().is_empty() {
            continue; // image
        }
        let dest = clean_dest(&text[cap.get(3).unwrap().range()]);
        if !is_internal_dest(&dest) {
            continue;
        }
        let path = dest.split('#').next().unwrap_or("").to_string();
        if !path.to_lowercase().ends_with(".md") {
            continue;
        }
        links.push(Link {
            kind: LinkKind::Markdown,
            target: path,
            embed: false,
            line: line_of(text, m.start()),
            start: m.start(),
            end: m.end(),
        });
    }
    links.sort_by_key(|l| l.start);
    links
}

/// Strip `<...>` and percent-decode a link destination.
pub fn clean_dest(dest: &str) -> String {
    let d = dest.trim();
    let d = d.strip_prefix('<').and_then(|x| x.strip_suffix('>')).unwrap_or(d);
    percent_decode(d)
}

pub fn is_internal_dest(dest: &str) -> bool {
    !(dest.is_empty() || dest.contains("://") || dest.starts_with("mailto:") || dest.starts_with('#') || dest.starts_with(NOTE_SCHEME))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn encode_dest(s: &str) -> String {
    s.replace('%', "%25").replace('<', "%3C").replace('>', "%3E").replace('\n', " ")
}

fn escape_label(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '[' | ']' | '\\' | '*' | '_' | '`') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// A heading found in the note (outside code blocks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub title: String,
    pub line: usize,
    pub byte: usize,
}

pub fn headings(text: &str) -> Vec<Heading> {
    let mut masked = mask_code(text);
    if let Some(f) = frontmatter(text) {
        // blank out the front matter so `# comments` there are not headings
        let blank: String = masked.as_bytes()[..f.end].iter().map(|&b| if b == b'\n' { '\n' } else { ' ' }).collect();
        masked.replace_range(..f.end, &blank);
    }
    let mut out = Vec::new();
    let mut pos = 0;
    for (i, line) in masked.split_inclusive('\n').enumerate() {
        let start = pos;
        pos += line.len();
        let t = line.trim_end();
        let hashes = t.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && (t.len() == hashes || t.as_bytes()[hashes] == b' ') {
            let orig = text[start..start + t.len()].to_string();
            let title = orig[hashes..].trim().trim_end_matches('#').trim().to_string();
            if !title.is_empty() {
                out.push(Heading { level: hashes, title, line: i, byte: start });
            }
        }
    }
    out
}

/// `#tags` in the note, outside code.
pub fn tags(text: &str) -> Vec<String> {
    let fm = frontmatter(text);
    let mut out: Vec<String> = fm.as_ref().map(|f| f.tags()).unwrap_or_default();
    out.dedup();
    let masked = mask_code(&text[fm.map(|f| f.end).unwrap_or(0)..]);
    for line in masked.lines() {
        if line.trim_start().starts_with('#') && line.trim_start().chars().nth(1).map_or(false, |c| c == '#' || c == ' ') {
            continue; // heading
        }
        for cap in tag_re().captures_iter(line) {
            let t = cap[1].to_string();
            if t.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// What the preview transform needs from the vault.
pub trait LinkResolver {
    /// Returns true if the wiki target exists as a note.
    fn note_exists(&self, target: &str) -> bool;
    /// `file://` URI for an attachment (image) named in an embed or a relative image path.
    fn attachment_uri(&self, name: &str) -> Option<String>;
    /// Text of an embedded note `![[target]]` (whole note), with its display name.
    fn note_text(&self, target: &str) -> Option<(String, String)> {
        let _ = target;
        None
    }
}

const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp", "webp", "svg"];

pub fn is_image_name(name: &str) -> bool {
    let l = name.to_lowercase();
    IMAGE_EXT.iter().any(|e| l.ends_with(&format!(".{e}")))
}

// ---------------------------------------------------------------- frontmatter

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropValue {
    Text(String),
    List(Vec<String>),
}

impl PropValue {
    pub fn items(&self) -> Vec<String> {
        match self {
            PropValue::Text(s) if s.is_empty() => Vec::new(),
            PropValue::Text(s) => vec![s.clone()],
            PropValue::List(v) => v.clone(),
        }
    }
    pub fn display(&self) -> String {
        match self {
            PropValue::Text(s) => s.clone(),
            PropValue::List(v) => v.join("、"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Frontmatter {
    /// Byte offset just after the closing `---` line.
    pub end: usize,
    pub props: Vec<(String, PropValue)>,
}

impl Frontmatter {
    pub fn get(&self, key: &str) -> Option<&PropValue> {
        self.props.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
    }
    pub fn aliases(&self) -> Vec<String> {
        let mut out = Vec::new();
        for k in ["aliases", "alias"] {
            if let Some(v) = self.get(k) {
                out.extend(v.items());
            }
        }
        out.into_iter().filter(|s| !s.trim().is_empty()).collect()
    }
    pub fn tags(&self) -> Vec<String> {
        let mut out = Vec::new();
        for k in ["tags", "tag"] {
            if let Some(v) = self.get(k) {
                for t in v.items() {
                    for t in t.split([',', ' ']) {
                        let t = t.trim().trim_start_matches('#');
                        if !t.is_empty() {
                            out.push(t.to_string());
                        }
                    }
                }
            }
        }
        out
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// Parse a YAML front matter block (the simple key/value and list forms
/// Obsidian writes). Unknown structures are kept as raw text.
pub fn frontmatter(text: &str) -> Option<Frontmatter> {
    let rest = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"))?;
    let start = text.len() - rest.len();
    let mut pos = start;
    let mut body_end = None;
    for line in rest.split_inclusive('\n') {
        let t = line.trim_end();
        if t == "---" || t == "..." {
            body_end = Some((pos, pos + line.len()));
            break;
        }
        pos += line.len();
    }
    let (bend, end) = body_end?;
    let body = &text[start..bend];
    let mut props: Vec<(String, PropValue)> = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let t = line.trim();
        if indented || t.starts_with("- ") || t == "-" {
            if let Some(item) = t.strip_prefix('-') {
                if let Some((_, v)) = props.last_mut() {
                    let item = unquote(item);
                    match v {
                        PropValue::List(l) => l.push(item),
                        PropValue::Text(s) if s.is_empty() => *v = PropValue::List(vec![item]),
                        PropValue::Text(s) => s.push_str(&format!(" {t}")),
                    }
                }
            } else if let Some((_, PropValue::Text(s))) = props.last_mut() {
                if !s.is_empty() {
                    s.push(' ');
                }
                s.push_str(t);
            }
            continue;
        }
        if let Some((k, v)) = t.split_once(':') {
            let v = v.trim();
            let value = if v.starts_with('[') && v.ends_with(']') {
                PropValue::List(v[1..v.len() - 1].split(',').map(unquote).filter(|s| !s.is_empty()).collect())
            } else {
                PropValue::Text(unquote(v))
            };
            props.push((unquote(k), value));
        }
    }
    Some(Frontmatter { end, props })
}

// ---------------------------------------------------------------- blocks & sections

fn block_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)[ \t]\^([A-Za-z0-9-]+)[ \t]*$").unwrap())
}

/// Line (0-based) that carries `^id`.
pub fn block_line(text: &str, id: &str) -> Option<usize> {
    let masked = mask_code(text);
    for cap in block_id_re().captures_iter(&masked) {
        if cap[1].eq_ignore_ascii_case(id) {
            return Some(line_of(text, cap.get(0).unwrap().start()));
        }
    }
    None
}

/// The paragraph (or list item) holding `^id`, without the marker.
pub fn block_text(text: &str, id: &str) -> Option<String> {
    let line = block_line(text, id)?;
    let lines: Vec<&str> = text.lines().collect();
    let is_item = |l: &str| {
        let t = l.trim_start();
        t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || t.chars().next().map_or(false, |c| c.is_ascii_digit())
    };
    let mut start = line;
    if !is_item(lines[line]) {
        let is_heading = |l: &str| l.trim_start().starts_with('#') && l.trim_start().trim_start_matches('#').starts_with(' ');
        while start > 0 && !lines[start - 1].trim().is_empty() && !is_item(lines[start - 1]) && !is_heading(lines[start - 1]) {
            start -= 1;
        }
    }
    let out = lines[start..=line].join("\n");
    Some(block_id_re().replace_all(&out, "").to_string())
}

/// The section under heading `h` (heading line included, until the next heading of the same or higher level).
pub fn section_text(text: &str, h: &str) -> Option<String> {
    let hs = headings(text);
    let hl = h.trim().to_lowercase();
    let i = hs.iter().position(|x| x.title.to_lowercase() == hl)?;
    let level = hs[i].level;
    let start = hs[i].byte;
    let end = hs[i + 1..].iter().find(|x| x.level <= level).map(|x| x.byte).unwrap_or(text.len());
    Some(text[start..end].trim_end().to_string())
}

// ---------------------------------------------------------------- callouts

/// Obsidian callout types and their Chinese labels (lower-case keys).
pub const CALLOUTS: &[(&str, &str, char, [u8; 3])] = &[
    ("note", "筆記", '✎', [8, 109, 221]),
    ("abstract", "摘要", '≡', [0, 176, 255]),
    ("summary", "摘要", '≡', [0, 176, 255]),
    ("tldr", "重點", '≡', [0, 176, 255]),
    ("info", "資訊", 'ℹ', [8, 109, 221]),
    ("todo", "待辦", '☑', [8, 109, 221]),
    ("tip", "提示", '💡', [0, 191, 165]),
    ("hint", "提示", '💡', [0, 191, 165]),
    ("important", "重要", '❗', [0, 191, 165]),
    ("success", "成功", '✔', [8, 185, 78]),
    ("check", "完成", '✔', [8, 185, 78]),
    ("done", "完成", '✔', [8, 185, 78]),
    ("question", "問題", '❓', [236, 117, 0]),
    ("help", "說明", '❓', [236, 117, 0]),
    ("faq", "常見問題", '❓', [236, 117, 0]),
    ("warning", "注意", '⚠', [236, 117, 0]),
    ("caution", "小心", '⚠', [236, 117, 0]),
    ("attention", "注意", '⚠', [236, 117, 0]),
    ("failure", "失敗", '✖', [233, 49, 71]),
    ("fail", "失敗", '✖', [233, 49, 71]),
    ("missing", "缺少", '✖', [233, 49, 71]),
    ("danger", "危險", '⚡', [233, 49, 71]),
    ("error", "錯誤", '⚡', [233, 49, 71]),
    ("bug", "錯誤", '🐞', [233, 49, 71]),
    ("example", "範例", '☰', [120, 82, 238]),
    ("quote", "引用", '❝', [158, 158, 158]),
    ("cite", "引用", '❝', [158, 158, 158]),
];

fn callout_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^([ \t]*>[ \t]*)\[!([A-Za-z-]+)\][+-]?[ \t]*(.*)$").unwrap())
}

fn comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)%%.*?%%").unwrap())
}

// ---------------------------------------------------------------- preview transform

/// Turn Obsidian-style syntax into plain CommonMark the viewer understands:
/// `[[note]]` -> `[note](<sumi-note:note>)`, `![[img.png]]` -> image,
/// `![[note]]` -> the note's text in a quote block, callouts, comments,
/// block ids, and relative image paths -> absolute `file://` URIs.
/// Front matter is removed (it is shown separately as properties).
pub fn to_preview(text: &str, r: &dyn LinkResolver) -> String {
    let mut ctx = EmbedCtx { chain: Vec::new(), budget: 300_000 };
    to_preview_ctx(text, r, &mut ctx)
}

/// Limits for note embeds: no note twice in one chain, at most 3 levels,
/// and a total size budget so many embeds cannot freeze the preview.
struct EmbedCtx {
    chain: Vec<String>,
    budget: usize,
}

fn task_marker_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^([ \t]*(?:>[ \t]*)*(?:[-*+]|\d+[.)])[ \t]+)\[( |x|X)\]").unwrap())
}

fn to_preview_ctx(text: &str, r: &dyn LinkResolver, ctx: &mut EmbedCtx) -> String {
    let body_start = frontmatter(text).map(|f| f.end).unwrap_or(0);
    let text = &text[body_start..];
    let masked = mask_code(text);
    // Collect replacements (start, end, new text), then apply in order.
    let mut reps: Vec<(usize, usize, String)> = Vec::new();
    for m in comment_re().find_iter(&masked) {
        reps.push((m.start(), m.end(), String::new()));
    }
    let overlaps = |reps: &Vec<(usize, usize, String)>, s: usize, e: usize| reps.iter().any(|(a, b, _)| s < *b && *a < e);
    for cap in wiki_re().captures_iter(&masked) {
        let m = cap.get(0).unwrap();
        if overlaps(&reps, m.start(), m.end()) {
            continue;
        }
        let embed = !cap.get(1).unwrap().as_str().is_empty();
        let inner = &text[cap.get(2).unwrap().range()];
        let p = split_wiki(inner);
        if embed && is_image_name(&p.target) {
            let new = match r.attachment_uri(&p.target) {
                Some(uri) => format!("![{}](<{}>)", escape_label(&p.target), encode_dest(&uri)),
                None => format!("*（找不到圖片：{}）*", escape_label(&p.target)),
            };
            reps.push((m.start(), m.end(), new));
            continue;
        }
        if embed && !p.target.is_empty() {
            if let Some(new) = embed_block(&p, r, ctx, line_prefix(text, m.start())) {
                reps.push((m.start(), m.end(), new));
                continue;
            }
        }
        let label = match (&p.alias, &p.heading) {
            (Some(a), _) => a.clone(),
            (None, Some(h)) if p.target.is_empty() => h.trim_start_matches('^').to_string(),
            (None, Some(h)) => format!("{} › {}", p.target, h.trim_start_matches('^')),
            (None, None) => p.target.clone(),
        };
        let mut dest = String::from(NOTE_SCHEME);
        dest.push_str(&p.target);
        if let Some(h) = &p.heading {
            dest.push('#');
            dest.push_str(h);
        }
        let missing = !p.target.is_empty() && !r.note_exists(&p.target);
        let shown = if embed { format!("↪ {label}") } else { label };
        let shown = if missing { format!("{shown}（未建立）") } else { shown };
        reps.push((m.start(), m.end(), format!("[{}](<{}>)", escape_label(&shown), encode_dest(&dest))));
    }
    for cap in md_link_re().captures_iter(&masked) {
        let m = cap.get(0).unwrap();
        if cap.get(1).unwrap().as_str().is_empty() || overlaps(&reps, m.start(), m.end()) {
            continue; // only images here
        }
        let dest = clean_dest(&text[cap.get(3).unwrap().range()]);
        if !is_internal_dest(&dest) {
            continue;
        }
        if let Some(uri) = r.attachment_uri(&dest) {
            let alt = &text[cap.get(2).unwrap().range()];
            reps.push((m.start(), m.end(), format!("![{alt}](<{}>)", encode_dest(&uri))));
        }
    }
    for cap in block_id_re().captures_iter(&masked) {
        let m = cap.get(0).unwrap();
        if !overlaps(&reps, m.start(), m.end()) {
            reps.push((m.start(), m.end(), String::new()));
        }
    }
    for cap in callout_re().captures_iter(&masked) {
        let m = cap.get(0).unwrap();
        if overlaps(&reps, m.start(), m.end()) {
            continue;
        }
        let prefix = &text[cap.get(1).unwrap().range()];
        let kind = cap[2].to_lowercase();
        let title = text[cap.get(3).unwrap().range()].trim();
        let known = CALLOUTS.iter().any(|c| c.0 == kind);
        let id = if known { kind.to_uppercase() } else { "NOTE".to_string() };
        let mut new = format!("{prefix}[!{id}]");
        if !title.is_empty() {
            new.push_str(&format!("\n{prefix}**{title}**\n{}", prefix.trim_end()));
        }
        reps.push((m.start(), m.end(), new));
    }
    reps.sort_by_key(|r| r.0);
    let mut out = String::with_capacity(text.len() + reps.len() * 16);
    let mut last = 0;
    for (s, e, new) in reps {
        if s < last {
            continue;
        }
        out.push_str(&text[last..s]);
        out.push_str(&new);
        last = e;
    }
    out.push_str(&text[last..]);
    out
}

/// The text on the same line before `byte` (used to keep quote prefixes when embedding).
fn line_prefix(text: &str, byte: usize) -> &str {
    let ls = text[..byte].rfind('\n').map(|i| i + 1).unwrap_or(0);
    &text[ls..byte]
}

fn embed_block(p: &WikiParts, r: &dyn LinkResolver, ctx: &mut EmbedCtx, prefix: &str) -> Option<String> {
    let key = p.target.to_lowercase();
    if ctx.chain.contains(&key) || ctx.chain.len() >= 3 || ctx.budget == 0 {
        return None; // shown as a plain link instead
    }
    let (name, full) = r.note_text(&p.target)?;
    let mut title = name.clone();
    let body = match &p.heading {
        Some(h) if h.starts_with('^') => {
            title = format!("{name} › {h}");
            block_text(&full, &h[1..]).unwrap_or_else(|| format!("*（找不到區塊 {h}）*"))
        }
        Some(h) => {
            title = format!("{name} › {h}");
            section_text(&full, h).unwrap_or_else(|| format!("*（找不到標題 {h}）*"))
        }
        None => {
            let start = frontmatter(&full).map(|f| f.end).unwrap_or(0);
            full[start..].to_string()
        }
    };
    if body.len() > ctx.budget {
        return None;
    }
    ctx.chain.push(key);
    let rendered = to_preview_ctx(&body, r, ctx);
    ctx.chain.pop();
    ctx.budget = ctx.budget.saturating_sub(rendered.len());
    // embedded tasks are shown, but can only be ticked in their own note
    let rendered = task_marker_re()
        .replace_all(&rendered, |c: &regex::Captures| format!("{}{}", &c[1], if &c[2] == " " { "☐" } else { "☑" }))
        .into_owned();
    // Only a quote prefix is safe to repeat on every line.
    let q = if prefix.trim().chars().all(|c| c == '>' || c == ' ') { prefix.to_string() } else { String::new() };
    let mut out = String::new();
    let mut dest = format!("{NOTE_SCHEME}{}", p.target);
    if let Some(h) = &p.heading {
        dest.push('#');
        dest.push_str(h);
    }
    out.push_str(&format!("\n{q}> **↪ [{}](<{}>)**\n{q}>\n", escape_label(&title), encode_dest(&dest)));
    for line in rendered.lines() {
        out.push_str(&format!("{q}> {line}\n"));
    }
    out.push_str(&format!("{q}\n"));
    Some(out)
}

/// Block ids (`^id`) in the note, for `[[note#^` completion.
pub fn block_ids(text: &str) -> Vec<String> {
    let masked = mask_code(text);
    block_id_re().captures_iter(&masked).map(|c| c[1].to_string()).collect()
}

#[allow(dead_code)]
/// Replace wiki links whose target satisfies `matches` with `new_target`,
/// keeping heading and alias. Returns None if nothing changed.
pub fn rewrite_wiki_targets(text: &str, matches: &dyn Fn(&str) -> bool, new_target: &str) -> Option<String> {
    let masked = mask_code(text);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut changed = false;
    for cap in wiki_re().captures_iter(&masked) {
        let inner_m = cap.get(2).unwrap();
        let inner = &text[inner_m.range()];
        let p = split_wiki(inner);
        if p.target.is_empty() || !matches(&p.target) {
            continue;
        }
        let mut new_inner = new_target.to_string();
        if let Some(h) = &p.heading {
            new_inner.push('#');
            new_inner.push_str(h);
        }
        if let Some(a) = &p.alias {
            new_inner.push('|');
            new_inner.push_str(a);
        }
        out.push_str(&text[last..inner_m.start()]);
        out.push_str(&new_inner);
        last = inner_m.end();
        changed = true;
    }
    if !changed {
        return None;
    }
    out.push_str(&text[last..]);
    Some(out)
}

/// If the cursor (char index) sits right after an unfinished `[[query`,
/// returns (byte offset where the query starts, query).
pub fn open_wiki_query(text: &str, cursor_char: usize) -> Option<(usize, String)> {
    let byte = text.char_indices().nth(cursor_char).map(|(b, _)| b).unwrap_or(text.len());
    let before = &text[..byte];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &before[line_start..];
    let open = line.rfind("[[")?;
    let q = &line[open + 2..];
    if q.contains("]]") || q.contains('[') || q.contains('|') || q.matches('#').count() > 1 || q.chars().count() > 80 {
        return None;
    }
    Some((line_start + open + 2, q.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct R;
    impl LinkResolver for R {
        fn note_exists(&self, t: &str) -> bool {
            t == "存在"
        }
        fn attachment_uri(&self, n: &str) -> Option<String> {
            if n.ends_with("a.png") { Some("file:///v/a.png".into()) } else { None }
        }
    }

    #[test]
    fn wiki_parts() {
        assert_eq!(
            split_wiki("筆記 A#第一節|別名"),
            WikiParts { target: "筆記 A".into(), heading: Some("第一節".into()), alias: Some("別名".into()) }
        );
        assert_eq!(split_wiki("x").alias, None);
    }

    #[test]
    fn masks_code() {
        let t = "a `[[x]]` b\n```\n[[y]]\n```\n[[z]]";
        let links = extract_links(t);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "z");
        assert_eq!(links[0].line, 4);
        assert_eq!(mask_code(t).len(), t.len());
    }

    #[test]
    fn cjk_links_and_md_links() {
        let t = "見 [[會計準則|準則]] 與 [其他](資料夾/其他%20筆記.md) 和 [外部](https://a.b/c.md)\n![[a.png]]";
        let l = extract_links(t);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].target, "會計準則");
        assert_eq!(l[1].kind, LinkKind::Markdown);
        assert_eq!(l[1].target, "資料夾/其他 筆記.md");
        assert!(l[2].embed);
    }

    #[test]
    fn preview_transform() {
        let t = "[[存在]] [[新的#節|別]] ![[a.png]] ![x](img/a.png) `[[不要]]`";
        let p = to_preview(t, &R);
        assert!(p.contains("[存在](<sumi-note:存在>)"), "{p}");
        assert!(p.contains("[別（未建立）](<sumi-note:新的#節>)"), "{p}");
        assert!(p.contains("![a.png](<file:///v/a.png>)"), "{p}");
        assert!(p.contains("![x](<file:///v/a.png>)"), "{p}");
        assert!(p.contains("`[[不要]]`"), "{p}");
    }

    #[test]
    fn rewrite() {
        let t = "[[舊]] [[舊#h|a]] [[別的]] `[[舊]]`";
        let out = rewrite_wiki_targets(t, &|x| x == "舊", "新").unwrap();
        assert_eq!(out, "[[新]] [[新#h|a]] [[別的]] `[[舊]]`");
    }

    #[test]
    fn headings_and_tags() {
        let t = "# 標題\n```\n# 不是\n```\n## 第二 ##\n內容 #會計 #2024 #專案/子";
        let h = headings(t);
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].title, "第二");
        assert_eq!(tags(t), vec!["會計".to_string(), "專案/子".to_string()]);
    }

    #[test]
    fn autocomplete_query() {
        let t = "abc [[會計";
        let n = t.chars().count();
        assert_eq!(open_wiki_query(t, n), Some((6, "會計".into())));
        assert_eq!(open_wiki_query("[[x]] y", 7), None);
        assert_eq!(open_wiki_query("[[筆記#標", 6), Some((2, "筆記#標".into())));
    }

    #[test]
    fn frontmatter_props() {
        let t = "---\ntitle: \"測試\"\naliases: [甲, 乙]\ntags:\n  - 會計\n  - '#稅務'\nempty:\n---\n# 標題\n內容";
        let f = frontmatter(t).unwrap();
        assert_eq!(f.aliases(), vec!["甲".to_string(), "乙".to_string()]);
        assert_eq!(f.tags(), vec!["會計".to_string(), "稅務".to_string()]);
        assert_eq!(f.get("title"), Some(&PropValue::Text("測試".into())));
        assert!(t[f.end..].starts_with("# 標"));
        assert_eq!(headings(t).len(), 1);
        assert!(tags(t).contains(&"會計".to_string()));
        assert!(frontmatter("no fm").is_none());
        assert!(frontmatter("---\nunclosed").is_none());
    }

    #[test]
    fn blocks_sections_callouts_embeds() {
        let t = "# A\n第一段\n續 ^abc\n\n## B\n- 項目 ^li\n- 另一\n# C\nc";
        assert_eq!(block_line(t, "abc"), Some(2));
        assert_eq!(block_text(t, "abc").unwrap(), "第一段\n續");
        assert_eq!(block_text(t, "li").unwrap(), "- 項目");
        assert_eq!(section_text(t, "b").unwrap(), "## B\n- 項目 ^li\n- 另一");
        assert!(section_text(t, "A").unwrap().contains("## B"));
        let p = to_preview("> [!warning] 小心這裡\n> 內容\n%%隱藏%%可見 ^xyz", &R);
        assert!(p.starts_with("> [!WARNING]\n> **小心這裡**\n>\n> 內容"), "{p}");
        assert!(!p.contains("隱藏") && p.contains("可見") && !p.contains("^xyz"), "{p}");
        struct E;
        impl LinkResolver for E {
            fn note_exists(&self, _: &str) -> bool { true }
            fn attachment_uri(&self, _: &str) -> Option<String> { None }
            fn note_text(&self, t: &str) -> Option<(String, String)> {
                // self-embedding must not recurse forever
                Some((t.to_string(), format!("---\na: 1\n---\n# H\n內容 ![[{t}]]\n")))
            }
        }
        let p = to_preview("前\n![[甲]]\n後", &E);
        assert!(p.contains("> **↪ [甲](<sumi-note:甲>)**"), "{p}");
        assert!(p.contains("> # H"), "{p}");
        assert!(!p.contains("a: 1"), "{p}");
        let p = to_preview("![[甲#H]]", &E);
        assert!(p.contains("甲 › H"), "{p}");
    }

    #[test]
    fn decode() {
        assert_eq!(percent_decode("a%20b%E4%B8%AD"), "a b中");
        assert_eq!(percent_decode("100%"), "100%");
    }
}

#[cfg(test)]
mod fuzz {
    use super::*;

    struct R;
    impl LinkResolver for R {
        fn note_exists(&self, t: &str) -> bool {
            t.len() % 2 == 0
        }
        fn attachment_uri(&self, n: &str) -> Option<String> {
            Some(format!("file:///v/{n}"))
        }
        fn note_text(&self, t: &str) -> Option<(String, String)> {
            Some((t.to_string(), format!("# {t}\n![[{t}]] ![[{t}#{t}]] ^b\n")))
        }
    }

    /// Throw random mixes of Markdown syntax, CJK, emoji and odd characters at every parser.
    #[test]
    fn no_panics_on_random_input() {
        let pieces = [
            "[[", "]]", "![[", "|", "#", "^", "^id", "`", "```", "~~~", "\n", "\r\n", "---\n", "> ", "> [!note] ", "%%", "- [ ] ", "* ", "1. ",
            "中文", "測試", "😀", "👨‍👩‍👧", "İ", "é", "\u{301}", "a", "B", " ", "\t", "(", ")", "[", "]", "<", ">", "%20", "%", "/", "..", "\\", ":", "tags: [x]\n", "aliases:\n  - y\n",
        ];
        let mut seed: u64 = 0x9E3779B97F4A7C15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..3000 {
            let len = (next() % 40) as usize;
            let mut s = String::new();
            for _ in 0..len {
                s.push_str(pieces[(next() % pieces.len() as u64) as usize]);
            }
            let _ = mask_code(&s);
            let _ = extract_links(&s);
            let _ = headings(&s);
            let _ = tags(&s);
            let _ = frontmatter(&s);
            let _ = to_preview(&s, &R);
            let _ = block_ids(&s);
            let _ = block_text(&s, "id");
            let _ = section_text(&s, "中文");
            let _ = rewrite_wiki_targets(&s, &|_| true, "新");
            let n = s.chars().count();
            for c in 0..=n {
                let _ = open_wiki_query(&s, c);
            }
            let _ = crate::app::find_matches_for_test(&s, "i");
            let _ = crate::vault::Query::parse(&s);
            let job = crate::highlight::layout(
                &s,
                14.0,
                &crate::highlight::Palette {
                    text: eframe::egui::Color32::WHITE,
                    weak: eframe::egui::Color32::GRAY,
                    strong: eframe::egui::Color32::WHITE,
                    link: eframe::egui::Color32::BLUE,
                    code_bg: eframe::egui::Color32::BLACK,
                    code: eframe::egui::Color32::YELLOW,
                },
            );
            let covered: usize = job.sections.iter().map(|x| x.byte_range.end.0 - x.byte_range.start.0).sum();
            assert_eq!(covered, s.len(), "highlight must cover every byte: {s:?}");
        }
    }
}
