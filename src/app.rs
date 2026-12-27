//! The user interface.

use crate::config::{Config, Theme, ViewMode, APP_NAME};
use crate::style::{self, ic};
use crate::highlight;
use crate::markdown::{self, NOTE_SCHEME};
use crate::vault::{self, PreviewResolver, SearchHit, Vault};
use eframe::egui::{
    self, text::CCursor, text::CCursorRange, Align, Align2, Color32, Id, Key, KeyboardShortcut, Modifiers, RichText, ScrollArea,
    TextEdit, Ui,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod extra;
mod vat_ui;
#[cfg(test)]
mod vat_app_tests;
#[cfg(feature = "soak")]
mod soak;
#[cfg(test)]
mod audit_tests;
#[cfg(test)]
mod audit2_tests;
use extra::*;

#[cfg(test)]
pub fn find_matches_for_test(t: &str, q: &str) -> Vec<(usize, usize)> {
    find_matches(t, q)
}

const AUTOSAVE_AFTER: Duration = Duration::from_millis(1200);

#[derive(PartialEq, Clone, Copy)]
enum LeftTab {
    Files,
    Search,
    Tags,
    Bookmarks,
}

enum Dialog {
    NewFolder { parent: String, name: String },
    RenameNote { rel: String, folder: String, name: String, update_links: bool },
    RenameFolder { rel: String, parent: String, name: String },
    RenameFile { rel: String, folder: String, name: String },
    ConfirmDelete { rel: String, is_folder: bool },
    ExternalChange { rel: String },
    Message { title: String, text: String },
    Settings,
    Help,
    History { rel: String, list: Vec<(u64, PathBuf)>, sel: usize, preview: String },
    Extract { name: String, start: usize, end: usize, text: String },
}

#[derive(Clone, Copy, PartialEq)]
enum SwitcherPurpose {
    Open,
    Template,
    CanvasCard,
}

struct Switcher {
    query: String,
    selected: usize,
    just_opened: bool,
    purpose: SwitcherPurpose,
}

impl Switcher {
    fn new(purpose: SwitcherPurpose) -> Self {
        Switcher { query: String::new(), selected: 0, just_opened: true, purpose }
    }
}

struct Autocomplete {
    start_byte: usize,
    query: String,
    items: Vec<String>,
    selected: usize,
}

#[derive(Default)]
struct SideCache {
    rel: String,
    version: u64,
    backlinks: Vec<(String, usize, String)>,
    unlinked: Vec<(String, usize, String)>,
}

/// Folder tree built from the vault, cached per vault version.
#[derive(Default)]
struct Tree {
    version: u64,
    sort: crate::config::TreeSort,
    show_all: bool,
    /// folder rel ("" = root) -> (sub-folders, files), each sorted.
    children: BTreeMap<String, (Vec<String>, Vec<(String, DragKind)>)>,
}

enum TreeAction {
    Open(String),
    OpenNewTab(String),
    OpenCanvas(String),
    OpenOther(String),
    RenameFile(String),
    Bookmark(String),
    Move(DragItem, String),
    NewNote(String),
    NewFolder(String),
    RenameNote(String),
    RenameFolder(String),
    Delete(String, bool),
}

/// Everything that belongs to one open note (one tab).
pub struct NoteState {
    cur: Option<String>,
    buf: String,
    title_edit: String,
    dirty: bool,
    read_only: bool,
    last_edit: Instant,
    history: Vec<String>,
    hist_pos: usize,
    autocomplete: Option<Autocomplete>,
    /// Byte offset to move the editor cursor to on the next frame.
    jump_to: Option<usize>,
    focus_title: bool,
    hl_cache: Option<(u64, f32, bool, egui::text::LayoutJob)>,
    md_cache: CommonMarkCache,
    find: Option<FindBar>,
    /// Fingerprint of the file's bytes when we last loaded or saved it.
    disk: Option<u64>,
    /// Bumped when the text is replaced from disk, so the editor's undo
    /// history cannot bring back the old text.
    edit_gen: u64,
    /// Cached preview text: (hash of buffer, vault version, text).
    preview_cache: Option<(u64, u64, String)>,
    /// Image URIs the cached preview shows (to free the others).
    preview_images: Vec<String>,
}

impl Default for NoteState {
    fn default() -> Self {
        NoteState {
            cur: None,
            buf: String::new(),
            title_edit: String::new(),
            dirty: false,
            read_only: false,
            last_edit: Instant::now(),
            history: Vec::new(),
            hist_pos: 0,
            autocomplete: None,
            jump_to: None,
            focus_title: false,
            hl_cache: None,
            md_cache: CommonMarkCache::default(),
            find: None,
            disk: None,
            edit_gen: 0,
            preview_cache: None,
            preview_images: Vec::new(),
        }
    }
}

pub struct FindBar {
    query: String,
    replace: String,
    show_replace: bool,
    focus: bool,
    /// index of the current match
    current: usize,
    scroll: bool,
}

pub enum Tab {
    Note(NoteState),
    Graph(crate::graph::GraphState),
    Canvas(crate::canvas::CanvasState),
}

pub struct SumiApp {
    cfg: Config,
    vault: Option<Vault>,
    vs: vault::VaultSettings,
    /// The active note tab lives here; `tabs[active]` holds a placeholder for it.
    n: NoteState,
    tabs: Vec<Tab>,
    active: usize,
    palette: Option<Switcher>,
    local_graph: crate::graph::GraphState,
    hover_cache: CommonMarkCache,
    alerts: egui_commonmark::AlertBundle,
    pending_open_url: Option<String>,
    /// Scroll the file tree to the open note on the next frame.
    reveal: bool,
    left_tab: LeftTab,
    search_q: String,
    search_hits: Vec<SearchHit>,
    search_key: (String, u64),
    focus_search: bool,
    switcher: Option<Switcher>,
    dialog: Option<Dialog>,
    status: Option<(String, Instant)>,
    side: SideCache,
    tree: Tree,
    tags: (u64, BTreeMap<String, Vec<String>>),
    font_used: Option<PathBuf>,
    renderer: String,
    was_focused: bool,
    allow_close: bool,
    last_title: String,
    /// Look and feel state: toasts, animations, resource housekeeping.
    ux: Ux,
    #[cfg(feature = "soak")]
    soak: Option<soak::Soak>,
}

/// Interface state that is not about notes.
#[derive(Default)]
pub struct Ux {
    /// Short messages shown in the corner, newest last.
    pub toasts: Vec<style::Toast>,
    /// Editor ids whose undo history can be dropped.
    pub retired_editors: Vec<Id>,
    /// Image URIs handed to the image loaders, to free the ones no longer shown.
    pub images_seen: std::collections::HashSet<String>,
    pub last_image_sweep: Option<Instant>,
    /// What the hover preview cache was built for.
    pub hover_for: Option<String>,
    /// Side panels to bring back when leaving focus mode.
    pub focus_restore: Option<(bool, bool)>,
    pub size_checked: bool,
    /// (buffer length, last edit) -> (CJK characters, words) for the status bar.
    pub count_cache: Option<((usize, Instant), (usize, usize))>,
}



impl SumiApp {
    /// After something else rewrote the active note on disk: if the editor has
    /// no unsaved edits, show the new text. Returns true if the text changed.
    pub(super) fn reload_active_if_clean(&mut self) -> bool {
        let (Some(v), Some(rel)) = (self.vault.as_mut(), self.n.cur.clone()) else { return false };
        if self.n.dirty {
            return false;
        }
        v.rescan_note(&rel);
        let Some(n) = v.get(&rel) else { return false };
        let changed = n.content != self.n.buf;
        if changed {
            self.n.buf = n.content.clone();
            self.n.read_only = n.lossy;
            self.n.hl_cache = None;
            self.n.preview_cache = None;
            let old = Id::unique(("sumi-editor", rel.as_str(), self.n.edit_gen));
            self.ux.retired_editors.push(old);
            self.n.edit_gen = self.n.edit_gen.wrapping_add(1);
        }
        self.n.disk = v.disk_sig(&rel);
        changed
    }

    /// The active note's editor is going away: its undo history can be freed.
    pub(super) fn retire_editor(&mut self) {
        if self.n.cur.is_some() {
            let id = self.editor_id();
            self.ux.retired_editors.push(id);
        }
    }

    /// Point file cards of open canvas tabs at moved files.
    fn remap_canvas_tabs(&mut self, map: &dyn Fn(&str) -> String) {
        for t in self.tabs.iter_mut() {
            if let Tab::Canvas(c) = t {
                c.remap_files(map);
            }
        }
    }

    /// One editor id per note, so undo history never crosses from one note into another.
    fn editor_id(&self) -> Id {
        Id::unique(("sumi-editor", self.n.cur.as_deref().unwrap_or(""), self.n.edit_gen))
    }
}

pub(super) fn title_id() -> Id {
    Id::unique("sumi-title")
}

impl SumiApp {
    /// An app with no vault open (also used by tests).
    pub(super) fn blank(cfg: Config, font_used: Option<PathBuf>, renderer: String) -> Self {
        SumiApp {
            cfg,
            vault: None,
            vs: vault::VaultSettings::default(),
            n: NoteState::default(),
            tabs: vec![Tab::Note(NoteState::default())],
            active: 0,
            palette: None,
            local_graph: crate::graph::GraphState::local(),
            hover_cache: CommonMarkCache::default(),
            alerts: obsidian_alerts(),
            pending_open_url: None,
            reveal: false,
            left_tab: LeftTab::Files,
            search_q: String::new(),
            search_hits: Vec::new(),
            search_key: (String::new(), 0),
            focus_search: false,
            switcher: None,
            dialog: None,
            status: None,
            side: SideCache::default(),
            tree: Tree::default(),
            tags: (0, BTreeMap::new()),
            font_used,
            renderer,
            was_focused: true,
            allow_close: false,
            last_title: String::new(),
            ux: Ux::default(),
            #[cfg(feature = "soak")]
            soak: soak::Soak::from_env(),
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, vault_arg: Option<PathBuf>, renderer: String, via_fallback: bool) -> Self {
        let mut cfg = Config::load();
        if via_fallback {
            // The first renderer failed on this PC; remember the one that works.
            cfg.renderer = Some(renderer.clone());
            cfg.save();
        }
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let font_used = crate::fonts::install(&cc.egui_ctx, cfg.font_path.as_deref());
        apply_theme(&cc.egui_ctx, cfg.theme);
        style::apply(&cc.egui_ctx, cfg.accent, cfg.reduce_motion);
        if (cfg.zoom - 1.0).abs() > 0.01 && cfg.zoom > 0.3 {
            cc.egui_ctx.set_zoom_factor(cfg.zoom);
        }
        let mut app = SumiApp::blank(cfg, font_used, renderer);
        if app.font_used.is_none() {
            app.set_status("找不到中文字型：中文可能顯示成方塊。可在設定裡選一個字型檔。");
        }
        let start = vault_arg.or_else(|| app.cfg.last_vault.clone());
        if let Some(p) = start {
            if p.is_dir() {
                app.open_vault(&p);
            } else if p.is_file() {
                if let Some(parent) = p.parent() {
                    app.open_vault(parent);
                    if let Some(v) = &app.vault {
                        let rel = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if v.contains(&rel) {
                            app.open_note(&rel, true);
                        }
                    }
                }
            }
        }
        app
    }

    /// A short message: shown as a toast in the corner.
    fn set_status(&mut self, s: impl Into<String>) {
        let text = s.into();
        let warn = ["無法", "失敗", "找不到", "唯讀", "安全", "請先", "沒有移動"].iter().any(|w| text.contains(w));
        // the same message twice in a row: just show it longer
        if let Some(last) = self.ux.toasts.last_mut() {
            if last.text == text {
                last.born = Instant::now();
                return;
            }
        }
        self.status = Some((text.clone(), Instant::now()));
        self.ux.toasts.push(style::Toast { text, warn, born: Instant::now() });
    }

    fn message(&mut self, title: &str, text: impl Into<String>) {
        self.dialog = Some(Dialog::Message { title: title.into(), text: text.into() });
    }

    // ------------------------------------------------------------------ vault & notes

    fn open_vault(&mut self, path: &Path) {
        // never drop edits that could not be saved
        if !self.save_active() {
            return;
        }
        match Vault::open(path) {
            Ok(v) => {
                let root = v.root.clone();
                let count = v.note_count();
                self.vs = vault::VaultSettings::load(&root);
                self.vault = Some(v);
                self.retire_editor();
                self.n = NoteState::default();
                self.tabs = vec![Tab::Note(NoteState::default())];
                self.active = 0;
                self.local_graph = crate::graph::GraphState::local();
                self.search_key = (String::new(), 0);
                self.cfg.remember_vault(&root);
                self.cfg.save();
                if let Some(last) = self.cfg.last_note_for(&root) {
                    if self.vault.as_ref().map_or(false, |v| v.contains(&last)) {
                        self.open_note(&last, true);
                    }
                }
                if self.n.cur.is_none() {
                    let first = self.vault.as_ref().and_then(|v| v.quick_find("", 1).into_iter().next());
                    if let Some(first) = first {
                        self.open_note(&first, true);
                    }
                }
                self.set_status(format!("已開啟筆記庫，共 {count} 篇筆記"));
            }
            Err(e) => self.message("無法開啟", format!("無法開啟這個資料夾：{}\n{e}", path.display())),
        }
    }

    fn pick_vault(&mut self) {
        if let Some(p) = rfd::FileDialog::new().set_title("選擇要當作筆記庫的資料夾").pick_folder() {
            self.open_vault(&p);
        }
    }

    fn create_vault(&mut self) {
        let Some(p) = rfd::FileDialog::new().set_title("選擇或建立一個空資料夾作為新筆記庫").pick_folder() else { return };
        let empty = std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false);
        if empty {
            let _ = std::fs::write(p.join("歡迎.md"), WELCOME_NOTE);
        }
        self.open_vault(&p);
    }

    /// Save the open note if it has unsaved edits. Returns false on failure.
    fn save_current(&mut self) -> bool {
        if !self.n.dirty || self.n.read_only {
            return true;
        }
        let (Some(v), Some(rel)) = (self.vault.as_mut(), self.n.cur.clone()) else { return true };
        // Someone else changed the file since we loaded it? (compare the bytes, not timestamps)
        let now = v.disk_sig(&rel);
        if self.n.disk.is_some() && now.is_some() && now != self.n.disk {
            self.dialog = Some(Dialog::ExternalChange { rel });
            return false;
        }
        match v.save(&rel, &self.n.buf) {
            Ok(()) => {
                self.n.dirty = false;
                self.n.disk = v.disk_sig(&rel);
                true
            }
            Err(e) => {
                // try again later instead of every frame
                self.n.last_edit = Instant::now() + Duration::from_secs(10);
                self.message("存檔失敗", format!("無法儲存 {rel}：\n{e}\n\n內容還在畫面上，沒有遺失。之後會再自動嘗試。"));
                false
            }
        }
    }

    fn force_save_current(&mut self) {
        let (Some(v), Some(rel)) = (self.vault.as_mut(), self.n.cur.clone()) else { return };
        // keep the other program's version in file history before overwriting it
        if let Ok(r) = vault::read_note_file(&v.abs(&rel)) {
            v.snapshot_now(&rel, &r.content);
        }
        match v.save(&rel, &self.n.buf) {
            Ok(()) => {
                self.n.dirty = false;
                self.n.disk = v.disk_sig(&rel);
            }
            Err(e) => self.message("存檔失敗", format!("無法儲存 {rel}：\n{e}")),
        }
    }

    fn open_note(&mut self, rel: &str, push_history: bool) {
        // Already open: keep the buffer (it may hold unsaved edits), just show it.
        if self.n.cur.as_deref().map(vault::key) == Some(vault::key(rel)) && matches!(self.tabs.get(self.active), Some(Tab::Note(_))) {
            self.reveal = true;
            return;
        }
        if !self.save_current() {
            return;
        }
        self.ensure_note_tab();
        // the note we leave: its editor undo history and preview images can go
        if self.n.cur.is_some() {
            let old = self.editor_id();
            self.ux.retired_editors.push(old);
        }
        let Some(v) = self.vault.as_mut() else { return };
        v.reload_if_changed(rel);
        let Some(n) = v.get(rel) else {
            self.set_status(format!("找不到 {rel}"));
            return;
        };
        self.n.buf = n.content.clone();
        self.n.read_only = n.lossy;
        self.n.find = None;
        self.n.title_edit = n.stem.clone();
        let rel = n.rel.clone();
        let root = v.root.clone();
        self.n.cur = Some(rel.clone());
        self.n.dirty = false;
        self.n.autocomplete = None;
        self.n.hl_cache = None;
        self.n.preview_cache = None;
        self.n.preview_images.clear();
        self.n.md_cache = CommonMarkCache::default();
        self.n.disk = v.disk_sig(&rel);
        self.n.edit_gen = self.n.edit_gen.wrapping_add(1);
        if push_history {
            self.n.history.truncate(self.n.hist_pos);
            if self.n.history.last() != Some(&rel) {
                self.n.history.push(rel.clone());
            }
            self.n.hist_pos = self.n.history.len();
        }
        self.cfg.set_last_note(&root, &rel);
        self.cfg.save();
        self.reveal = true;
        if self.n.read_only {
            self.set_status("這個檔案不是 UTF-8 編碼（可能是 Big5），以唯讀方式開啟，避免存檔時損壞內容。");
        }
    }

    fn go_back(&mut self) {
        if self.n.hist_pos > 1 {
            self.n.hist_pos -= 1;
            let rel = self.n.history[self.n.hist_pos - 1].clone();
            self.open_note(&rel, false);
        }
    }

    fn go_forward(&mut self) {
        if self.n.hist_pos < self.n.history.len() {
            self.n.hist_pos += 1;
            let rel = self.n.history[self.n.hist_pos - 1].clone();
            self.open_note(&rel, false);
        }
    }

    fn new_note_in(&mut self, folder: &str) {
        let folder = folder.to_string();
        let Some(v) = self.vault.as_mut() else { return };
        match v.create_note(&folder, "未命名", "") {
            Ok(rel) => {
                self.open_note(&rel, true);
                self.n.focus_title = true;
            }
            Err(e) => self.message("無法建立筆記", e.to_string()),
        }
    }

    /// Open `[[target#heading]]`, creating the note if it does not exist.
    fn follow_wiki(&mut self, raw: &str) {
        let p = markdown::split_wiki(raw);
        let from = self.n.cur.clone();
        if p.target.is_empty() {
            if let Some(h) = p.heading {
                self.jump_to_heading(&h);
            }
            return;
        }
        let Some(v) = self.vault.as_mut() else { return };
        let rel = match v.resolve_wiki(&p.target, from.as_deref()) {
            Some(r) => r,
            None => {
                let t = p.target.replace('\\', "/");
                let (folder, name) = match t.rfind('/') {
                    Some(i) => (t[..i].to_string(), t[i + 1..].to_string()),
                    None => (self.cfg.new_note_folder.clone(), t.clone()),
                };
                let name = name.trim_end_matches(".md").to_string();
                match v.create_note(&folder, &name, "") {
                    Ok(r) => {
                        self.set_status(format!("已建立新筆記「{name}」"));
                        r
                    }
                    Err(e) => {
                        self.message("無法建立筆記", e.to_string());
                        return;
                    }
                }
            }
        };
        self.open_note(&rel, true);
        if let Some(h) = p.heading {
            self.jump_to_heading(&h);
        }
    }

    fn jump_to_heading(&mut self, h: &str) {
        if let Some(id) = h.trim().strip_prefix('^') {
            if let Some(line) = markdown::block_line(&self.n.buf, id) {
                self.jump_to_line(line);
            }
            return;
        }
        let hl = h.trim().to_lowercase();
        if let Some(found) = markdown::headings(&self.n.buf).into_iter().find(|x| x.title.to_lowercase() == hl) {
            self.n.jump_to = Some(found.byte);
        }
    }

    fn jump_to_line(&mut self, line: usize) {
        let mut byte = 0;
        for (i, l) in self.n.buf.split_inclusive('\n').enumerate() {
            if i == line {
                break;
            }
            byte += l.len();
        }
        self.n.jump_to = Some(byte.min(self.n.buf.len()));
    }

    fn rename_current_from_title(&mut self) {
        let Some(rel) = self.n.cur.clone() else { return };
        let new_name = self.n.title_edit.trim().to_string();
        if new_name.is_empty() || new_name == vault::stem_of(&rel) {
            self.n.title_edit = vault::stem_of(&rel);
            return;
        }
        let folder = vault::parent_of(&rel).to_string();
        self.do_rename(&rel, &folder, &new_name, self.cfg.update_links_on_rename);
    }

    fn do_rename(&mut self, rel: &str, folder: &str, name: &str, update_links: bool) {
        if !self.save_current() {
            return;
        }
        let Some(v) = self.vault.as_mut() else { return };
        match v.rename_note(rel, folder, name, update_links) {
            Ok(moved) => {
                let (new_rel, updated, failed) = (moved.rel, moved.updated, moved.failed);
                let fix = |p: &mut String| {
                    if p == rel {
                        *p = new_rel.clone();
                    }
                };
                self.n.history.iter_mut().for_each(fix);
                if let Some(c) = self.n.cur.as_mut() {
                    fix(c);
                }
                for t in self.tabs.iter_mut() {
                    if let Tab::Note(st) = t {
                        st.history.iter_mut().for_each(fix);
                        if let Some(c) = st.cur.as_mut() {
                            fix(c);
                        }
                    }
                }
                let (o, nr) = (rel.to_string(), new_rel.clone());
                self.remap_canvas_tabs(&move |r: &str| if r == o { nr.clone() } else { r.to_string() });
                // links in the open note may have been rewritten on disk
                self.reload_active_if_clean();
                self.n.title_edit = self.n.cur.as_deref().map(vault::stem_of).unwrap_or_default();
                self.bookmarks_moved(rel, Some(&new_rel));
                if !failed.is_empty() {
                    self.message(
                        "部分連結沒有更新",
                        format!("已重新命名，但這些檔案裡的連結無法自動更新（可能是唯讀或特殊編碼），請手動檢查：\n{}", failed.join("\n")),
                    );
                } else if updated > 0 {
                    self.set_status(format!("已重新命名，並更新 {updated} 篇筆記裡的連結"));
                } else {
                    self.set_status("已重新命名");
                }
            }
            Err(e) => {
                self.n.title_edit = self.n.cur.as_deref().map(vault::stem_of).unwrap_or_default();
                self.message("無法重新命名", e.to_string());
            }
        }
    }

    fn handle_dropped(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            let path = f.path().to_path_buf();
            if path.as_os_str().is_empty() {
                continue;
            }
            if path.is_dir() {
                self.open_vault(&path);
                return;
            }
            let Some(v) = self.vault.as_mut() else {
                if let Some(parent) = path.parent() {
                    let parent = parent.to_path_buf();
                    self.open_vault(&parent);
                }
                return;
            };
            if let Ok(inside) = path.strip_prefix(&v.root) {
                let rel = inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
                if v.contains(&rel) {
                    self.open_note(&rel, true);
                    continue;
                }
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if markdown::is_image_name(&name) && self.n.cur.is_some() && !self.n.read_only {
                // copy into <vault>/attachments and insert an embed at the cursor
                let att = if self.vs.attachments_folder.trim().is_empty() { "attachments".to_string() } else { self.vs.attachments_folder.clone() };
                let dir = v.abs(&att);
                let _ = std::fs::create_dir_all(&dir);
                let mut dest = dir.join(&name);
                let mut i = 1;
                while dest.exists() {
                    let (s, e) = name.rsplit_once('.').unwrap_or((&name, ""));
                    dest = dir.join(format!("{s} {i}.{e}"));
                    i += 1;
                }
                match std::fs::copy(&path, &dest) {
                    Ok(_) => {
                        v.rescan();
                        let fname = dest.file_name().unwrap().to_string_lossy().into_owned();
                        let at = cursor_byte(ctx, self.editor_id(), &self.n.buf);
                        let ins = format!("![[{fname}]]");
                        self.n.buf.insert_str(at, &ins);
                        self.n.dirty = true;
                        self.n.last_edit = Instant::now();
                        self.set_status(format!("已把圖片複製到 {att}/{fname}"));
                    }
                    Err(e) => self.message("無法加入圖片", e.to_string()),
                }
            } else if name.to_lowercase().ends_with(".md") {
                self.set_status("這個檔案不在目前的筆記庫裡。把它所在的資料夾拖進來，就能當成筆記庫開啟。");
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let cmd = Modifiers::COMMAND;
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let pressed = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));
        if pressed(sc(cmd, Key::S)) {
            if self.save_active() {
                self.set_status("已儲存");
            }
        }
        if pressed(sc(cmd, Key::P)) || pressed(sc(cmd_shift, Key::P)) {
            self.switcher = None;
            self.palette = Some(Switcher::new(SwitcherPurpose::Open));
        }
        if pressed(sc(Modifiers::CTRL, Key::Tab)) && self.tabs.len() > 1 {
            self.switch_tab((self.active + 1) % self.tabs.len());
        }
        if pressed(sc(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab)) && self.tabs.len() > 1 {
            self.switch_tab((self.active + self.tabs.len() - 1) % self.tabs.len());
        }
        let table: &[(Modifiers, Key, Cmd)] = &[
            (cmd_shift, Key::F, Cmd::Search),
            (cmd_shift, Key::D, Cmd::Daily),
            (cmd_shift, Key::Enter, Cmd::FocusMode),
            (cmd, Key::O, Cmd::QuickOpen),
            (cmd, Key::N, Cmd::NewNote),
            (cmd, Key::E, Cmd::CycleView),
            (cmd, Key::G, Cmd::Graph),
            (cmd, Key::T, Cmd::InsertTemplate),
            (cmd, Key::D, Cmd::ToggleBookmark),
            (cmd, Key::F, Cmd::Find),
            (cmd, Key::H, Cmd::Replace),
            (cmd, Key::W, Cmd::CloseTab),
            (Modifiers::ALT, Key::ArrowLeft, Cmd::Back),
            (Modifiers::ALT, Key::ArrowRight, Cmd::Forward),
            (Modifiers::NONE, Key::F2, Cmd::Rename),
            (Modifiers::NONE, Key::F1, Cmd::Help),
        ];
        for (m, k, c) in table {
            if pressed(sc(*m, *k)) {
                self.run_command(*c, ctx);
            }
        }
    }

    // ------------------------------------------------------------------ UI pieces

    fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if self.vault.is_some() && style::icon_toggle(ui, ic::SIDEBAR_SIMPLE, self.cfg.show_left, "顯示／隱藏左側欄").clicked() {
                self.cfg.show_left = !self.cfg.show_left;
            }
            // vault switcher: name + recent vaults
            let name = self.vault.as_ref().map(|v| vault_name(&v.root)).unwrap_or_else(|| "筆記庫".into());
            let short: String = name.chars().take(18).collect();
            ui.add_space(4.0);
            ui.menu_button(RichText::new(format!("{}  {short}  {}", ic::ARCHIVE, ic::CARET_DOWN)).strong(), |ui| {
                if ui.button(format!("{}  開啟資料夾作為筆記庫…", ic::FOLDER_OPEN)).clicked() {
                    ui.close();
                    self.pick_vault();
                }
                if ui.button(format!("{}  建立新筆記庫…", ic::FOLDER_PLUS)).clicked() {
                    ui.close();
                    self.create_vault();
                }
                if self.vault.is_some() {
                    ui.separator();
                    ui.label(RichText::new("營業稅工作台").small().weak());
                    if ui.button(format!("{}  匯入營業稅工作台備份…", ic::DOWNLOAD_SIMPLE)).on_hover_text("把 .taxbackup 備份轉成筆記").clicked() {
                        ui.close();
                        self.vat_import_dialog();
                    }
                    if ui.button(format!("{}  匯出變更給營業稅工作台", ic::UPLOAD_SIMPLE)).on_hover_text("把你在筆記裡的修改寫成 .sumichanges.json").clicked() {
                        ui.close();
                        self.vat_export();
                    }
                }
                let recents: Vec<PathBuf> = self.cfg.recent_vaults.iter().filter(|p| self.vault.as_ref().map_or(true, |v| v.root != **p)).cloned().collect();
                if !recents.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("最近開啟").small().weak());
                    for p in recents.iter().take(8) {
                        if ui.button(format!("{}  {}", ic::CLOCK_COUNTER_CLOCKWISE, vault_name(p))).on_hover_text(p.display().to_string()).clicked() {
                            ui.close();
                            self.open_vault(p);
                        }
                    }
                }
            })
            .response
            .on_hover_text("切換筆記庫");
            ui.add_space(6.0);
            let has_vault = self.vault.is_some();
            ui.add_enabled_ui(has_vault, |ui| {
                let (can_back, can_fwd) = (self.n.hist_pos > 1, self.n.hist_pos < self.n.history.len());
                if ui.add_enabled_ui(can_back, |ui| style::icon_button(ui, ic::CARET_LEFT, "上一篇（Alt+←）")).inner.clicked() && can_back {
                    self.go_back();
                }
                if ui.add_enabled_ui(can_fwd, |ui| style::icon_button(ui, ic::CARET_RIGHT, "下一篇（Alt+→）")).inner.clicked() && can_fwd {
                    self.go_forward();
                }
                ui.add_space(6.0);
                if style::icon_button(ui, ic::NOTE_PENCIL, "新增筆記（Ctrl+N）").clicked() {
                    self.run_command(Cmd::NewNote, &ctx);
                }
                if style::icon_button(ui, ic::MAGNIFYING_GLASS, "快速開啟（Ctrl+O）").clicked() {
                    self.switcher = Some(Switcher::new(SwitcherPurpose::Open));
                }
                if style::icon_button(ui, ic::CALENDAR_DOTS, "今天的每日筆記（Ctrl+Shift+D）").clicked() {
                    self.run_command(Cmd::Daily, &ctx);
                }
                let graph_open = matches!(self.tabs.get(self.active), Some(Tab::Graph(_)));
                if style::icon_toggle(ui, ic::GRAPH, graph_open, "關聯圖（Ctrl+G）").clicked() {
                    self.run_command(Cmd::Graph, &ctx);
                }
                if style::icon_button(ui, ic::SQUARES_FOUR, "新增 Canvas 白板").clicked() {
                    self.run_command(Cmd::NewCanvas, &ctx);
                }
            });
            if style::icon_button(ui, ic::COMMAND, "命令面板（Ctrl+P）").clicked() {
                self.palette = Some(Switcher::new(SwitcherPurpose::Open));
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if self.vault.is_some() && style::icon_toggle(ui, ic::SIDEBAR_SIMPLE, self.cfg.show_right, "顯示／隱藏右側欄（連結與大綱）").clicked() {
                    self.cfg.show_right = !self.cfg.show_right;
                }
                if style::icon_button(ui, ic::GEAR_SIX, "設定").clicked() {
                    self.dialog = Some(Dialog::Settings);
                }
                if style::icon_button(ui, ic::QUESTION, "快捷鍵與說明（F1）").clicked() {
                    self.dialog = Some(Dialog::Help);
                }
                let dark = ui.visuals().dark_mode;
                if style::icon_button(ui, if dark { ic::SUN } else { ic::MOON }, "切換深色／淺色").clicked() {
                    self.cfg.theme = if dark { Theme::Light } else { Theme::Dark };
                    apply_theme(ui.ctx(), self.cfg.theme);
                }
                ui.add_space(10.0);
                // narrow window: the switch shows icons only, or hides (Ctrl+E still works)
                let space = ui.available_width() - 330.0;
                if has_vault && space > 90.0 {
                    let words = space > 250.0;
                    let l = |s: &'static str| if words { s } else { "" };
                    style::segmented(
                        ui,
                        "view-mode",
                        &mut self.cfg.view_mode,
                        &[
                            (ViewMode::Edit, ic::PENCIL_SIMPLE, l("編輯"), "編輯：只顯示編輯器（Ctrl+E 切換）"),
                            (ViewMode::Split, ic::COLUMNS, l("分割"), "分割：左邊編輯、右邊預覽"),
                            (ViewMode::Preview, ic::EYE, l("預覽"), "預覽：閱讀模式，點連結、勾待辦"),
                        ],
                    );
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let weak = ui.visuals().weak_text_color();
            if let Some(v) = &self.vault {
                ui.label(RichText::new(format!("{}  {}　{} 篇筆記", ic::ARCHIVE, vault_name(&v.root), v.note_count())).small().color(weak))
                    .on_hover_text(v.root.display().to_string());
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let Some(cur) = self.n.cur.clone() else { return };
                if !self.active_is_note() {
                    return;
                }
                // save state: an amber dot while there are unsaved edits, a check that fades after saving
                let ctx = ui.ctx().clone();
                let saved_t = style::anim(&ctx, Id::unique("save-state"), !self.n.dirty, 0.6);
                let (icon, text, col) = if self.n.read_only {
                    (ic::LOCK_SIMPLE, "唯讀", ui.visuals().warn_fg_color)
                } else if self.n.dirty {
                    (ic::CIRCLE, "未儲存", Color32::from_rgb(0xE0, 0xA0, 0x40))
                } else {
                    (ic::CHECK, "已儲存", weak.gamma_multiply(0.4 + 0.6 * (1.0 - saved_t) + 0.0))
                };
                ui.label(RichText::new(format!("{icon} {text}")).small().color(col));
                let key = (self.n.buf.len(), self.n.last_edit);
                let (chars, words) = match self.ux.count_cache {
                    Some((k, c)) if k == key => c,
                    _ => {
                        let c = count_text(&self.n.buf);
                        self.ux.count_cache = Some((key, c));
                        c
                    }
                };
                let minutes = ((chars as f32 / 400.0) + (words as f32 / 220.0)).ceil().max(1.0) as usize;
                ui.label(RichText::new(format!("{chars} 字　{words} 個英文詞　約 {minutes} 分鐘")).small().color(weak))
                    .on_hover_text("中日韓文字逐字計算，英文以空白分詞；閱讀時間以每分鐘 400 字估算");
                let has_cursor = TextEdit::load_state(&ctx, self.editor_id()).and_then(|s| s.cursor.char_range()).is_some();
                if has_cursor && self.n.buf.len() < 2_000_000 {
                    let byte = cursor_byte(&ctx, self.editor_id(), &self.n.buf);
                    let line = self.n.buf[..byte].matches('\n').count() + 1;
                    let col_n = self.n.buf[..byte].rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
                    ui.label(RichText::new(format!("第 {line} 行，第 {col_n} 字")).small().color(weak));
                }
                if let Some(n) = self.vault.as_ref().and_then(|v| v.get(&cur)) {
                    let enc = if n.big5 { "Big5" } else { "UTF-8" };
                    let eol = if n.crlf { "CRLF" } else { "LF" };
                    ui.label(RichText::new(format!("{enc} · {eol}")).small().color(weak)).on_hover_text("檔案編碼與換行方式（存檔時保持原樣）");
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let t = style::appear(ui.ctx(), Id::unique("welcome"), 1, 0.5);
        ui.multiply_opacity(t);
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.12 + (1.0 - t) * 16.0);
            // logo: the character 墨 in an accent tile
            let (r, _) = ui.allocate_exact_size(egui::vec2(72.0, 72.0), egui::Sense::hover());
            let acc = ui.visuals().selection.stroke.color;
            ui.painter().rect_filled(r, 18.0, acc.gamma_multiply(0.18));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, "墨", egui::FontId::proportional(40.0), acc);
            ui.add_space(10.0);
            ui.label(RichText::new(APP_NAME).size(28.0).strong());
            ui.label(RichText::new("離線的 Markdown 筆記：每篇筆記就是資料夾裡的一個 .md 檔").weak());
            ui.add_space(22.0);
            let big = |ui: &mut Ui, icon: &str, title: &str, sub: &str| -> bool {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(340.0, 58.0), egui::Sense::click());
                let h = style::anim(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
                let v = ui.visuals();
                let acc = v.selection.stroke.color;
                let bg = v.faint_bg_color.lerp_to_gamma(acc.gamma_multiply(0.16), h);
                ui.painter().rect(rect.translate(egui::vec2(0.0, -2.0 * h)), 12.0, bg, egui::Stroke::new(1.0, acc.gamma_multiply(0.3 + 0.5 * h)), egui::StrokeKind::Inside);
                let rr = rect.translate(egui::vec2(0.0, -2.0 * h));
                ui.painter().text(rr.left_center() + egui::vec2(28.0, 0.0), Align2::CENTER_CENTER, icon, egui::FontId::proportional(24.0), acc);
                ui.painter().text(rr.left_center() + egui::vec2(56.0, -9.0), Align2::LEFT_CENTER, title, egui::FontId::proportional(16.0), v.strong_text_color());
                ui.painter().text(rr.left_center() + egui::vec2(56.0, 11.0), Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.0), v.weak_text_color());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let title = title.to_string();
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &title));
                resp.clicked()
            };
            if big(ui, ic::FOLDER_OPEN, "開啟資料夾作為筆記庫", "既有的 Obsidian 筆記庫也可以直接開") {
                self.pick_vault();
            }
            ui.add_space(8.0);
            if big(ui, ic::SPARKLE, "建立新筆記庫", "選一個空資料夾，會放一篇歡迎筆記") {
                self.create_vault();
            }
            ui.add_space(8.0);
            ui.label(RichText::new("也可以直接把資料夾拖進這個視窗").small().weak());
            if !self.cfg.recent_vaults.is_empty() {
                ui.add_space(22.0);
                ui.label(RichText::new(format!("{}  最近開啟", ic::CLOCK_COUNTER_CLOCKWISE)).small().strong().color(ui.visuals().weak_text_color()));
                ui.add_space(4.0);
                let recents = self.cfg.recent_vaults.clone();
                ui.allocate_ui(egui::vec2(340.0, 0.0), |ui| {
                    for p in recents.iter().take(6) {
                        let r = style::row(ui, false, ic::ARCHIVE, None, &vault_name(p), false, "");
                        if r.on_hover_text(p.display().to_string()).clicked() {
                            self.open_vault(p);
                        }
                    }
                });
            }
        });
    }

    fn rebuild_tree(&mut self) {
        let Some(v) = &self.vault else { return };
        if self.tree.version == v.version && self.tree.sort == self.cfg.tree_sort && self.tree.show_all == self.cfg.show_all_files && !self.tree.children.is_empty() {
            return;
        }
        let mut children: BTreeMap<String, (Vec<String>, Vec<(String, DragKind)>)> = BTreeMap::new();
        children.entry(String::new()).or_default();
        for f in &v.folders {
            children.entry(f.clone()).or_default();
            children.entry(vault::parent_of(f).to_string()).or_default().0.push(f.clone());
        }
        for n in v.notes.values() {
            children.entry(vault::parent_of(&n.rel).to_string()).or_default().1.push((n.rel.clone(), DragKind::Note));
        }
        for c in &v.canvases {
            children.entry(vault::parent_of(c).to_string()).or_default().1.push((c.clone(), DragKind::File));
        }
        if self.cfg.show_all_files {
            for o in &v.others {
                children.entry(vault::parent_of(o).to_string()).or_default().1.push((o.clone(), DragKind::File));
            }
        }
        let mtime = |r: &str| v.get(r).and_then(|n| n.mtime).or_else(|| std::fs::metadata(v.abs(r)).and_then(|m| m.modified()).ok());
        for (fs, ns) in children.values_mut() {
            fs.sort_by_key(|f| natural_key(f.rsplit('/').next().unwrap_or(f)));
            match self.cfg.tree_sort {
                crate::config::TreeSort::Name => ns.sort_by_key(|n| natural_key(&file_label(&n.0))),
                crate::config::TreeSort::NameDesc => {
                    ns.sort_by_key(|n| natural_key(&file_label(&n.0)));
                    ns.reverse();
                    fs.reverse();
                }
                crate::config::TreeSort::Modified => ns.sort_by(|a, b| mtime(&b.0).cmp(&mtime(&a.0))),
            }
        }
        self.tree = Tree { version: v.version, sort: self.cfg.tree_sort, show_all: self.cfg.show_all_files, children };
    }

    fn left_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (tab, icon, tip) in [
                (LeftTab::Files, ic::FOLDERS, "檔案"),
                (LeftTab::Search, ic::MAGNIFYING_GLASS, "搜尋（Ctrl+Shift+F）"),
                (LeftTab::Tags, ic::HASH, "標籤"),
                (LeftTab::Bookmarks, ic::BOOKMARK_SIMPLE, "書籤"),
            ] {
                if style::icon_toggle(ui, icon, self.left_tab == tab, tip).clicked() {
                    self.left_tab = tab;
                }
            }
        });
        ui.separator();
        // a short fade when switching between the side tabs
        let t = style::appear(ui.ctx(), Id::unique("left-tab"), self.left_tab as u64, 0.2);
        ui.multiply_opacity(t);
        match self.left_tab {
            LeftTab::Files => self.files_tab(ui),
            LeftTab::Search => self.search_tab(ui),
            LeftTab::Tags => self.tags_tab(ui),
            LeftTab::Bookmarks => self.bookmarks_tab(ui),
        }
    }

    fn files_tab(&mut self, ui: &mut Ui) {
        self.rebuild_tree();
        let mut action: Option<TreeAction> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if style::icon_button(ui, ic::FILE_PLUS, "在筆記庫根目錄新增筆記").clicked() {
                action = Some(TreeAction::NewNote(String::new()));
            }
            if style::icon_button(ui, ic::FOLDER_PLUS, "新增資料夾").clicked() {
                action = Some(TreeAction::NewFolder(String::new()));
            }
            if style::icon_button(ui, ic::ARROWS_CLOCKWISE, "重新讀取資料夾").clicked() {
                if let Some(v) = self.vault.as_mut() {
                    v.rescan();
                }
                self.set_status("已重新讀取筆記庫");
            }
            ui.menu_button(RichText::new(ic::SORT_ASCENDING).size(16.0), |ui| {
                use crate::config::TreeSort;
                ui.radio_value(&mut self.cfg.tree_sort, TreeSort::Name, "依名稱（A→Z）");
                ui.radio_value(&mut self.cfg.tree_sort, TreeSort::NameDesc, "依名稱（Z→A）");
                ui.radio_value(&mut self.cfg.tree_sort, TreeSort::Modified, "依修改時間（新→舊）");
                ui.separator();
                ui.checkbox(&mut self.cfg.show_all_files, "顯示圖片等其他檔案");
            })
            .response
            .on_hover_text("排序與顯示");
        });
        ui.add_space(4.0);
        let mut hover: Option<(egui::Response, String)> = None;
        ScrollArea::vertical().id_salt("tree").auto_shrink([false, false]).show(ui, |ui| {
            self.tree_level(ui, "", &mut action, &mut hover);
            // empty space below the tree: drop here to move to the root; right-click for root actions
            let rest = ui.allocate_response(ui.available_size().max(egui::vec2(10.0, 40.0)), egui::Sense::click());
            rest.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "筆記庫根目錄（右鍵新增）"));
            if let Some(item) = rest.dnd_release_payload::<DragItem>() {
                action = Some(TreeAction::Move((*item).clone(), String::new()));
            }
            if rest.dnd_hover_payload::<DragItem>().is_some() {
                ui.painter().rect_stroke(rest.rect, 4.0, egui::Stroke::new(1.0, ui.visuals().hyperlink_color), egui::StrokeKind::Inside);
            }
            rest.context_menu(|ui| {
                if ui.button("新增筆記").clicked() {
                    action = Some(TreeAction::NewNote(String::new()));
                }
                if ui.button("新增資料夾").clicked() {
                    action = Some(TreeAction::NewFolder(String::new()));
                }
            });
        });
        match hover {
            Some((r, rel)) => self.hover_preview(&r, &rel),
            None => self.ux.hover_for = None,
        }
        self.reveal = false;
        if let Some(a) = action {
            self.do_tree_action(a);
        }
    }

    fn tree_level(&self, ui: &mut Ui, folder: &str, action: &mut Option<TreeAction>, hover: &mut Option<(egui::Response, String)>) {
        let Some((folders, files)) = self.tree.children.get(folder) else { return };
        let current = self.current_file();
        for f in folders {
            let name = f.rsplit('/').next().unwrap_or(f);
            let contains_cur = current.as_deref().map_or(false, |c| c.to_lowercase().starts_with(&format!("{}/", f.to_lowercase())));
            let hid = ui.make_persistent_id(("folder", f));
            let open_now = egui::collapsing_header::CollapsingState::load(ui.ctx(), hid).map_or(false, |s| s.is_open());
            let icon = if open_now { ic::FOLDER_OPEN } else { ic::FOLDER };
            let mut header = egui::CollapsingHeader::new(format!("{icon}  {name}")).id_salt(("folder", f)).default_open(false);
            if contains_cur && (self.n.jump_to.is_some() || self.reveal) {
                header = header.open(Some(true));
            }
            let r = header.show(ui, |ui| self.tree_level(ui, f, action, hover));
            let hr = r.header_response.interact(egui::Sense::drag());
            hr.dnd_set_drag_payload(DragItem { rel: f.clone(), kind: DragKind::Folder });
            if let Some(item) = hr.dnd_release_payload::<DragItem>() {
                *action = Some(TreeAction::Move((*item).clone(), f.clone()));
            }
            if hr.dnd_hover_payload::<DragItem>().is_some() {
                ui.painter().rect_stroke(hr.rect, 4.0, egui::Stroke::new(1.5, ui.visuals().hyperlink_color), egui::StrokeKind::Inside);
            }
            hr.context_menu(|ui| {
                if ui.button("在此新增筆記").clicked() {
                    *action = Some(TreeAction::NewNote(f.clone()));
                }
                if ui.button("新增子資料夾").clicked() {
                    *action = Some(TreeAction::NewFolder(f.clone()));
                }
                ui.separator();
                if ui.button("重新命名／移動資料夾").clicked() {
                    *action = Some(TreeAction::RenameFolder(f.clone()));
                }
                if ui.button("刪除資料夾").clicked() {
                    *action = Some(TreeAction::Delete(f.clone(), true));
                }
            });
        }
        for (rel, kind) in files {
            let selected = current.as_deref() == Some(rel.as_str());
            let label = file_label(rel);
            let is_canvas = rel.to_lowercase().ends_with(".canvas");
            let (icon, icol) = match kind {
                DragKind::Note => (ic::FILE_TEXT, None),
                _ if is_canvas => (ic::SQUARES_FOUR, Some(Color32::from_rgb(0x5B, 0xB4, 0xD9))),
                _ if markdown::is_image_name(rel) => (ic::IMAGE, Some(Color32::from_rgb(0x9A, 0x7B, 0xD8))),
                _ => (ic::PAPERCLIP, None),
            };
            let bookmarked = self.vs.bookmarks.iter().any(|b| b == rel);
            let weak = *kind == DragKind::File && !is_canvas;
            let r = style::row(ui, selected, icon, icol, &label, weak, if bookmarked { ic::STAR } else { "" });
            r.dnd_set_drag_payload(DragItem { rel: rel.clone(), kind: *kind });
            if selected && self.reveal {
                r.scroll_to_me(Some(Align::Center));
            }
            if r.clicked() {
                let ctrl = ui.input(|i| i.modifiers.command);
                *action = Some(match kind {
                    DragKind::Note if ctrl => TreeAction::OpenNewTab(rel.clone()),
                    DragKind::Note => TreeAction::Open(rel.clone()),
                    _ if is_canvas => TreeAction::OpenCanvas(rel.clone()),
                    _ => TreeAction::OpenOther(rel.clone()),
                });
            }
            if r.middle_clicked() && *kind == DragKind::Note {
                *action = Some(TreeAction::OpenNewTab(rel.clone()));
            }
            // dropping onto a file moves into that file's folder
            if let Some(item) = r.dnd_release_payload::<DragItem>() {
                *action = Some(TreeAction::Move((*item).clone(), folder.to_string()));
            }
            if *kind == DragKind::Note && r.hovered() {
                *hover = Some((r.clone(), rel.clone()));
            }
            r.context_menu(|ui| {
                if ui.button("開啟").clicked() {
                    *action = Some(match kind {
                        DragKind::Note => TreeAction::Open(rel.clone()),
                        _ if is_canvas => TreeAction::OpenCanvas(rel.clone()),
                        _ => TreeAction::OpenOther(rel.clone()),
                    });
                }
                if *kind == DragKind::Note && ui.button("在新分頁開啟").clicked() {
                    *action = Some(TreeAction::OpenNewTab(rel.clone()));
                }
                if ui.button(if bookmarked { "移除書籤" } else { "加入書籤" }).clicked() {
                    *action = Some(TreeAction::Bookmark(rel.clone()));
                }
                if ui.button("重新命名／移動").clicked() {
                    *action = Some(if *kind == DragKind::Note { TreeAction::RenameNote(rel.clone()) } else { TreeAction::RenameFile(rel.clone()) });
                }
                if ui.button("刪除").clicked() {
                    *action = Some(TreeAction::Delete(rel.clone(), false));
                }
                if *kind == DragKind::Note {
                    ui.separator();
                    if ui.button("複製連結 [[…]]").clicked() {
                        ui.ctx().copy_text(format!("[[{label}]]"));
                    }
                }
            });
        }
    }

    fn do_tree_action(&mut self, a: TreeAction) {
        match a {
            TreeAction::Open(rel) => self.open_note(&rel, true),
            TreeAction::OpenNewTab(rel) => self.open_in_new_tab(&rel),
            TreeAction::OpenCanvas(rel) => self.open_canvas(&rel),
            TreeAction::OpenOther(rel) => {
                if is_executable(&rel) {
                    self.set_status("基於安全，不從筆記軟體開啟程式檔");
                } else if let Some(v) = &self.vault {
                    let uri = vault::file_uri(&v.abs(&rel));
                    self.pending_open_url = Some(uri);
                }
            }
            TreeAction::Bookmark(rel) => self.toggle_bookmark(&rel),
            TreeAction::NewNote(folder) => {
                self.ensure_note_tab();
                self.new_note_in(&folder)
            }
            TreeAction::NewFolder(parent) => self.dialog = Some(Dialog::NewFolder { parent, name: String::new() }),
            TreeAction::RenameNote(rel) => {
                self.dialog = Some(Dialog::RenameNote {
                    folder: vault::parent_of(&rel).to_string(),
                    name: vault::stem_of(&rel),
                    rel,
                    update_links: self.cfg.update_links_on_rename,
                })
            }
            TreeAction::RenameFile(rel) => {
                self.dialog = Some(Dialog::RenameFile {
                    folder: vault::parent_of(&rel).to_string(),
                    name: rel.rsplit('/').next().unwrap_or(&rel).to_string(),
                    rel,
                })
            }
            TreeAction::RenameFolder(rel) => {
                self.dialog = Some(Dialog::RenameFolder {
                    parent: vault::parent_of(&rel).to_string(),
                    name: rel.rsplit('/').next().unwrap_or(&rel).to_string(),
                    rel,
                })
            }
            TreeAction::Delete(rel, is_folder) => self.dialog = Some(Dialog::ConfirmDelete { rel, is_folder }),
            TreeAction::Move(item, to) => self.move_item(&item, &to),
        }
    }

    /// Drag & drop in the file tree.
    fn move_item(&mut self, item: &DragItem, to_folder: &str) {
        if vault::parent_of(&item.rel) == to_folder {
            return;
        }
        match item.kind {
            DragKind::Note => {
                let stem = vault::stem_of(&item.rel);
                self.do_rename(&item.rel, to_folder, &stem, self.cfg.update_links_on_rename);
            }
            DragKind::Folder => {
                if to_folder == item.rel || to_folder.starts_with(&format!("{}/", item.rel)) {
                    return;
                }
                let name = item.rel.rsplit('/').next().unwrap_or(&item.rel).to_string();
                self.do_move_folder(&item.rel, to_folder, &name);
            }
            DragKind::File => {
                let name = item.rel.rsplit('/').next().unwrap_or(&item.rel).to_string();
                self.do_rename_file(&item.rel, to_folder, &name);
            }
        }
    }

    fn do_rename_file(&mut self, rel: &str, folder: &str, name: &str) {
        self.save_canvases(true);
        let Some(v) = self.vault.as_mut() else { return };
        match v.rename_file(rel, folder, name) {
            Ok(new_rel) => {
                for t in self.tabs.iter_mut() {
                    if let Tab::Canvas(c) = t {
                        if c.rel == rel {
                            c.rel = new_rel.clone();
                        }
                    }
                }
                self.bookmarks_moved(rel, Some(&new_rel));
                self.set_status("已移動");
            }
            Err(e) => self.message("無法移動", e.to_string()),
        }
    }

    fn do_move_folder(&mut self, rel: &str, parent: &str, name: &str) {
        if !self.save_active() {
            return;
        }
        let Some(v) = self.vault.as_mut() else { return };
        match v.move_folder(rel, parent, name) {
            Ok(moved) => {
                let new_rel = moved.rel.clone();
                let old_prefix = format!("{}/", rel.to_lowercase());
                let fix = |p: &mut String| {
                    if p.to_lowercase().starts_with(&old_prefix) {
                        *p = format!("{new_rel}{}", &p[rel.len()..]);
                    }
                };
                if let Some(c) = self.n.cur.as_mut() {
                    fix(c);
                }
                self.n.history.iter_mut().for_each(fix);
                for t in self.tabs.iter_mut() {
                    match t {
                        Tab::Note(s) => {
                            if let Some(c) = s.cur.as_mut() {
                                fix(c);
                            }
                            s.history.iter_mut().for_each(fix);
                        }
                        Tab::Canvas(c) => fix(&mut c.rel),
                        Tab::Graph(_) => {}
                    }
                }
                self.bookmarks_moved(rel, Some(&new_rel));
                let (op, np) = (format!("{rel}/"), format!("{new_rel}/"));
                self.remap_canvas_tabs(&move |r: &str| match r.strip_prefix(&op) {
                    Some(rest) => format!("{np}{rest}"),
                    None => r.to_string(),
                });
                self.reload_active_if_clean();
                if !moved.failed.is_empty() {
                    self.message("部分連結沒有更新", format!("已移動，但這些檔案裡的連結無法自動更新，請手動檢查：\n{}", moved.failed.join("\n")));
                }
            }
            Err(e) => self.message("無法移動資料夾", e.to_string()),
        }
    }

    fn search_tab(&mut self, ui: &mut Ui) {
        let r = ui.add(TextEdit::singleline(&mut self.search_q).hint_text("搜尋全部筆記…（空格分隔多個關鍵字）").desired_width(f32::INFINITY));
        if self.focus_search {
            r.request_focus();
            self.focus_search = false;
        }
        let ver = self.vault.as_ref().map_or(0, |v| v.version);
        if self.search_key != (self.search_q.clone(), ver) {
            self.search_key = (self.search_q.clone(), ver);
            self.search_hits = self.vault.as_ref().map(|v| v.search(&self.search_q, 300)).unwrap_or_default();
        }
        if self.search_q.trim().is_empty() {
            style::empty_state(ui, ic::MAGNIFYING_GLASS, "搜尋所有筆記", "空格分隔多個關鍵字\ntag:#標籤　path:資料夾　\"完整片語\"　-排除　/正規表示式/");
            return;
        }
        if self.search_hits.is_empty() {
            style::empty_state(ui, ic::SMILEY_MEH, "找不到符合的筆記", "換個關鍵字，或少打幾個字試試");
            return;
        }
        ui.label(RichText::new(format!("{} 篇筆記符合", self.search_hits.len())).small().weak());
        let mut open: Option<(String, Option<usize>)> = None;
        ScrollArea::vertical().id_salt("search").auto_shrink([false, false]).show(ui, |ui| {
            for h in &self.search_hits {
                if style::row(ui, self.n.cur.as_deref() == Some(h.rel.as_str()), ic::FILE_TEXT, None, &vault::stem_of(&h.rel), false, "").clicked() {
                    open = Some((h.rel.clone(), h.lines.first().map(|l| l.0)));
                }
                for (line, text) in &h.lines {
                    let r = ui.add(egui::Label::new(RichText::new(format!("   {}：{}", line + 1, text)).small()).sense(egui::Sense::click()).truncate());
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some((h.rel.clone(), Some(*line)));
                    }
                }
                ui.add_space(4.0);
            }
        });
        if let Some((rel, line)) = open {
            self.open_note(&rel, true);
            if let Some(l) = line {
                self.jump_to_line(l);
            }
        }
    }

    fn tags_tab(&mut self, ui: &mut Ui) {
        let ver = self.vault.as_ref().map_or(0, |v| v.version);
        if self.tags.0 != ver {
            self.tags = (ver, self.vault.as_ref().map(|v| v.all_tags()).unwrap_or_default());
        }
        if self.tags.1.is_empty() {
            style::empty_state(ui, ic::HASH, "還沒有標籤", "在筆記裡寫 #標籤，或在屬性加 tags:，就會出現在這裡");
            return;
        }
        let mut open = None;
        ScrollArea::vertical().id_salt("tags").auto_shrink([false, false]).show(ui, |ui| {
            for (tag, notes) in &self.tags.1 {
                egui::CollapsingHeader::new(format!("{}  {tag}　({})", ic::HASH, notes.len())).id_salt(("tag", tag)).show(ui, |ui| {
                    for n in notes {
                        if style::row(ui, self.n.cur.as_deref() == Some(n.as_str()), ic::FILE_TEXT, None, &vault::stem_of(n), false, "").clicked() {
                            open = Some(n.clone());
                        }
                    }
                });
            }
        });
        if let Some(n) = open {
            self.open_note(&n, true);
        }
    }

    fn right_panel(&mut self, ui: &mut Ui) {
        let Some(cur) = self.n.cur.clone() else {
            style::empty_state(ui, ic::LINK_SIMPLE, "連結與大綱", "開啟一篇筆記後，這裡會顯示誰連到它、它連到誰，以及標題大綱");
            return;
        };
        let ver = self.vault.as_ref().map_or(0, |v| v.version);
        if self.side.rel != cur || self.side.version != ver {
            if let Some(v) = &self.vault {
                self.side = SideCache { rel: cur.clone(), version: ver, backlinks: v.backlinks(&cur), unlinked: v.unlinked_mentions(&cur) };
            }
        }
        let mut open: Option<(String, Option<usize>)> = None;
        let mut graph_click: Option<String> = None;
        let mut follow: Option<String> = None;
        let mut jump_byte = None;
        let mut link_mention: Option<(String, usize)> = None;
        ScrollArea::vertical().id_salt("right").auto_shrink([false, false]).show(ui, |ui| {
            egui::CollapsingHeader::new(RichText::new(format!("{}  反向連結（{}）", ic::ARROW_BEND_DOWN_LEFT, self.side.backlinks.len())).strong())
                .id_salt("backlinks")
                .default_open(true)
                .show(ui, |ui| {
                    if self.side.backlinks.is_empty() {
                        ui.label(RichText::new("沒有其他筆記連到這裡").weak().small());
                    }
                    let mut last = String::new();
                    for (src, line, text) in &self.side.backlinks {
                        if *src != last {
                            if style::row(ui, false, ic::FILE_TEXT, None, &vault::stem_of(src), false, "").clicked() {
                                open = Some((src.clone(), Some(*line)));
                            }
                            last = src.clone();
                        }
                        let r = ui.add(egui::Label::new(RichText::new(format!("   {text}")).small()).sense(egui::Sense::click()).wrap());
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            open = Some((src.clone(), Some(*line)));
                        }
                    }
                });
            egui::CollapsingHeader::new(RichText::new(format!("{}  未連結的提及（{}）", ic::LINK_BREAK, self.side.unlinked.len())).strong())
                .id_salt("unlinked")
                .default_open(false)
                .show(ui, |ui| {
                    if self.side.unlinked.is_empty() {
                        ui.label(RichText::new("沒有").weak().small());
                    }
                    for (src, line, text) in &self.side.unlinked {
                        ui.horizontal_wrapped(|ui| {
                            if ui.link(RichText::new(vault::stem_of(src)).small().strong()).clicked() {
                                open = Some((src.clone(), Some(*line)));
                            }
                            ui.label(RichText::new(text).small());
                            if ui.small_button("加上連結").on_hover_text("把這一行裡的名稱改成 [[連結]]").clicked() {
                                link_mention = Some((src.clone(), *line));
                            }
                        });
                    }
                });
            let links: Vec<markdown::Link> =
                markdown::extract_links(&self.n.buf).into_iter().filter(|l| !(l.embed && markdown::is_image_name(&l.target))).collect();
            egui::CollapsingHeader::new(RichText::new(format!("{}  出站連結（{}）", ic::ARROW_SQUARE_OUT, links.len())).strong())
                .id_salt("outgoing")
                .default_open(true)
                .show(ui, |ui| {
                    if links.is_empty() {
                        ui.label(RichText::new("用 [[筆記名稱]] 連到其他筆記").weak().small());
                    }
                    let mut seen = std::collections::BTreeSet::new();
                    for l in &links {
                        if !seen.insert(l.target.to_lowercase()) {
                            continue;
                        }
                        let exists = self.vault.as_ref().and_then(|v| v.resolve_link(l, &cur)).is_some();
                        let name = if l.kind == markdown::LinkKind::Markdown { vault::stem_of(&l.target) } else { l.target.clone() };
                        let r = if exists {
                            style::row(ui, false, ic::LINK_SIMPLE, None, &name, false, "")
                        } else {
                            style::row(ui, false, ic::PLUS_CIRCLE, None, &format!("{name}（未建立，點一下建立）"), true, "")
                        };
                        if r.clicked() {
                            match l.kind {
                                markdown::LinkKind::Wiki => follow = Some(l.target.clone()),
                                markdown::LinkKind::Markdown => {
                                    if let Some(r) = self.vault.as_ref().and_then(|v| v.resolve_link(l, &cur)) {
                                        open = Some((r, None));
                                    }
                                }
                            }
                        }
                    }
                });
            let heads = markdown::headings(&self.n.buf);
            egui::CollapsingHeader::new(RichText::new(format!("{}  大綱", ic::LIST_BULLETS)).strong()).id_salt("outline").default_open(true).show(ui, |ui| {
                if heads.is_empty() {
                    ui.label(RichText::new("用 # 標題 建立大綱").weak().small());
                }
                for h in heads {
                    let indent = (h.level.saturating_sub(1)) as f32 * 12.0;
                    let r = ui.horizontal(|ui| {
                        ui.add_space(indent);
                        style::row(ui, false, ic::TEXT_H, None, &h.title, h.level > 2, "")
                    });
                    if r.inner.clicked() {
                        jump_byte = Some(h.byte);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new(format!("{}  局部關聯圖", ic::GRAPH)).strong()).id_salt("local-graph").default_open(true).show(ui, |ui| {
                if let Some(v) = &self.vault {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("深度").small());
                        let mut d = self.local_graph.depth;
                        if ui.add(egui::Slider::new(&mut d, 1..=3)).changed() {
                            self.local_graph.depth = d;
                            self.local_graph.sync(v, Some(&cur), true);
                        }
                    });
                    self.local_graph.sync(v, Some(&cur), false);
                    let w = ui.available_width().max(120.0);
                    if let Some((rel, _)) = self.local_graph.ui(ui, Some(&cur), egui::vec2(w, 240.0)) {
                        graph_click = Some(rel);
                    }
                }
            });
        });
        if let Some(rel) = graph_click {
            if let Some(t) = rel.strip_prefix('?') {
                follow = Some(t.to_string());
            } else if rel != cur {
                open = Some((rel, None));
            }
        }
        if let Some(b) = jump_byte {
            self.n.jump_to = Some(b);
        }
        if let Some(t) = follow {
            self.follow_wiki(&t);
        }
        if let Some((rel, line)) = open {
            self.open_note(&rel, true);
            if let Some(l) = line {
                self.jump_to_line(l);
            }
        }
        if let Some((src, line)) = link_mention {
            self.link_unlinked_mention(&cur, &src, line);
        }
    }

    /// Turn the first plain mention of the current note's name on `line` of `src` into a [[link]].
    fn link_unlinked_mention(&mut self, target_rel: &str, src: &str, line: usize) {
        if Some(src) == self.n.cur.as_deref() {
            return;
        }
        let stem = vault::stem_of(target_rel);
        let Some(v) = self.vault.as_mut() else { return };
        let Some(n) = v.get(src) else { return };
        // look only in plain prose: never inside code, comments or another link
        let masked = markdown::mask_code_and_links(&n.content);
        let mut out = String::with_capacity(n.content.len() + 4);
        let mut done = false;
        let mut off = 0;
        let stem_l = stem.to_lowercase();
        for (i, l) in n.content.split_inclusive('\n').enumerate() {
            let ml = &masked[off..off + l.len()];
            off += l.len();
            if i == line && !done {
                let pos = ml.char_indices().map(|(p, _)| p).find(|&p| {
                    ml.get(p..p + stem.len()).map_or(false, |s| s == stem || s.to_lowercase() == stem_l)
                });
                if let Some(pos) = pos {
                    let found = &l[pos..pos + stem.len()];
                    let link = if found == stem { format!("[[{stem}]]") } else { format!("[[{stem}|{found}]]") };
                    out.push_str(&l[..pos]);
                    out.push_str(&link);
                    out.push_str(&l[pos + stem.len()..]);
                    done = true;
                    continue;
                }
            }
            out.push_str(l);
        }
        if done {
            if let Err(e) = v.save(src, &out) {
                self.message("存檔失敗", e.to_string());
            } else {
                self.set_status(format!("已在「{}」加上連結", vault::stem_of(src)));
            }
        }
    }

    fn center(&mut self, ui: &mut Ui) {
        self.tab_bar(ui);
        ui.separator();
        // a short fade when the shown note or tab changes
        let key = hash_str(&format!("{}:{}", self.active, self.n.cur.as_deref().unwrap_or("")));
        let t = style::appear(ui.ctx(), Id::unique("center-fade"), key, 0.22);
        ui.multiply_opacity(0.35 + 0.65 * t);
        match self.tabs.get(self.active) {
            Some(Tab::Graph(_)) => self.graph_tab(ui),
            Some(Tab::Canvas(_)) => self.canvas_tab(ui),
            _ => self.note_view(ui),
        }
    }

    fn note_view(&mut self, ui: &mut Ui) {
        let Some(cur) = self.n.cur.clone() else {
            ui.add_space(ui.available_height() * 0.18);
            style::empty_state(ui, ic::NOTEBOOK, "沒有開啟的筆記", "從左邊選一篇，或用下面的按鈕開始");
            let ctx = ui.ctx().clone();
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    let w = 3.0 * 120.0 + 16.0;
                    ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                    if ui.add_sized([120.0, 30.0], egui::Button::new(format!("{}  新增筆記", ic::NOTE_PENCIL))).on_hover_text("Ctrl+N").clicked() {
                        self.run_command(Cmd::NewNote, &ctx);
                    }
                    if ui.add_sized([120.0, 30.0], egui::Button::new(format!("{}  快速開啟", ic::MAGNIFYING_GLASS))).on_hover_text("Ctrl+O").clicked() {
                        self.switcher = Some(Switcher::new(SwitcherPurpose::Open));
                    }
                    if ui.add_sized([120.0, 30.0], egui::Button::new(format!("{}  今天", ic::CALENDAR_DOTS))).on_hover_text("Ctrl+Shift+D").clicked() {
                        self.run_command(Cmd::Daily, &ctx);
                    }
                });
            });
            return;
        };
        // Title row: folder path + editable title (renames the file).
        let mut toggle_star = false;
        ui.horizontal(|ui| {
            let starred = self.vs.bookmarks.iter().any(|b| *b == cur);
            let star = if starred { style::filled(ic::STAR, 18.0).color(Color32::from_rgb(0xF2, 0xB1, 0x5A)) } else { RichText::new(ic::STAR).size(18.0).weak() };
            if ui.add(egui::Button::new(star).frame(false)).on_hover_text("加入／移除書籤（Ctrl+D）").clicked() {
                toggle_star = true;
            }
            let folder = vault::parent_of(&cur);
            if !folder.is_empty() {
                ui.label(RichText::new(format!("{} /", folder.replace('/', " / "))).weak());
            }
            let r = ui.add(
                TextEdit::singleline(&mut self.n.title_edit)
                    .id(title_id())
                    .font(egui::FontId::proportional(22.0))
                    .frame(egui::Frame::NONE)
                    .desired_width(ui.available_width())
                    .hint_text("筆記名稱"),
            );
            if self.n.focus_title {
                self.n.focus_title = false;
                r.request_focus();
                if let Some(mut st) = TextEdit::load_state(ui.ctx(), title_id()) {
                    let n = self.n.title_edit.chars().count();
                    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(n))));
                    TextEdit::store_state(ui.ctx(), title_id(), st);
                }
            }
            let enter = r.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if r.lost_focus() || enter {
                self.rename_current_from_title();
                if enter {
                    ui.memory_mut(|m| m.request_focus(self.editor_id()));
                }
            }
            r.on_hover_text("在這裡改名稱，就會重新命名檔案（F2）");
        });
        if toggle_star {
            self.toggle_bookmark(&cur);
        }
        if self.n.read_only {
            ui.colored_label(ui.visuals().warn_fg_color, "⚠ 這個檔案的編碼無法辨識，以唯讀方式顯示，避免存檔時損壞內容。");
        }
        let big5 = self.vault.as_ref().and_then(|v| v.get(&cur)).map_or(false, |n| n.big5);
        if big5 {
            let mut convert = false;
            ui.horizontal(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, "這篇是 Big5 編碼，存檔時會維持 Big5（無法存入表情符號等字）。");
                convert = ui.small_button("轉成 UTF-8").clicked();
            });
            if convert {
                let ctx = ui.ctx().clone();
                self.run_command(Cmd::ToUtf8, &ctx);
            }
        }
        ui.separator();

        let mut mode = self.cfg.view_mode;
        if self.n.jump_to.is_some() && mode == ViewMode::Preview {
            mode = ViewMode::Split;
            self.cfg.view_mode = ViewMode::Split;
        }
        match mode {
            ViewMode::Edit => self.editor(ui),
            ViewMode::Preview => self.preview(ui),
            ViewMode::Split => {
                let w = ui.available_width();
                let h = ui.available_height();
                ui.horizontal_top(|ui| {
                    let half = (w - 12.0) / 2.0;
                    ui.allocate_ui_with_layout(egui::vec2(half, h), egui::Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(egui::vec2(half, h));
                        self.editor(ui)
                    });
                    ui.separator();
                    ui.allocate_ui_with_layout(egui::vec2(half, h), egui::Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(egui::vec2(half, h));
                        self.preview(ui)
                    });
                });
            }
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let id = self.editor_id();
        let editor_focused = ctx.memory(|m| m.has_focus(id));

        // Keys for the [[link]] suggestion list are taken before the editor sees them.
        let mut accept: Option<String> = None;
        if let Some(ac) = self.n.autocomplete.as_mut() {
            if editor_focused && !ac.items.is_empty() {
                ctx.input_mut(|i| {
                    if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                        ac.selected = (ac.selected + 1) % ac.items.len();
                    }
                    if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                        ac.selected = (ac.selected + ac.items.len() - 1) % ac.items.len();
                    }
                    if i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab) {
                        accept = Some(ac.items[ac.selected].clone());
                    }
                });
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                    self.n.autocomplete = None;
                }
            }
        }
        if let Some(name) = accept {
            self.insert_link_completion(&ctx, &name);
        }

        // Pending jump: put the cursor there and scroll to it.
        let jump = self.n.jump_to.take();
        if let Some(byte) = jump {
            let ci = self.n.buf[..byte.min(self.n.buf.len())].chars().count();
            let mut st = TextEdit::load_state(&ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(ci))));
            TextEdit::store_state(&ctx, id, st);
            ctx.memory_mut(|m| m.request_focus(id));
        }

        let size = self.cfg.editor_font_size;
        let palette = highlight::Palette::from_visuals(ui.visuals());
        let dark = ui.visuals().dark_mode;
        let mut hl_cache = self.n.hl_cache.take();
        let big = self.n.buf.len() > 400_000;
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let text = buf.as_str();
            let mut job = if big {
                egui::text::LayoutJob::simple(text.to_owned(), egui::FontId::proportional(size), palette.text, wrap)
            } else {
                let h = hash_str(text);
                match &hl_cache {
                    Some((hh, s, d, job)) if *hh == h && *s == size && *d == dark => job.clone(),
                    _ => {
                        let job = highlight::layout(text, size, &palette);
                        hl_cache = Some((h, size, dark, job.clone()));
                        job
                    }
                }
            };
            job.wrap.max_width = wrap;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let read_only = self.n.read_only;
        let mut out_opt = None;
        let matches = if self.n.find.is_some() { self.find_bar(ui) } else { Vec::new() };
        let readable = self.cfg.readable_width;
        ScrollArea::vertical().id_salt("editor-scroll").auto_shrink([false, false]).show(ui, |ui| {
            let buf = &mut self.n.buf;
            let out = style::readable(ui, readable, |ui| {
                TextEdit::multiline(buf)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .desired_rows(30)
                    .lock_focus(true)
                    .interactive(!read_only)
                    .hint_text("開始寫筆記…　用 [[ 連到其他筆記")
                    .layouter(&mut layouter)
                    .show(ui)
            });
            if jump.is_some() {
                if let Some(cr) = out.cursor_range {
                    let r = out.galley.pos_from_cursor(cr.primary).translate(out.galley_pos.to_vec2());
                    ui.scroll_to_rect(r.expand(40.0), Some(Align::Center));
                }
            }
            // find highlights
            if let Some(f) = self.n.find.as_mut() {
                if !matches.is_empty() {
                    let cur = f.current.min(matches.len() - 1);
                    let mut char_at = std::collections::HashMap::new();
                    let wanted: std::collections::BTreeSet<usize> = matches.iter().flat_map(|(a, b)| [*a, *b]).collect();
                    let mut ci = 0;
                    for (b, _) in self.n.buf.char_indices() {
                        if wanted.contains(&b) {
                            char_at.insert(b, ci);
                        }
                        ci += 1;
                    }
                    char_at.insert(self.n.buf.len(), ci);
                    let painter = ui.painter();
                    let off = out.galley_pos.to_vec2();
                    for (k, (a, b)) in matches.iter().enumerate().take(2000) {
                        let (Some(&ca), Some(&cb)) = (char_at.get(a), char_at.get(b)) else { continue };
                        let ra = out.galley.pos_from_cursor(CCursor::new(ca)).translate(off);
                        let rb = out.galley.pos_from_cursor(CCursor::new(cb)).translate(off);
                        let rect = if (ra.min.y - rb.min.y).abs() < 1.0 { egui::Rect::from_min_max(ra.min, rb.max) } else { ra.expand2(egui::vec2(4.0, 0.0)) };
                        let col = if k == cur { Color32::from_rgba_unmultiplied(255, 150, 0, 110) } else { Color32::from_rgba_unmultiplied(255, 220, 0, 60) };
                        painter.rect_filled(rect, 2.0, col);
                        if k == cur && f.scroll {
                            ui.scroll_to_rect(rect.expand(40.0), Some(Align::Center));
                            f.scroll = false;
                        }
                    }
                }
            }
            out_opt = Some(out);
        });
        self.n.hl_cache = hl_cache;
        let Some(out) = out_opt else { return };
        if out.response.changed() {
            self.n.dirty = true;
            self.n.last_edit = Instant::now();
        }

        // Update the [[ suggestion list from the text before the cursor.
        if out.response.has_focus() {
            if let Some(cr) = out.cursor_range {
                let ci = cr.primary.index.0;
                match markdown::open_wiki_query(&self.n.buf, ci) {
                    Some((start_byte, query)) => {
                        let items: Vec<String> = match query.split_once('#') {
                            // [[note#heading or [[note#^block
                            Some((target, part)) => {
                                let v = self.vault.as_ref();
                                let text = if target.trim().is_empty() {
                                    Some(self.n.buf.clone())
                                } else {
                                    v.and_then(|v| v.resolve_wiki(target, self.n.cur.as_deref())).and_then(|r| v.and_then(|v| v.get(&r))).map(|n| n.content.clone())
                                };
                                let part_l = part.to_lowercase();
                                match text {
                                    Some(t) if part.starts_with('^') => markdown::block_ids(&t)
                                        .into_iter()
                                        .filter(|id| id.to_lowercase().contains(part_l.trim_start_matches('^')))
                                        .take(8)
                                        .map(|id| format!("{target}#^{id}"))
                                        .collect(),
                                    Some(t) => markdown::headings(&t)
                                        .into_iter()
                                        .filter(|h| h.title.to_lowercase().contains(&part_l))
                                        .take(8)
                                        .map(|h| format!("{target}#{}", h.title))
                                        .collect(),
                                    None => Vec::new(),
                                }
                            }
                            None => {
                                let found = self.vault.as_ref().map(|v| v.quick_find(&query, 8)).unwrap_or_default();
                                found.into_iter().map(|r| vault::stem_of(&r)).collect()
                            }
                        };
                        let selected = match &self.n.autocomplete {
                            Some(a) if a.query == query => a.selected.min(items.len().saturating_sub(1)),
                            _ => 0,
                        };
                        let pos = out.galley_pos + out.galley.pos_from_cursor(cr.primary).left_bottom().to_vec2();
                        self.n.autocomplete = Some(Autocomplete { start_byte, query, items, selected });
                        self.show_autocomplete(&ctx, pos);
                    }
                    None => self.n.autocomplete = None,
                }
            }
        }
    }

    fn show_autocomplete(&mut self, ctx: &egui::Context, pos: egui::Pos2) {
        let Some(ac) = &self.n.autocomplete else { return };
        if ac.items.is_empty() {
            return;
        }
        let mut clicked = None;
        egui::Area::new(Id::unique("wiki-autocomplete")).order(egui::Order::Foreground).fixed_pos(pos + egui::vec2(0.0, 4.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(220.0);
                ui.label(RichText::new("連到筆記（↑↓ 選擇，Enter 確定）").small().weak());
                for (i, item) in ac.items.iter().enumerate() {
                    if ui.selectable_label(i == ac.selected, item).clicked() {
                        clicked = Some(item.clone());
                    }
                }
            });
        });
        if let Some(name) = clicked {
            self.insert_link_completion(ctx, &name);
            ctx.memory_mut(|m| m.request_focus(self.editor_id()));
        }
    }

    fn insert_link_completion(&mut self, ctx: &egui::Context, name: &str) {
        let Some(ac) = self.n.autocomplete.take() else { return };
        let id = self.editor_id();
        if ac.start_byte > self.n.buf.len() || !self.n.buf.is_char_boundary(ac.start_byte) {
            return;
        }
        let cursor_b = cursor_byte(ctx, self.editor_id(), &self.n.buf).max(ac.start_byte);
        let mut end = cursor_b;
        if self.n.buf[end..].starts_with("]]") {
            end += 2;
        }
        let ins = format!("{name}]]");
        self.n.buf.replace_range(ac.start_byte..end, &ins);
        let new_ci = self.n.buf[..ac.start_byte + ins.len()].chars().count();
        let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(new_ci))));
        TextEdit::store_state(ctx, id, st);
        self.n.dirty = true;
        self.n.last_edit = Instant::now();
    }

    fn preview(&mut self, ui: &mut Ui) {
        let (Some(v), Some(cur)) = (&self.vault, self.n.cur.clone()) else { return };
        // building the preview text (embeds!) is not free: redo it only when something changed
        let h = text_hash(&self.n.buf);
        let mut text = match &self.n.preview_cache {
            Some((ch, ver, t)) if *ch == h && *ver == v.version => t.clone(),
            _ => {
                let resolver = PreviewResolver { vault: v, from: &cur };
                let t = markdown::to_preview(&self.n.buf, &resolver);
                self.n.preview_images = image_uris(&t);
                // remember every image handed to the loaders, even if we leave before it is drawn
                self.ux.images_seen.extend(self.n.preview_images.iter().cloned());
                self.n.preview_cache = Some((h, v.version, t.clone()));
                t
            }
        };
        let before_tasks = task_states(&text);
        let width = ui.available_width();
        let scale = self.cfg.editor_font_size / 14.0;
        let readable = self.cfg.readable_width;
        ScrollArea::vertical().id_salt("preview-scroll").auto_shrink([false, false]).show(ui, |ui| {
            // Match the preview's text size to the editor font size setting.
            for font in ui.style_mut().text_styles.values_mut() {
                font.size *= scale;
            }
            ui.add_space(4.0);
            let (buf, cache, alerts) = (&self.n.buf, &mut self.n.md_cache, self.alerts.clone());
            let img_w = if readable { width.min(style::READABLE) } else { width };
            style::readable(ui, readable, |ui| {
                Self::properties_ui(ui, buf);
                CommonMarkViewer::new()
                    .max_image_width(Some(img_w.max(100.0) as usize - 20))
                    .alerts(alerts)
                    .show_mut(ui, cache, &mut text);
            });
            ui.add_space(40.0);
        });
        // A task checkbox was ticked in the preview: apply the same toggle to the source.
        let after_tasks = task_states(&text);
        // only when the preview shows exactly the note's own tasks (no embedded ones)
        let same = task_states(&self.n.buf).len() == before_tasks.len();
        if same && before_tasks.len() == after_tasks.len() && !self.n.read_only {
            for (k, (a, b)) in before_tasks.iter().zip(after_tasks.iter()).enumerate() {
                if a != b {
                    toggle_task(&mut self.n.buf, k, *b);
                    self.n.dirty = true;
                    self.n.last_edit = Instant::now();
                }
            }
        }
        // Internal links: take them out of egui's "open URL" queue and handle them here.
        let mut clicked: Option<String> = None;
        let mut blocked = false;
        ui.ctx().output_mut(|o| {
            o.commands.retain(|c| match c {
                egui::OutputCommand::OpenUrl(u) => {
                    let url = u.url.clone();
                    let lower = url.to_lowercase();
                    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")) && is_executable(&markdown::percent_decode(&lower)) {
                        blocked = true;
                        false
                    } else if url.starts_with(NOTE_SCHEME) || markdown::is_internal_dest(&url) {
                        clicked = Some(url);
                        false
                    } else {
                        true
                    }
                }
                _ => true,
            })
        });
        if blocked {
            self.set_status("基於安全，不從筆記裡的連結開啟程式檔");
        }
        if let Some(url) = clicked {
            let new_tab = ui.input(|i| i.modifiers.command);
            if let Some(rest) = url.strip_prefix(NOTE_SCHEME) {
                let target = markdown::percent_decode(rest);
                if new_tab && !target.starts_with('#') {
                    self.push_tab(Tab::Note(NoteState::default()));
                }
                self.follow_wiki(&target);
            } else {
                let dest = markdown::percent_decode(&url);
                let (path, heading) = match dest.split_once('#') {
                    Some((p, h)) => (p.to_string(), Some(h.to_string())),
                    None => (dest.clone(), None),
                };
                let found = self.vault.as_ref().and_then(|v| v.resolve_relative(&path, &cur));
                match found {
                    Some(rel) => {
                        if new_tab {
                            self.open_in_new_tab(&rel);
                        } else {
                            self.open_note(&rel, true);
                        }
                        if let Some(h) = heading {
                            self.jump_to_heading(&h);
                        }
                    }
                    None => self.set_status(format!("找不到連結的檔案：{path}")),
                }
            }
        }
    }

    fn switcher_ui(&mut self, ctx: &egui::Context) {
        let templates = if matches!(self.switcher.as_ref().map(|s| s.purpose), Some(SwitcherPurpose::Template)) { self.template_list() } else { Vec::new() };
        let Some(sw) = self.switcher.as_mut() else { return };
        let purpose = sw.purpose;
        let items: Vec<String> = match purpose {
            SwitcherPurpose::Template => {
                let q = sw.query.trim().to_lowercase();
                templates.into_iter().filter(|t| q.is_empty() || t.to_lowercase().contains(&q)).collect()
            }
            _ => self.vault.as_ref().map(|v| v.quick_find(&sw.query, 30)).unwrap_or_default(),
        };
        let mut open: Option<String> = None;
        let mut create: Option<String> = None;
        let mut close = false;
        // keys
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) && !items.is_empty() {
                sw.selected = (sw.selected + 1) % items.len();
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) && !items.is_empty() {
                sw.selected = (sw.selected + items.len() - 1) % items.len();
            }
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                close = true;
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter) {
                if let Some(it) = items.get(sw.selected) {
                    open = Some(it.clone());
                } else if !sw.query.trim().is_empty() && purpose == SwitcherPurpose::Open {
                    create = Some(sw.query.trim().to_string());
                }
            }
        });
        let (title, hint) = match purpose {
            SwitcherPurpose::Open => ("快速開啟", "輸入筆記名稱…（Enter 開啟，找不到就建立；Ctrl+Enter 在新分頁開啟）"),
            SwitcherPurpose::Template => ("插入範本", "選一個範本…"),
            SwitcherPurpose::CanvasCard => ("加入白板", "選一篇筆記放到白板上…"),
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_TOP, [0.0, 80.0])
            .fixed_size([520.0, 420.0])
            .show(ctx, |ui| {
                let r = ui.add(TextEdit::singleline(&mut sw.query).hint_text(hint).desired_width(f32::INFINITY));
                if purpose == SwitcherPurpose::Template && items.is_empty() && sw.query.is_empty() {
                    ui.label(RichText::new("範本資料夾裡還沒有筆記。可在設定裡指定範本資料夾，範本可用 {{title}}、{{date}}、{{time}}。").small().weak());
                }
                if sw.just_opened {
                    r.request_focus();
                    sw.just_opened = false;
                }
                if r.changed() {
                    sw.selected = 0;
                }
                ui.separator();
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (i, rel) in items.iter().enumerate() {
                        let folder = vault::parent_of(rel);
                        let label = if folder.is_empty() { vault::stem_of(rel) } else { format!("{}　　{}", vault::stem_of(rel), folder) };
                        let resp = ui.selectable_label(i == sw.selected, label);
                        if i == sw.selected {
                            resp.scroll_to_me(None);
                        }
                        if resp.clicked() {
                            open = Some(rel.clone());
                        }
                    }
                    if items.is_empty() && !sw.query.trim().is_empty() && purpose == SwitcherPurpose::Open {
                        if ui.selectable_label(true, format!("＋ 建立「{}」", sw.query.trim())).clicked() {
                            create = Some(sw.query.trim().to_string());
                        }
                    }
                });
            });
        if close {
            self.switcher = None;
        }
        if let Some(rel) = open {
            self.switcher = None;
            match purpose {
                SwitcherPurpose::Open => {
                    if ctx.input(|i| i.modifiers.command) {
                        self.open_in_new_tab(&rel);
                    } else {
                        self.open_note(&rel, true);
                    }
                }
                SwitcherPurpose::Template => self.insert_template(ctx, &rel),
                SwitcherPurpose::CanvasCard => {
                    if let Some(Tab::Canvas(c)) = self.tabs.get_mut(self.active) {
                        c.add_file(&rel);
                    }
                }
            }
        }
        if let Some(name) = create {
            self.switcher = None;
            self.follow_wiki(&name);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut keep = true;
        let mut after: Option<Box<dyn FnOnce(&mut SumiApp)>> = None;
        let folders: Vec<String> = self.vault.as_ref().map(|v| v.folders.iter().cloned().collect()).unwrap_or_default();
        let esc = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let title = match &d {
            Dialog::NewFolder { .. } => "新增資料夾".to_string(),
            Dialog::RenameNote { .. } => "重新命名／移動筆記".to_string(),
            Dialog::RenameFolder { .. } => "重新命名／移動資料夾".to_string(),
            Dialog::RenameFile { .. } => "重新命名／移動檔案".to_string(),
            Dialog::History { .. } => "檔案還原".to_string(),
            Dialog::Extract { .. } => "移到新筆記".to_string(),
            Dialog::ConfirmDelete { .. } => "刪除".to_string(),
            Dialog::ExternalChange { .. } => "檔案在外部被修改".to_string(),
            Dialog::Message { title, .. } => title.clone(),
            Dialog::Settings => "設定".to_string(),
            Dialog::Help => "說明與快捷鍵".to_string(),
        };
        // Enter typed into the note must not confirm a dialog that just popped up
        let editor_focused = ctx.memory(|m| m.focused()) == Some(self.editor_id());
        egui::Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| match &mut d {
            Dialog::NewFolder { parent, name } => {
                ui.label(if parent.is_empty() { "在筆記庫根目錄新增資料夾".to_string() } else { format!("在「{parent}」裡新增資料夾") });
                let r = ui.add(TextEdit::singleline(name).hint_text("資料夾名稱"));
                r.request_focus();
                let enter = !editor_focused && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("建立").clicked() || enter {
                        let (p, n) = (parent.clone(), name.clone());
                        after = Some(Box::new(move |app: &mut SumiApp| {
                            if let Some(v) = app.vault.as_mut() {
                                if let Err(e) = v.create_folder(&p, &n) {
                                    app.message("無法建立資料夾", e.to_string());
                                }
                            }
                        }));
                        keep = false;
                    }
                    if ui.button("取消").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::RenameNote { rel, folder, name, update_links } => {
                ui.label(format!("目前：{rel}"));
                ui.horizontal(|ui| {
                    ui.label("名稱");
                    ui.add(TextEdit::singleline(name).desired_width(280.0));
                });
                ui.horizontal(|ui| {
                    ui.label("資料夾");
                    folder_combo(ui, "rename-folder", folder, &folders);
                });
                ui.checkbox(update_links, "同時更新其他筆記裡連到它的 [[連結]]");
                if let Some(err) = vault::invalid_name(name) {
                    ui.colored_label(ui.visuals().warn_fg_color, err);
                }
                let enter = !editor_focused && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("確定").clicked() || enter {
                        let (r, f, n, u) = (rel.clone(), folder.clone(), name.clone(), *update_links);
                        after = Some(Box::new(move |app: &mut SumiApp| app.do_rename(&r, &f, &n, u)));
                        keep = false;
                    }
                    if ui.button("取消").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::RenameFolder { rel, parent, name } => {
                ui.label(format!("目前：{rel}"));
                ui.horizontal(|ui| {
                    ui.label("名稱");
                    ui.add(TextEdit::singleline(name).desired_width(280.0));
                });
                ui.horizontal(|ui| {
                    ui.label("放在");
                    let choices: Vec<String> = folders.iter().filter(|f| !(*f == rel || f.starts_with(&format!("{rel}/")))).cloned().collect();
                    folder_combo(ui, "rename-parent", parent, &choices);
                });
                ui.label(RichText::new("用 [[名稱]] 寫的連結不受影響。").small().weak());
                let enter = !editor_focused && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("確定").clicked() || enter {
                        let (r, p, n) = (rel.clone(), parent.clone(), name.clone());
                        after = Some(Box::new(move |app: &mut SumiApp| app.do_move_folder(&r, &p, &n)));
                        keep = false;
                    }
                    if ui.button("取消").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::ConfirmDelete { rel, is_folder } => {
                if *is_folder {
                    ui.label(format!("要刪除資料夾「{rel}」和裡面的所有檔案嗎？"));
                } else {
                    ui.label(format!("要刪除「{}」嗎？", vault::stem_of(rel)));
                }
                ui.label(RichText::new("檔案會移到筆記庫裡的 .trash 資料夾，之後還能找回來。").small().weak());
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("刪除").color(ui.visuals().error_fg_color)).clicked() {
                        let r = rel.clone();
                        let folder = *is_folder;
                        after = Some(Box::new(move |app: &mut SumiApp| app.delete_path(&r, folder)));
                        keep = false;
                    }
                    if ui.button("取消").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::RenameFile { rel, folder, name } => {
                ui.label(format!("目前：{rel}"));
                ui.horizontal(|ui| {
                    ui.label("檔名");
                    ui.add(TextEdit::singleline(name).desired_width(280.0));
                });
                ui.horizontal(|ui| {
                    ui.label("資料夾");
                    folder_combo(ui, "rename-file-folder", folder, &folders);
                });
                if let Some(err) = vault::invalid_name(name) {
                    ui.colored_label(ui.visuals().warn_fg_color, err);
                }
                let enter = !editor_focused && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("確定").clicked() || enter {
                        let (r, f, n) = (rel.clone(), folder.clone(), name.clone());
                        after = Some(Box::new(move |app: &mut SumiApp| app.do_rename_file(&r, &f, &n)));
                        keep = false;
                    }
                    if ui.button("取消").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::History { rel, list, sel, preview } => {
                ui.label(format!("「{}」較舊的版本（每次存檔最多每 5 分鐘保留一份）", vault::stem_of(rel)));
                ui.horizontal_top(|ui| {
                    ScrollArea::vertical().id_salt("hist-list").max_height(360.0).max_width(200.0).show(ui, |ui| {
                        for (i, (t, p)) in list.iter().enumerate() {
                            let when = chrono::DateTime::from_timestamp(*t as i64, 0)
                                .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
                                .unwrap_or_default();
                            if ui.selectable_label(*sel == i, when).clicked() {
                                *sel = i;
                                *preview = std::fs::read_to_string(p).unwrap_or_default();
                            }
                        }
                    });
                    ui.separator();
                    ScrollArea::vertical().id_salt("hist-preview").max_height(360.0).show(ui, |ui| {
                        ui.set_width(420.0);
                        ui.label(RichText::new(preview.as_str()).monospace());
                    });
                });
                ui.horizontal(|ui| {
                    if ui.button("還原這個版本").on_hover_text("目前的內容會先另存一份舊版本").clicked() {
                        let (r, text) = (rel.clone(), preview.clone());
                        after = Some(Box::new(move |app: &mut SumiApp| {
                            if app.n.cur.as_deref() == Some(r.as_str()) {
                                if let Some(v) = &app.vault {
                                    v.snapshot_now(&r, &app.n.buf);
                                }
                                app.n.buf = text;
                                app.n.dirty = true;
                                app.n.last_edit = Instant::now() - AUTOSAVE_AFTER;
                                app.n.hl_cache = None;
                                app.set_status("已還原，會自動儲存");
                            }
                        }));
                        keep = false;
                    }
                    if ui.button("複製內容").clicked() {
                        ui.ctx().copy_text(preview.clone());
                    }
                    if ui.button("關閉").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::Extract { name, start, end, text } => {
                ui.label("把選取的文字移到一篇新筆記，原處換成連結。");
                ui.horizontal(|ui| {
                    ui.label("新筆記名稱");
                    let r = ui.add(TextEdit::singleline(name).desired_width(260.0));
                    r.request_focus();
                });
                if let Some(err) = vault::invalid_name(name) {
                    ui.colored_label(ui.visuals().warn_fg_color, err);
                }
                let enter = !editor_focused && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("建立").clicked() || enter {
                        let (n, a, b, t) = (name.clone(), *start, *end, text.clone());
                        after = Some(Box::new(move |app: &mut SumiApp| app.finish_extract(&n, a, b, &t)));
                        keep = false;
                    }
                    if ui.button("取消").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::ExternalChange { rel } => {
                ui.label(format!("「{}」在 {} 以外被修改過，而這裡也有還沒儲存的變更。", vault::stem_of(rel), APP_NAME));
                ui.horizontal(|ui| {
                    if ui.button("用這裡的內容覆蓋").clicked() {
                        after = Some(Box::new(|app: &mut SumiApp| app.force_save_current()));
                        keep = false;
                    }
                    if ui.button("改用磁碟上的版本").clicked() {
                        let r = rel.clone();
                        after = Some(Box::new(move |app: &mut SumiApp| {
                            if let Some(v) = app.vault.as_mut() {
                                // our unsaved text stays recoverable in file history
                                v.snapshot_now(&r, &app.n.buf);
                                v.rescan_note(&r);
                            }
                            app.n.dirty = false;
                            app.n.cur = None;
                            app.open_note(&r, false);
                        }));
                        keep = false;
                    }
                    if ui.button("先不要").clicked() {
                        // ask again later, not on every autosave
                        after = Some(Box::new(|app: &mut SumiApp| app.n.last_edit = Instant::now() + Duration::from_secs(30)));
                        keep = false;
                    }
                });
            }
            Dialog::Message { text, .. } => {
                ui.label(text.as_str());
                if ui.button("好").clicked() || (!editor_focused && ui.input(|i| i.key_pressed(Key::Enter))) {
                    keep = false;
                }
            }
            Dialog::Settings => {
                self.settings_ui(ui, &folders);
                if ui.button("關閉").clicked() {
                    keep = false;
                }
            }
            Dialog::Help => {
                help_ui(ui);
                if ui.button("關閉").clicked() {
                    keep = false;
                }
            }
        });
        if esc && !matches!(d, Dialog::ExternalChange { .. }) {
            keep = false;
        }
        if keep {
            self.dialog = Some(d);
        } else if matches!(d, Dialog::Settings) {
            self.cfg.save();
            self.save_vault_settings();
        }
        if let Some(f) = after {
            f(self);
        }
    }

    fn settings_ui(&mut self, ui: &mut Ui, folders: &[String]) {
        egui::Grid::new("settings").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("外觀");
            ui.horizontal(|ui| {
                let before = self.cfg.theme;
                ui.radio_value(&mut self.cfg.theme, Theme::System, "跟隨系統");
                ui.radio_value(&mut self.cfg.theme, Theme::Light, "淺色");
                ui.radio_value(&mut self.cfg.theme, Theme::Dark, "深色");
                if before != self.cfg.theme {
                    apply_theme(ui.ctx(), self.cfg.theme);
                }
            });
            ui.end_row();
            ui.label("強調色");
            ui.horizontal(|ui| {
                for a in crate::config::Accent::ALL {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                    let on = self.cfg.accent == a;
                    let t = style::anim(ui.ctx(), resp.id.with("on"), on, 0.2);
                    let h = style::anim(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
                    let c = style::swatch(a);
                    ui.painter().circle_filled(rect.center(), 8.0 + 2.0 * h, c);
                    if t > 0.01 {
                        ui.painter().circle_stroke(rect.center(), 11.0 + 1.0 * t, egui::Stroke::new(2.0 * t, c));
                    }
                    let name = a.name();
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                    if resp.on_hover_text(name).clicked() && !on {
                        self.cfg.accent = a;
                        style::apply(ui.ctx(), self.cfg.accent, self.cfg.reduce_motion);
                    }
                }
            });
            ui.end_row();
            ui.label("動畫");
            if ui.checkbox(&mut self.cfg.reduce_motion, "減少動畫（遠端桌面或電腦較慢時建議勾選）").changed() {
                style::apply(ui.ctx(), self.cfg.accent, self.cfg.reduce_motion);
            }
            ui.end_row();
            ui.label("版面");
            ui.checkbox(&mut self.cfg.readable_width, "限制行寬，讓長文比較好讀");
            ui.end_row();
            ui.label("編輯器字級");
            ui.add(egui::Slider::new(&mut self.cfg.editor_font_size, 11.0..=32.0).step_by(1.0));
            ui.end_row();
            ui.label("整體縮放");
            let mut z = ui.ctx().zoom_factor();
            if ui.add(egui::Slider::new(&mut z, 0.6..=2.5).step_by(0.05)).changed() {
                ui.ctx().set_zoom_factor(z);
                self.cfg.zoom = z;
            }
            ui.end_row();
            ui.label("新筆記放在");
            folder_combo(ui, "new-note-folder", &mut self.cfg.new_note_folder, folders);
            ui.end_row();
            ui.label("重新命名時");
            ui.checkbox(&mut self.cfg.update_links_on_rename, "自動更新其他筆記裡的連結");
            ui.end_row();
            ui.label("中文字型");
            ui.vertical(|ui| {
                let cur = self.font_used.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "（沒有找到）".into());
                ui.label(RichText::new(cur).small());
                ui.horizontal(|ui| {
                    if ui.button("選擇字型檔…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("字型", &["ttf", "otf", "ttc"]).pick_file() {
                            self.font_used = crate::fonts::install(ui.ctx(), Some(&p));
                            self.cfg.font_path = Some(p);
                        }
                    }
                    if self.cfg.font_path.is_some() && ui.button("改回系統字型").clicked() {
                        self.cfg.font_path = None;
                        self.font_used = crate::fonts::install(ui.ctx(), None);
                    }
                });
            });
            ui.end_row();
            ui.label("繪圖方式");
            ui.vertical(|ui| {
                let mut r = self.cfg.renderer.clone().unwrap_or_else(|| "auto".into());
                egui::ComboBox::from_id_salt("renderer").selected_text(match r.as_str() {
                    "glow" => "OpenGL",
                    "wgpu" => "Direct3D／Vulkan",
                    _ => "自動",
                }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut r, "auto".to_string(), "自動");
                    ui.selectable_value(&mut r, "glow".to_string(), "OpenGL");
                    ui.selectable_value(&mut r, "wgpu".to_string(), "Direct3D／Vulkan");
                });
                self.cfg.renderer = if r == "auto" { None } else { Some(r) };
                ui.label(RichText::new(format!("目前使用：{}（下次啟動生效）", if self.renderer == "wgpu" { "Direct3D／Vulkan" } else { "OpenGL" })).small().weak());
            });
            ui.end_row();
            ui.label("設定檔");
            ui.label(RichText::new(crate::config::config_path().display().to_string()).small());
            ui.end_row();
        });
        if self.vault.is_some() {
            ui.separator();
            ui.label(RichText::new("這個筆記庫的設定（存在筆記庫的 .sumi 資料夾）").strong());
            egui::Grid::new("vault-settings").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("每日筆記資料夾");
                folder_combo(ui, "daily-folder", &mut self.vs.daily_folder, folders);
                ui.end_row();
                ui.label("每日筆記檔名格式");
                ui.vertical(|ui| {
                    ui.add(TextEdit::singleline(&mut self.vs.daily_format).desired_width(200.0));
                    let fmt = vault::moment_to_chrono(&self.vs.daily_format);
                    let sample = std::panic::catch_unwind(|| chrono::Local::now().format(&fmt).to_string()).unwrap_or_else(|_| "（格式有誤）".into());
                    ui.label(RichText::new(format!("今天會是：{sample}　（YYYY 年、MM 月、DD 日、dddd 星期）")).small().weak());
                });
                ui.end_row();
                ui.label("每日筆記範本");
                ui.add(TextEdit::singleline(&mut self.vs.daily_template).hint_text("例如 templates/每日").desired_width(200.0));
                ui.end_row();
                ui.label("範本資料夾");
                folder_combo(ui, "tpl-folder", &mut self.vs.templates_folder, folders);
                ui.end_row();
                ui.label("附件（圖片）資料夾");
                folder_combo(ui, "att-folder", &mut self.vs.attachments_folder, folders);
                ui.end_row();
            });
        }
        ui.add_space(8.0);
    }

    /// Move a note, file or folder to `.trash` and close what showed it.
    fn delete_path(&mut self, r: &str, folder: bool) {
        let lower = r.to_lowercase();
        let hit = |c: &str| c == r || (folder && c.to_lowercase().starts_with(&format!("{lower}/")));
        if self.n.cur.as_deref().map_or(false, hit) {
            self.retire_editor();
            self.n = NoteState::default();
        }
        self.n.history.retain(|h| !hit(h));
        self.n.hist_pos = self.n.hist_pos.min(self.n.history.len());
        // drop canvas tabs without saving them back
        let mut i = 0;
        while i < self.tabs.len() {
            let remove = matches!(&self.tabs[i], Tab::Canvas(c) if hit(&c.rel));
            if remove && i != self.active {
                self.tabs.remove(i);
                if self.active > i {
                    self.active -= 1;
                }
                continue;
            }
            if remove {
                self.tabs[i] = Tab::Note(NoteState::default());
            }
            if let Tab::Note(st) = &mut self.tabs[i] {
                if st.cur.as_deref().map_or(false, hit) {
                    *st = NoteState::default();
                }
                st.history.retain(|h| !hit(h));
                st.hist_pos = st.hist_pos.min(st.history.len());
            }
            i += 1;
        }
        self.bookmarks_moved(r, None);
        if let Some(v) = self.vault.as_mut() {
            match v.trash(r) {
                Ok(()) => self.set_status("已移到 .trash"),
                Err(e) => self.message("無法刪除", e.to_string()),
            }
        }
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        if self.n.dirty && !self.n.read_only {
            let since = self.n.last_edit.elapsed();
            if since >= AUTOSAVE_AFTER && self.dialog.is_none() {
                self.save_current();
            } else {
                ctx.request_repaint_after(AUTOSAVE_AFTER.saturating_sub(since) + Duration::from_millis(20));
            }
        }
    }

    /// When the window comes back to the front, pick up changes made by other programs.
    fn refresh_on_focus(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused {
            if let Some(v) = self.vault.as_mut() {
                v.rescan();
                if let Some(rel) = self.n.cur.clone() {
                    if !v.contains(&rel) {
                        if !self.n.dirty {
                            self.retire_editor();
                            self.n.cur = None;
                            self.n.buf.clear();
                            self.set_status("目前的筆記已在外部被刪除或移動");
                        }
                    } else if !self.n.dirty && self.reload_active_if_clean() {
                        self.set_status("已載入外部修改的內容");
                    }
                }
            }
        }
        if !focused && self.was_focused {
            // leaving the window is a good moment to save
            self.save_current();
            self.cfg.save();
        }
        self.was_focused = focused;
    }
}

