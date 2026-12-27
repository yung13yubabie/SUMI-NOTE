//! Export notes to plain HTML files that open in any browser, offline.
//! Useful for printing to PDF or sharing a read-only copy.

use crate::markdown::{self, NOTE_SCHEME};
use crate::vault::{self, PreviewResolver, Vault};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const CSS: &str = r#"
body{font-family:"Microsoft JhengHei","PingFang TC","Noto Sans CJK TC",sans-serif;max-width:860px;margin:2em auto;padding:0 1.2em;line-height:1.7;color:#222}
a{color:#2463c7;text-decoration:none}a:hover{text-decoration:underline}
pre{background:#f4f4f4;padding:.8em;overflow:auto;border-radius:6px}code{background:#f4f4f4;padding:0 .2em;border-radius:3px}
blockquote{border-left:4px solid #ccc;margin:0;padding:.2em 1em;color:#555}
table{border-collapse:collapse}td,th{border:1px solid #ccc;padding:.3em .6em}
img{max-width:100%}.props{font-size:.9em;color:#555;border:1px solid #ddd;border-radius:6px;padding:.4em .8em;margin-bottom:1em}
blockquote[class^=markdown-alert]{border-left:4px solid #086ddd;background:#f3f7fd;padding:.4em 1em;border-radius:4px}
nav{font-size:.9em;margin-bottom:1em}@media print{nav{display:none}}
"#;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Relative URL from the page of `from` (a note rel) to `to` (a file rel), percent-encoding spaces and `#`.
fn rel_url(from: &str, to: &str) -> String {
    let depth = from.matches('/').count();
    let mut s = "../".repeat(depth);
    s.push_str(to);
    s.replace('%', "%25").replace(' ', "%20").replace('#', "%23").replace('?', "%3F")
}

fn html_name(rel: &str) -> String {
    format!("{}.html", rel.trim_end_matches(".md"))
}

/// Render one note to a full HTML page. Returns the page and the attachment files it uses.
pub fn note_html(v: &Vault, rel: &str) -> (String, BTreeSet<String>) {
    let Some(n) = v.get(rel) else { return (String::new(), BTreeSet::new()) };
    let resolver = PreviewResolver { vault: v, from: rel };
    let md = markdown::to_preview(&n.content, &resolver);
    let mut opts = pulldown_cmark::Options::empty();
    opts.insert(pulldown_cmark::Options::ENABLE_TABLES);
    opts.insert(pulldown_cmark::Options::ENABLE_STRIKETHROUGH);
    opts.insert(pulldown_cmark::Options::ENABLE_TASKLISTS);
    opts.insert(pulldown_cmark::Options::ENABLE_FOOTNOTES);
    opts.insert(pulldown_cmark::Options::ENABLE_GFM);
    let mut used = BTreeSet::new();
    let root_uri = vault::file_uri(&v.root);
    let parser = pulldown_cmark::Parser::new_ext(&md, opts).map(|ev| {
        use pulldown_cmark::{Event, Tag};
        match ev {
            Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
                let d = dest_url.to_string();
                let new = if let Some(t) = d.strip_prefix(NOTE_SCHEME) {
                    let t = markdown::percent_decode(t);
                    let p = markdown::split_wiki(&t);
                    match v.resolve_wiki(&p.target, Some(rel)) {
                        Some(r) => rel_url(rel, &html_name(&r)),
                        None => "#".into(),
                    }
                } else if markdown::is_internal_dest(&d) && d.to_lowercase().split('#').next().unwrap_or("").ends_with(".md") {
                    let path = markdown::percent_decode(d.split('#').next().unwrap_or(""));
                    match v.resolve_relative(&path, rel) {
                        Some(r) => rel_url(rel, &html_name(&r)),
                        None => "#".into(),
                    }
                } else {
                    d
                };
                Event::Start(Tag::Link { link_type, dest_url: new.into(), title, id })
            }
            Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
                let d = markdown::percent_decode(&dest_url);
                let new = match d.strip_prefix(&format!("{root_uri}/")) {
                    Some(r) => {
                        used.insert(r.to_string());
                        rel_url(rel, r)
                    }
                    None => d,
                };
                Event::Start(Tag::Image { link_type, dest_url: new.into(), title, id })
            }
            e => e,
        }
    });
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, parser);
    let mut props = String::new();
    if let Some(fm) = markdown::frontmatter(&n.content) {
        if !fm.props.is_empty() {
            props.push_str("<div class=\"props\">");
            for (k, val) in &fm.props {
                props.push_str(&format!("<div><b>{}</b>：{}</div>", esc(k), esc(&val.display())));
            }
            props.push_str("</div>");
        }
    }
    let home = rel_url(rel, "index.html");
    let page = format!(
        "<!DOCTYPE html>\n<html lang=\"zh-Hant\"><head><meta charset=\"utf-8\"><title>{}</title><style>{CSS}</style></head>\n<body><nav><a href=\"{home}\">← 目錄</a></nav>\n<h1>{}</h1>\n{props}{body}</body></html>\n",
        esc(&n.stem),
        esc(&n.stem)
    );
    (page, used)
}

/// Is `p` (which may not exist yet) the folder `root` or inside it? Compares
/// real paths, so `..`, letter case on Windows and short names cannot fool it.
fn inside(p: &Path, root: &Path) -> bool {
    let canon = |x: &Path| -> PathBuf {
        // canonicalize the longest part that exists, then add the rest back
        let mut existing = x.to_path_buf();
        let mut rest = Vec::new();
        while !existing.exists() {
            match (existing.file_name().map(|n| n.to_os_string()), existing.parent()) {
                (Some(n), Some(parent)) => {
                    rest.push(n);
                    existing = parent.to_path_buf();
                }
                _ => break,
            }
        }
        let mut c = fs::canonicalize(&existing).unwrap_or(existing);
        for n in rest.into_iter().rev() {
            c.push(n);
        }
        c
    };
    let (p, r) = (canon(p), canon(root));
    if cfg!(windows) {
        let lower = |x: &Path| x.to_string_lossy().to_lowercase();
        let (p, r) = (lower(&p), lower(&r));
        p == r || p.starts_with(&format!("{}\\", r.trim_end_matches('\\')))
    } else {
        p.starts_with(&r)
    }
}

/// Export the whole vault (or the given notes) into `dest`. Returns the number of pages written.
pub fn export(v: &Vault, dest: &Path, only: Option<&[String]>) -> io::Result<usize> {
    let dest = dest.to_path_buf();
    if inside(&dest, &v.root) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "請選筆記庫以外的資料夾，避免匯出的檔案混進筆記裡"));
    }
    fs::create_dir_all(&dest)?;
    let rels: Vec<String> = match only {
        Some(list) => list.to_vec(),
        None => v.notes.values().map(|n| n.rel.clone()).collect(),
    };
    let mut attachments = BTreeSet::new();
    let mut count = 0;
    for rel in &rels {
        let (page, used) = note_html(v, rel);
        attachments.extend(used);
        let out = join(&dest, &html_name(rel));
        if let Some(d) = out.parent() {
            fs::create_dir_all(d)?;
        }
        fs::write(out, page)?;
        count += 1;
    }
    for a in attachments {
        let src = v.abs(&a);
        let out = join(&dest, &a);
        if let Some(d) = out.parent() {
            fs::create_dir_all(d)?;
        }
        let _ = fs::copy(src, out);
    }
    // index
    let mut list = String::new();
    for rel in &rels {
        list.push_str(&format!("<li><a href=\"{}\">{}</a></li>\n", rel_url("index.html", &html_name(rel)), esc(rel.trim_end_matches(".md"))));
    }
    let name = v.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    fs::write(
        dest.join("index.html"),
        format!("<!DOCTYPE html>\n<html lang=\"zh-Hant\"><head><meta charset=\"utf-8\"><title>{0}</title><style>{CSS}</style></head><body><h1>{0}</h1><ul>\n{list}</ul></body></html>\n", esc(&name)),
    )?;
    Ok(count)
}

fn join(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/') {
        if !part.is_empty() && part != ".." && part != "." {
            p.push(part);
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_with_links_and_images() {
        let d = std::env::temp_dir().join(format!("sumi-export-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("v/子")).unwrap();
        fs::write(d.join("v/甲.md"), "---\ntags: [x]\n---\n連到 [[乙 筆記]] 和 [[不存在]]\n![[圖 1.png]]\n> [!tip] 提示\n> 內容").unwrap();
        fs::write(d.join("v/子/乙 筆記.md"), "回 [[甲]]").unwrap();
        fs::write(d.join("v/子/圖 1.png"), [137u8, 80, 78, 71]).unwrap();
        let v = Vault::open(&d.join("v")).unwrap();
        assert!(export(&v, &d.join("v/out"), None).is_err());
        let n = export(&v, &d.join("out"), None).unwrap();
        assert_eq!(n, 2);
        let a = markdown::percent_decode(&fs::read_to_string(d.join("out/甲.html")).unwrap());
        assert!(a.contains("href=\"子/乙 筆記.html\""), "{a}");
        assert!(a.contains("src=\"子/圖 1.png\""), "{a}");
        assert!(a.contains("<b>tags</b>"), "{a}");
        let b = markdown::percent_decode(&fs::read_to_string(d.join("out/子/乙 筆記.html")).unwrap());
        assert!(b.contains("href=\"../甲.html\""), "{b}");
        assert!(d.join("out/子/圖 1.png").exists());
        assert!(d.join("out/index.html").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
