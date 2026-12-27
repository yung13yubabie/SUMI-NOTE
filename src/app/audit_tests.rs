//! Adversarial tests from the independent audit. Each one reproduced a real
//! bug; after the fixes they assert the correct behaviour.

use super::*;
use crate::vault::Vault;
use std::fs;
use std::time::{Duration, SystemTime};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sumi-audit-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn app_with(v: Vault) -> SumiApp {
    let mut app = SumiApp::blank(Config::default(), None, "glow".into());
    app.vault = Some(v);
    app
}

/// Make an "external" write whose mtime certainly differs from ours.
fn external_write(p: &Path, text: &str) {
    fs::write(p, text).unwrap();
    let f = fs::File::options().write(true).open(p).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
}

// ------------------------------------------------------------------ data loss

/// BUG: any `Vault::rescan()` (focus regained, Rescan command, image drop,
/// delete, canvas creation …) refreshes the index mtime, so `changed_on_disk`
/// no longer sees an external edit and the next autosave silently overwrites
/// it. With a snapshot taken < 5 min earlier the external text is gone for good.
#[test]
fn audit_rescan_defeats_external_change_detection() {
    let d = dir("ext");
    fs::write(d.join("帳.md"), "原始\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    app.open_note("帳.md", true);
    // first save of the session: takes the (rate-limiting) snapshot
    app.n.buf = "我的第一版\n".into();
    app.n.dirty = true;
    assert!(app.save_current());
    // user keeps typing …
    app.n.buf.push_str("還沒存的字\n");
    app.n.dirty = true;
    // … meanwhile another program / sync tool changes the file
    external_write(&d.join("帳.md"), "同事在外部寫的重要內容\n");
    // something triggers a rescan (refresh_on_focus, Rescan, drop image, delete other file …)
    app.vault.as_mut().unwrap().rescan();
    assert!(!app.save_current(), "must not save over the external edit");
    assert!(matches!(app.dialog, Some(Dialog::ExternalChange { .. })));
    let disk = fs::read_to_string(d.join("帳.md")).unwrap();
    assert!(disk.contains("同事"), "external edit kept");
    // and the same without any timestamp change (FAT32 / sync tools)
    app.dialog = None;
    let d2 = dir("ext-nomtime");
    fs::write(d2.join("x.md"), "一\n").unwrap();
    let mut app2 = app_with(Vault::open(&d2).unwrap());
    app2.open_note("x.md", true);
    let t = fs::metadata(d2.join("x.md")).unwrap().modified().unwrap();
    fs::write(d2.join("x.md"), "外部\n").unwrap();
    fs::File::options().write(true).open(d2.join("x.md")).unwrap().set_modified(t).unwrap();
    app2.n.buf = "我的\n".into();
    app2.n.dirty = true;
    assert!(!app2.save_current());
}

/// BUG: "用這裡的內容覆蓋" (force save) snapshots the *index* copy, not the
/// version that is actually on disk, so the external edit is unrecoverable.
#[test]
fn audit_force_overwrite_loses_external_version() {
    let d = dir("force");
    fs::write(d.join("a.md"), "原始\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    app.open_note("a.md", true);
    app.n.buf = "v1\n".into();
    app.n.dirty = true;
    assert!(app.save_current());
    app.n.buf = "v2\n".into();
    app.n.dirty = true;
    external_write(&d.join("a.md"), "外部版本\n");
    assert!(!app.save_current());
    assert!(matches!(app.dialog, Some(Dialog::ExternalChange { .. })));
    app.dialog = None;
    app.force_save_current();
    let v = app.vault.as_ref().unwrap();
    let kept = v.snapshots("a.md").iter().any(|(_, p)| fs::read_to_string(p).unwrap().contains("外部版本"));
    assert!(kept, "external version must be kept in file history");
    assert_eq!(fs::read_to_string(d.join("a.md")).unwrap(), "v2\n");
}

/// BUG: open_vault ignores the result of save_current(); a note that could
/// not be saved (here: external change pending) is dropped with its edits.
#[test]
fn audit_open_vault_drops_unsaved_edits() {
    let d = dir("ov1");
    let d2 = dir("ov2");
    fs::write(d.join("a.md"), "原始\n").unwrap();
    fs::write(d2.join("b.md"), "b\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    app.open_note("a.md", true);
    app.n.buf = "很重要的未存內容\n".into();
    app.n.dirty = true;
    external_write(&d.join("a.md"), "外部\n");
    app.open_vault(&d2);
    assert_eq!(app.n.buf, "很重要的未存內容\n", "edits stay in the editor");
    assert_eq!(app.vault.as_ref().unwrap().root, Vault::open(&d).unwrap().root, "vault not switched");
    assert!(matches!(app.dialog, Some(Dialog::ExternalChange { .. })));
}

/// BUG: if relinking fails half way (a read-only UTF-16 or Big5 note links to
/// the renamed note), rename_note returns Err although the file WAS moved.
/// do_rename then leaves `n.cur` on the old path; the next save recreates
/// the old file -> two copies, links half updated.
#[test]
fn audit_rename_error_after_move_duplicates_note() {
    let d = dir("ren");
    fs::write(d.join("A.md"), "本文\n").unwrap();
    // UTF-16LE note (as saved by old Notepad "Unicode") linking to A
    let mut u16 = vec![0xFF, 0xFE];
    for c in "見 [[A]]".encode_utf16() {
        u16.extend_from_slice(&c.to_le_bytes());
    }
    fs::write(d.join("舊.md"), u16).unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    app.open_note("A.md", true);
    app.do_rename("A.md", "", "B", true);
    assert!(matches!(app.dialog, Some(Dialog::Message { .. })), "user is told which links were not updated");
    assert!(d.join("B.md").exists() && !d.join("A.md").exists());
    assert_eq!(app.n.cur.as_deref(), Some("B.md"), "editor follows the move");
    app.dialog = None;
    app.n.buf.push_str("再加一行\n");
    app.n.dirty = true;
    assert!(app.save_current());
    assert!(!d.join("A.md").exists() && d.join("B.md").exists(), "no duplicate");
}

/// BUG: do_move_folder does not refresh the active buffer after relink()
/// rewrote it on disk. The next keystroke autosaves the stale buffer and
/// silently reverts the link fix-ups.
#[test]
fn audit_move_folder_stale_active_buffer_reverts_links() {
    let d = dir("mvf");
    fs::create_dir_all(d.join("甲")).unwrap();
    fs::write(d.join("根.md"), "root\n").unwrap();
    fs::write(d.join("甲/子.md"), "回 [根](../根.md)\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    app.open_note("甲/子.md", true);
    fs::create_dir_all(d.join("乙")).unwrap();
    app.vault.as_mut().unwrap().rescan();
    app.do_move_folder("甲", "乙", "甲");
    assert_eq!(app.n.cur.as_deref(), Some("乙/甲/子.md"));
    let on_disk = app.vault.as_ref().unwrap().get("乙/甲/子.md").unwrap().content.clone();
    assert!(on_disk.contains("../../根.md"), "relink fixed the file: {on_disk}");
    assert!(app.n.buf.contains("../../根.md"), "editor shows the fixed text");
    app.n.buf.push('x');
    app.n.dirty = true;
    assert!(app.save_current());
    let v = app.vault.as_ref().unwrap();
    let n = v.get("乙/甲/子.md").unwrap();
    assert!(v.resolve_link(&n.links[0], &n.rel).is_some(), "link still resolves");
}

/// BUG: "加上連結" on an unlinked mention edits the first case-insensitive
/// occurrence on the line, even inside another [[link]] -> corrupts it.
#[test]
fn audit_link_unlinked_mention_corrupts_other_link() {
    let d = dir("um");
    fs::write(d.join("會議.md"), "x\n").unwrap();
    fs::write(d.join("會議 2024.md"), "y\n").unwrap();
    fs::write(d.join("索引.md"), "見 [[會議 2024]] 以及 會議\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    let um = app.vault.as_ref().unwrap().unlinked_mentions("會議.md");
    assert!(um.iter().any(|(s, _, _)| s == "索引.md"));
    app.link_unlinked_mention("會議.md", "索引.md", 0);
    let t = fs::read_to_string(d.join("索引.md")).unwrap();
    assert_eq!(t, "見 [[會議 2024]] 以及 [[會議]]\n");
}

// ------------------------------------------------------------------ tasks in preview

/// BUG: the preview->source task mapping only checks that the counts match.
/// A commented-out task (%% … %%) plus an embedded note with one task gives
/// equal counts, so ticking the embedded task ticks the hidden one in the source.
#[test]
fn audit_task_toggle_wrong_line() {
    let d = dir("task");
    fs::write(d.join("T.md"), "- [ ] 嵌入的待辦\n").unwrap();
    let buf = "%%\n- [ ] 註解掉的待辦\n%%\n![[T]]\n".to_string();
    fs::write(d.join("N.md"), &buf).unwrap();
    let v = Vault::open(&d).unwrap();
    let r = PreviewResolver { vault: &v, from: "N.md" };
    let text = markdown::to_preview(&buf, &r);
    // embedded tasks are shown but are not checkboxes; commented ones are not counted
    assert_eq!(task_states(&text).len(), 0, "{text}");
    assert!(text.contains("☐"), "{text}");
    assert_eq!(task_states(&buf).len(), 0);
    let mut b = buf.clone();
    toggle_task(&mut b, 0, true);
    assert_eq!(b, buf, "nothing hidden gets ticked");
}

// ------------------------------------------------------------------ links / rename

/// BUG: `[[Note\|alias]]` (escaped pipe, the way Obsidian writes links in
/// tables) never resolves, so it is missing from backlinks and is not updated on rename.
#[test]
fn audit_table_escaped_pipe_links() {
    let d = dir("pipe");
    fs::write(d.join("A.md"), "x\n").unwrap();
    fs::write(d.join("表.md"), "| 項目 | 連結 |\n|---|---|\n| 一 | [[A\\|甲]] |\n").unwrap();
    let mut v = Vault::open(&d).unwrap();
    assert_eq!(v.backlinks("A.md").len(), 1, "表 is a backlink");
    v.rename_note("A.md", "", "B", true).unwrap();
    assert!(fs::read_to_string(d.join("表.md")).unwrap().contains("[[B\\|甲]]"), "table link updated, pipe still escaped");
}

/// BUG: relinking a markdown link writes the anchor percent-DECODED, so a
/// heading with a space produces `[x](B.md#My Heading)` – no longer a link.
/// The optional link title is also dropped.
#[test]
fn audit_markdown_link_relink_breaks_anchor_and_title() {
    let d = dir("anchor");
    fs::write(d.join("A.md"), "# My Heading\n").unwrap();
    fs::write(d.join("n.md"), "[x](A.md#My%20Heading) [y](A.md \"標題\")\n").unwrap();
    let mut v = Vault::open(&d).unwrap();
    v.rename_note("A.md", "", "B", true).unwrap();
    let t = fs::read_to_string(d.join("n.md")).unwrap();
    assert!(t.contains("[x](B.md#My%20Heading)"), "{t}");
    assert!(t.contains("[y](B.md \"標題\")"), "{t}");
    // CommonMark (the preview, export, Obsidian) no longer sees a link here
    let mut links = 0;
    for ev in pulldown_cmark::Parser::new(&t) {
        if let pulldown_cmark::Event::Start(pulldown_cmark::Tag::Link { .. }) = ev {
            links += 1;
        }
    }
    assert_eq!(links, 2, "both are still links: {t}");
}

/// BUG: canvases are not relinked when a note is renamed/moved (Obsidian
/// updates `file` in .canvas files).
#[test]
fn audit_canvas_not_updated_on_rename() {
    let d = dir("cvren");
    fs::write(d.join("A.md"), "x\n").unwrap();
    fs::write(d.join("板.canvas"), r#"{"nodes":[{"id":"a","type":"file","file":"A.md","x":0,"y":0,"width":400,"height":300}],"edges":[]}"#).unwrap();
    let mut v = Vault::open(&d).unwrap();
    v.rename_note("A.md", "", "B", true).unwrap();
    let t = fs::read_to_string(d.join("板.canvas")).unwrap();
    assert!(t.contains("\"B.md\"") && !t.contains("\"A.md\""), "{t}");
}

// ------------------------------------------------------------------ canvas

/// BUG: a canvas that is not valid UTF-8 (or that cannot be read, e.g. locked
/// by a sync tool) loads as an EMPTY canvas without an error, so the first
/// edit overwrites the real file.
#[test]
fn audit_canvas_unreadable_loads_empty_and_overwrites() {
    let d = dir("cvbad");
    let mut bytes = br#"{"nodes":[{"id":"a","type":"text","text":"caf"#.to_vec();
    bytes.push(0xE9); // latin-1 é
    bytes.extend_from_slice(br#"","x":0,"y":0,"width":250,"height":60}],"edges":[]}"#);
    fs::write(d.join("b.canvas"), &bytes).unwrap();
    let v = Vault::open(&d).unwrap();
    let mut c = crate::canvas::CanvasState::load(&v, "b.canvas");
    assert!(c.error.is_some(), "an error is shown");
    c.add_text(None);
    let _ = c.save(&v); // refused quietly: the error banner is already showing
    assert_eq!(fs::read(d.join("b.canvas")).unwrap(), bytes, "original untouched");
}

/// BUG: unknown node types (plugins / future spec) are rewritten as "text"
/// and get an empty "text" field.
#[test]
fn audit_canvas_unknown_type_rewritten() {
    let d = dir("cvtype");
    fs::write(d.join("c.canvas"), r#"{"nodes":[{"id":"p","type":"x-plugin","payload":"keep","x":0,"y":0,"width":100,"height":100}],"edges":[]}"#).unwrap();
    let v = Vault::open(&d).unwrap();
    let mut c = crate::canvas::CanvasState::load(&v, "c.canvas");
    c.add_text(None);
    c.save(&v).unwrap();
    let out: serde_json::Value = serde_json::from_str(&fs::read_to_string(d.join("c.canvas")).unwrap()).unwrap();
    let p = out["nodes"].as_array().unwrap().iter().find(|n| n["id"] == "p").unwrap();
    assert_eq!(p["type"], "x-plugin");
    assert!(p.get("text").is_none());
    assert_eq!(p["payload"], "keep");
}

// ------------------------------------------------------------------ hangs

/// BUG: embeds fan out exponentially (depth 2 => k + k² + k³ copies) and the
/// preview is rebuilt every frame -> UI freeze / memory blow-up.
#[test]
fn audit_embed_fanout() {
    let d = dir("fan");
    let body = format!("{}\n{}", "內容".repeat(200), "![[E]]\n".repeat(30));
    fs::write(d.join("E.md"), &body).unwrap();
    let v = Vault::open(&d).unwrap();
    let r = PreviewResolver { vault: &v, from: "E.md" };
    let t0 = std::time::Instant::now();
    let out = markdown::to_preview(&body, &r);
    eprintln!("embed fan-out: {} bytes in {:?}", out.len(), t0.elapsed());
    assert!(out.len() < 1_000_000, "{} bytes", out.len());
    assert!(t0.elapsed() < Duration::from_secs(2));
}

/// History directory flattens the whole path into ONE file-name component;
/// deep paths exceed the 255 limit and snapshots are silently not written.
#[test]
fn audit_history_long_path_silently_skipped() {
    let d = dir("hist");
    let deep = format!("{}/{}/{}", "資料夾".repeat(20), "子資料夾".repeat(10), "年度");
    fs::create_dir_all(d.join(&deep)).unwrap();
    let rel = format!("{deep}/報告.md");
    fs::write(d.join(&rel), "第一版\n").unwrap();
    let mut v = Vault::open(&d).unwrap();
    v.save(&rel, "第二版\n").unwrap();
    assert_eq!(v.snapshots(&rel).len(), 1, "history kept for this note");
    // and it follows the note when it is renamed
    v.rename_note(&rel, &deep, "報告二", true).unwrap();
    assert_eq!(v.snapshots(&format!("{deep}/報告二.md")).len(), 1);
}

#[test]
fn audit_fuzz_moment_and_misc() {
    let pieces = ["Y", "M", "D", "d", "H", "h", "m", "s", "A", "a", "w", "E", "Do", "[", "]", "%", "-", "/", "X", "x", "Q", "Z", "z", "S", "k", "e", ".", "中", "😀", " ", "\\", "%-", "%E", "#"];
    let mut seed: u64 = 0x1234_5678_9abc_def1;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let now = chrono::Local::now();
    let mut bad = Vec::new();
    for _ in 0..20000 {
        let len = (next() % 8) as usize;
        let mut s = String::new();
        for _ in 0..len {
            s.push_str(pieces[(next() % pieces.len() as u64) as usize]);
        }
        let f = vault::moment_to_chrono(&s);
        let r = std::panic::catch_unwind(|| now.format(&f).to_string());
        if r.is_err() {
            bad.push(s.clone());
        }
        let _ = vault::Query::parse(&s);
    }
    eprintln!("moment formats that panic chrono: {:?}", &bad[..bad.len().min(10)]);
    assert!(bad.is_empty(), "{} formats panic, e.g. {:?}", bad.len(), &bad[..bad.len().min(5)]);
}

/// BUG: open_note() on the note that is already open skips save_current()
/// and then reloads the buffer from the index -> unsaved edits are thrown
/// away. Triggers: clicking the open note in the tree / bookmarks / quick
/// switcher / a search hit in the same note / a self-link [[A#h]], and it
/// also wipes edits that could not be saved (Big5 + emoji, locked file),
/// although the error dialog says the text "沒有遺失".
#[test]
fn audit_reopen_same_note_discards_edits() {
    let d = dir("reopen");
    let (big5, _, _) = encoding_rs::BIG5.encode("舊檔\r\n");
    fs::write(d.join("舊.md"), &big5).unwrap();
    fs::write(d.join("a.md"), "原文\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    // plain case: edit, then click the same note again before autosave fires
    app.open_note("a.md", true);
    app.n.buf.push_str("剛打的字\n");
    app.n.dirty = true;
    app.open_note("a.md", true);
    assert!(app.n.buf.contains("剛打的字") && app.n.dirty);
    // save-failed case
    app.open_note("舊.md", true);
    app.n.buf.push_str("加了表情 😀 和一大段內容\n");
    app.n.dirty = true;
    assert!(!app.save_current(), "Big5 cannot hold the emoji");
    app.dialog = None;
    app.follow_wiki("舊#某段"); // e.g. a self-link or a search hit in the same note
    assert!(app.n.buf.contains("一大段內容"), "the text is still there");
}

/// BUG: mask_code only knows top-level fences. Code inside a callout/quote
/// (`> ```), a fence nested in a list item (indent > 3) and indented code
/// blocks are treated as normal text, so a rename rewrites "links" in code.
#[test]
fn audit_rename_rewrites_code_in_quotes_and_lists() {
    let d = dir("code");
    fs::write(d.join("A.md"), "x\n").unwrap();
    let src = "> [!example]\n> ```\n> [[A]]\n> ```\n\n- 步驟\n\n    ```\n    [[A]]\n    ```\n\n段落\n\n    [[A]] 縮排程式碼\n";
    fs::write(d.join("n.md"), src).unwrap();
    let mut v = Vault::open(&d).unwrap();
    v.rename_note("A.md", "", "B", true).unwrap();
    let t = fs::read_to_string(d.join("n.md")).unwrap();
    assert_eq!(t.matches("[[B]]").count(), 0, "code left alone: {t}");
    assert_eq!(t.matches("[[A]]").count(), 3, "{t}");
}