impl eframe::App for SumiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(feature = "soak")]
        self.soak_step(&ctx);

        if ctx.input(|i| i.viewport().close_requested()) {
            // remember the window size for next time
            let (inner, maxed) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().maximized.unwrap_or(false)));
            self.cfg.window_maximized = maxed;
            if let (Some(r), false) = (inner, maxed) {
                // egui reports zoomed points; the window is created at zoom 1
                let z = ctx.zoom_factor();
                let (w, h) = (r.width() * z, r.height() * z);
                if w >= 640.0 && h >= 400.0 {
                    self.cfg.window_size = Some([w, h]); // minimized windows report ~0: keep the old size
                }
            }
            // focus mode is for this session only
            if let Some((l, r)) = self.ux.focus_restore.take() {
                self.cfg.show_left = l;
                self.cfg.show_right = r;
            }
            self.save_canvases(true);
            let ok = self.save_current();
            self.cfg.zoom = ctx.zoom_factor();
            self.cfg.save();
            if !ok && !self.allow_close {
                self.allow_close = true; // a second close goes through
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        if !self.ux.size_checked {
            // a size saved on a bigger monitor must not push the window off this one
            let (inner, mon) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().monitor_size));
            if let (Some(r), Some(m)) = (inner, mon) {
                self.ux.size_checked = true;
                if m.x > 100.0 && m.y > 100.0 && (r.width() > m.x || r.height() > m.y) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(r.width().min(m.x * 0.9), r.height().min(m.y * 0.85))));
                }
            }
        }
        self.handle_shortcuts(&ctx);
        self.handle_dropped(&ctx);
        self.refresh_on_focus(&ctx);

        let shown = self.current_file();
        let title = match (&self.vault, &shown) {
            (Some(v), Some(c)) => format!("{}{} - {} - {}", if self.n.dirty { "● " } else { "" }, file_label(c), vault_name(&v.root), APP_NAME),
            (Some(v), None) => format!("{} - {}", vault_name(&v.root), APP_NAME),
            _ => APP_NAME.to_string(),
        };
        if title != self.last_title {
            self.last_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(2.0);
            self.toolbar(ui);
            ui.add_space(2.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));

        if self.vault.is_none() {
            egui::CentralPanel::default_margins().show(ui, |ui| self.welcome(ui));
            self.palette_ui(&ctx);
            self.dialogs(&ctx);
            style::show_toasts(&ctx, &mut self.ux.toasts);
            return;
        }
        // side panels slide in and out; on a narrow window they step aside so the note keeps room
        let room = ui.available_width();
        let show_right = self.cfg.show_right && room >= 260.0 + 280.0 + 420.0;
        let show_left = self.cfg.show_left && room >= 260.0 + 380.0;
        egui::Panel::left("left")
            .resizable(true)
            .default_size(260.0)
            .size_range(160.0..=600.0)
            .show_animated_inside(ui, show_left, |ui| self.left_panel(ui));
        egui::Panel::right("right")
            .resizable(true)
            .default_size(280.0)
            .size_range(160.0..=600.0)
            .show_animated_inside(ui, show_right, |ui| self.right_panel(ui));
        egui::CentralPanel::default_margins().show(ui, |ui| self.center(ui));
        self.switcher_ui(&ctx);
        self.palette_ui(&ctx);
        self.dialogs(&ctx);
        self.autosave(&ctx);
        self.save_canvases(false);
        self.housekeeping(&ctx);
        style::show_toasts(&ctx, &mut self.ux.toasts);
        if let Some(url) = self.pending_open_url.take() {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        if (ctx.zoom_factor() - self.cfg.zoom).abs() > 0.001 {
            self.cfg.zoom = ctx.zoom_factor();
        }
    }
}

// ---------------------------------------------------------------------- helpers

fn apply_theme(ctx: &egui::Context, t: Theme) {
    ctx.set_theme(match t {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
}

fn vault_name(root: &Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| root.display().to_string())
}

/// (CJK characters, other words) for the status bar.
pub(super) fn count_text(t: &str) -> (usize, usize) {
    let is_cjk = |c: char| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF);
    let (mut cjk, mut words, mut in_word) = (0, 0, false);
    for c in t.chars() {
        if is_cjk(c) {
            cjk += 1;
            in_word = false;
        } else if c.is_alphanumeric() {
            if !in_word {
                words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    (cjk, words)
}

/// `file://` image URIs in preview text.
pub(super) fn image_uris(t: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // `<file:///C:/My Notes/a.png>` (may contain spaces) or a bare `file:///…`
    let re = RE.get_or_init(|| regex::Regex::new(r"<(file://[^>\n]+)>|(file://[^)>\s]+)").unwrap());
    let mut v: Vec<String> = re.captures_iter(t).filter_map(|c| c.get(1).or_else(|| c.get(2))).map(|m| m.as_str().to_string()).collect();
    v.sort();
    v.dedup();
    v
}

pub(super) fn text_hash(t: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

fn cursor_byte(ctx: &egui::Context, id: Id, text: &str) -> usize {
    let ci = TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0)
        .unwrap_or_else(|| text.chars().count());
    text.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(text.len())
}

/// Files we never launch from a link or the file tree.
fn is_executable(path: &str) -> bool {
    let p = path.trim().trim_end_matches(['/', '\\']).to_lowercase();
    [
        ".exe", ".bat", ".cmd", ".com", ".scr", ".pif", ".msi", ".msp", ".ps1", ".psm1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh", ".hta",
        ".lnk", ".url", ".reg", ".cpl", ".dll", ".jar", ".appref-ms", ".application", ".gadget", ".inf", ".scf", ".sh", ".py",
    ]
    .iter()
    .any(|e| p.ends_with(e))
}

/// Name shown in the tree: notes without `.md`, other files with their extension.
fn file_label(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if name.to_lowercase().ends_with(".md") {
        vault::stem_of(rel)
    } else if name.to_lowercase().ends_with(".canvas") {
        name[..name.len() - 7].to_string()
    } else {
        name.to_string()
    }
}

fn hash_str(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Sort "第2章" before "第10章".
fn natural_key(s: &str) -> Vec<(u8, u64, String)> {
    let mut out = Vec::new();
    let mut num = String::new();
    let mut txt = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_digit() {
            if !txt.is_empty() {
                out.push((1, 0, std::mem::take(&mut txt)));
            }
            num.push(c);
        } else {
            if !num.is_empty() {
                out.push((0, num.parse().unwrap_or(u64::MAX), String::new()));
                num.clear();
            }
            txt.push(c);
        }
    }
    if !num.is_empty() {
        out.push((0, num.parse().unwrap_or(u64::MAX), String::new()));
    }
    if !txt.is_empty() {
        out.push((1, 0, txt));
    }
    out
}

fn folder_combo(ui: &mut Ui, id: &str, value: &mut String, folders: &[String]) {
    let shown = if value.is_empty() { "（筆記庫根目錄）".to_string() } else { value.clone() };
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(280.0).show_ui(ui, |ui| {
        ui.selectable_value(value, String::new(), "（筆記庫根目錄）");
        for f in folders {
            ui.selectable_value(value, f.clone(), f.as_str());
        }
    });
}

fn task_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?m)^[ \t]*(?:>[ \t]*)*(?:[-*+]|\d+[.)])[ \t]+\[( |x|X)\]").unwrap())
}

/// Checkbox states of task-list items, in order, outside code blocks.
fn task_states(text: &str) -> Vec<bool> {
    let masked = markdown::mask_code_and_comments(text);
    task_re().captures_iter(&masked).map(|c| &text[c.get(1).unwrap().range()] != " ").collect()
}

fn toggle_task(text: &mut String, k: usize, checked: bool) {
    let masked = markdown::mask_code_and_comments(text);
    if let Some(c) = task_re().captures_iter(&masked).nth(k) {
        let r = c.get(1).unwrap().range();
        text.replace_range(r, if checked { "x" } else { " " });
    }
}

fn help_ui(ui: &mut Ui) {
    ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
        egui::Grid::new("help").num_columns(2).spacing([24.0, 4.0]).show(ui, |ui| {
            for (k, d) in [
                ("Ctrl+P", "命令面板：所有功能都在這裡"),
                ("Ctrl+O", "快速開啟（找不到就建立；Ctrl+Enter 開在新分頁）"),
                ("Ctrl+N", "新增筆記"),
                ("Ctrl+Shift+F", "搜尋全部筆記"),
                ("Ctrl+F / Ctrl+H", "在筆記中尋找／取代"),
                ("Ctrl+G", "關聯圖"),
                ("Ctrl+Shift+D", "今天的每日筆記"),
                ("Ctrl+T", "插入範本"),
                ("Ctrl+D", "加入／移除書籤"),
                ("Ctrl+E", "切換 編輯／分割／預覽"),
                ("Ctrl+W / Ctrl+Tab", "關閉分頁／切換分頁"),
                ("Ctrl+點連結", "在新分頁開啟"),
                ("Alt+← / Alt+→", "上一篇／下一篇"),
                ("Ctrl+Shift+Enter", "專注模式：收起兩側欄"),
                ("F2", "重新命名目前的筆記"),
                ("Ctrl + 加號／減號", "放大／縮小"),
            ] {
                ui.label(RichText::new(k).monospace().strong());
                ui.label(d);
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("寫法").strong());
        for line in [
            "連結：[[筆記]]、[[筆記|顯示文字]]、[[筆記#標題]]、[[筆記#^區塊]]",
            "嵌入：![[筆記]]、![[筆記#標題]]、![[圖片.png]]",
            "區塊代號：在段落結尾加上 ^代號",
            "屬性：檔案開頭用 --- 包住，例如 aliases: [別名]、tags: [標籤]",
            "提示框：> [!note] 標題、> [!warning]、> [!tip] …",
            "註解：%%這段不會顯示在預覽%%",
            "標籤：#標籤、#上層/下層",
            "搜尋：tag:#標籤　path:資料夾　file:檔名　\"完整片語\"　-排除　/正規式/",
        ] {
            ui.label(line);
        }
        ui.add_space(6.0);
        ui.label("把圖片檔拖進視窗，會複製到附件資料夾並插入連結。刪除的檔案會移到筆記庫的 .trash 資料夾；每篇筆記的舊版本可用「檔案還原」找回。");
        ui.label(RichText::new(format!("{} {}　完全離線，不連網路。", APP_NAME, env!("CARGO_PKG_VERSION"))).small().weak());
    });
}

const WELCOME_NOTE: &str = "# 歡迎使用墨記

這是一個離線的 Markdown 筆記軟體。每篇筆記就是資料夾裡的一個 `.md` 檔，可以用任何文字編輯器打開。

## 試試看
- 輸入 `[[` 會跳出筆記清單，選一篇就能建立連結，例如 [[第一篇筆記]]
- 點預覽裡的連結會開啟那篇筆記；還不存在的話會自動建立
- 右側欄會顯示「反向連結」：哪些筆記連到目前這篇
- 按 Ctrl+Shift+F 搜尋全部筆記，Ctrl+O 快速開啟
- 寫 #標籤，左側「標籤」分頁就會列出來

## 待辦清單
- [x] 開啟筆記庫
- [ ] 寫第一篇筆記
- [ ] 試試雙向連結

#入門
";
