//! Tabs, command palette and the features built on top of the core editor:
//! daily notes, templates, bookmarks, find & replace, file history, export,
//! graph and canvas tabs.

use super::*;
use crate::style::{self, ic};
use crate::canvas::CanvasState;
use crate::graph::GraphState;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Cmd {
    NewNote,
    NewNoteTab,
    QuickOpen,
    Search,
    Daily,
    InsertTemplate,
    UniqueNote,
    RandomNote,
    Graph,
    NewCanvas,
    ToggleBookmark,
    History,
    Extract,
    ExportNote,
    ExportVault,
    Rename,
    Delete,
    CycleView,
    Find,
    Replace,
    CloseTab,
    Rescan,
    Settings,
    Help,
    ToggleTheme,
    ToUtf8,
    CopyLink,
    InsertDate,
    InsertTime,
    OpenVault,
    Back,
    Forward,
    ToggleLeft,
    ToggleRight,
    FocusMode,
    VatImport,
    VatExport,
}

pub(super) const COMMANDS: &[(Cmd, &str, &str)] = &[
    (Cmd::NewNote, "新增筆記", "Ctrl+N"),
    (Cmd::NewNoteTab, "在新分頁新增筆記", ""),
    (Cmd::QuickOpen, "快速開啟筆記", "Ctrl+O"),
    (Cmd::Search, "搜尋全部筆記", "Ctrl+Shift+F"),
    (Cmd::Daily, "開啟今天的每日筆記", "Ctrl+Shift+D"),
    (Cmd::InsertTemplate, "插入範本", "Ctrl+T"),
    (Cmd::UniqueNote, "新增以時間命名的筆記", ""),
    (Cmd::RandomNote, "隨機開啟一篇筆記", ""),
    (Cmd::Graph, "開啟關聯圖", "Ctrl+G"),
    (Cmd::NewCanvas, "新增 Canvas 白板", ""),
    (Cmd::ToggleBookmark, "加入／移除書籤", "Ctrl+D"),
    (Cmd::History, "檔案還原（歷史版本）", ""),
    (Cmd::Extract, "把選取的文字移到新筆記", ""),
    (Cmd::ExportNote, "把目前筆記匯出成 HTML", ""),
    (Cmd::ExportVault, "把整個筆記庫匯出成 HTML", ""),
    (Cmd::Rename, "重新命名目前筆記", "F2"),
    (Cmd::Delete, "刪除目前筆記", ""),
    (Cmd::CycleView, "切換 編輯／分割／預覽", "Ctrl+E"),
    (Cmd::Find, "在筆記中尋找", "Ctrl+F"),
    (Cmd::Replace, "在筆記中尋找並取代", "Ctrl+H"),
    (Cmd::CloseTab, "關閉分頁", "Ctrl+W"),
    (Cmd::Back, "上一篇", "Alt+←"),
    (Cmd::Forward, "下一篇", "Alt+→"),
    (Cmd::Rescan, "重新讀取筆記庫", ""),
    (Cmd::InsertDate, "插入今天日期", ""),
    (Cmd::InsertTime, "插入現在時間", ""),
    (Cmd::CopyLink, "複製目前筆記的 [[連結]]", ""),
    (Cmd::ToUtf8, "把目前筆記轉成 UTF-8", ""),
    (Cmd::ToggleLeft, "顯示／隱藏左側欄", ""),
    (Cmd::ToggleRight, "顯示／隱藏右側欄", ""),
    (Cmd::FocusMode, "專注模式（收起兩側欄）", "Ctrl+Shift+Enter"),
    (Cmd::ToggleTheme, "切換深色／淺色", ""),
    (Cmd::OpenVault, "開啟其他筆記庫", ""),
    (Cmd::VatImport, "匯入營業稅工作台備份", ""),
    (Cmd::VatExport, "匯出變更給營業稅工作台", ""),
    (Cmd::Settings, "設定", ""),
    (Cmd::Help, "說明與快捷鍵", "F1"),
];

/// Item dragged in the file tree.
#[derive(Clone)]
pub(super) struct DragItem {
    pub rel: String,
    pub kind: DragKind,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DragKind {
    Note,
    Folder,
    File,
}

/// Byte ranges of `query` in `text`, ignoring case.
pub(super) fn find_matches(text: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let q: Vec<char> = query.chars().map(low).collect();
    let chars: Vec<(usize, char)> = text.char_indices().map(|(b, c)| (b, low(c))).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + q.len() <= chars.len() {
        if chars[i..i + q.len()].iter().zip(&q).all(|((_, a), b)| a == b) {
            let start = chars[i].0;
            let end = chars.get(i + q.len()).map(|c| c.0).unwrap_or(text.len());
            out.push((start, end));
            i += q.len();
            if out.len() >= 5000 {
                break;
            }
        } else {
            i += 1;
        }
    }
    out
}

pub(super) fn obsidian_alerts() -> egui_commonmark::AlertBundle {
    let mut seen = std::collections::HashSet::new();
    let alerts = markdown::CALLOUTS
        .iter()
        .filter(|c| seen.insert(c.0))
        .map(|(id, name, icon, rgb)| egui_commonmark::Alert {
            accent_color: Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
            icon: *icon,
            identifier: id.to_uppercase(),
            identifier_rendered: name.to_string(),
        })
        .collect();
    egui_commonmark::AlertBundle::from_alerts(alerts)
}

fn now() -> chrono::DateTime<chrono::Local> {
    chrono::Local::now()
}

impl SumiApp {
    // ------------------------------------------------------------------ tabs

    pub(super) fn active_is_note(&self) -> bool {
        matches!(self.tabs.get(self.active), Some(Tab::Note(_)))
    }

    /// Save whatever the active tab holds. Returns false if a note could not be saved.
    pub(super) fn save_active(&mut self) -> bool {
        if !self.save_current() {
            return false;
        }
        self.save_canvases(true);
        true
    }

    pub(super) fn switch_tab(&mut self, i: usize) {
        if i == self.active || i >= self.tabs.len() || !self.save_active() {
            return;
        }
        let state = std::mem::take(&mut self.n);
        if let Some(Tab::Note(slot)) = self.tabs.get_mut(self.active) {
            *slot = state;
        }
        self.active = i;
        self.n = match &mut self.tabs[i] {
            Tab::Note(slot) => std::mem::take(slot),
            _ => NoteState::default(),
        };
        // pick up changes made while the tab was in the background
        if let (Some(v), Some(rel)) = (self.vault.as_ref(), self.n.cur.clone()) {
            if !v.contains(&rel) && !self.n.dirty {
                self.retire_editor();
                self.n = NoteState::default();
                return;
            }
        }
        self.reload_active_if_clean();
    }

    pub(super) fn push_tab(&mut self, tab: Tab) {
        if !self.save_active() {
            return;
        }
        self.tabs.push(tab);
        let i = self.tabs.len() - 1;
        // switch without saving again
        let state = std::mem::take(&mut self.n);
        if let Some(Tab::Note(slot)) = self.tabs.get_mut(self.active) {
            *slot = state;
        }
        self.active = i;
        self.n = match &mut self.tabs[i] {
            Tab::Note(slot) => std::mem::take(slot),
            _ => NoteState::default(),
        };
    }

    pub(super) fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let was_active = i == self.active;
        if was_active {
            if !self.save_active() {
                return;
            }
            let state = std::mem::take(&mut self.n);
            if let Some(Tab::Note(slot)) = self.tabs.get_mut(self.active) {
                *slot = state;
            }
        } else if let Tab::Canvas(c) = &mut self.tabs[i] {
            if let Some(v) = &self.vault {
                if let Err(e) = c.save(v) {
                    self.message("存檔失敗", e.to_string());
                    return;
                }
            }
        }
        if let Some(Tab::Note(st)) = self.tabs.get(i) {
            if let Some(c) = &st.cur {
                self.ux.retired_editors.push(Id::unique(("sumi-editor", c.as_str(), st.edit_gen)));
            }
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::Note(NoteState::default()));
        }
        if self.active > i {
            self.active -= 1;
        } else if was_active {
            self.active = i.min(self.tabs.len() - 1);
        }
        if was_active {
            self.n = match &mut self.tabs[self.active] {
                Tab::Note(slot) => std::mem::take(slot),
                _ => NoteState::default(),
            };
        }
    }

    /// Make sure the active tab shows notes (a graph/canvas tab is replaced).
    pub(super) fn ensure_note_tab(&mut self) {
        if !self.active_is_note() {
            self.save_canvases(true);
            self.tabs[self.active] = Tab::Note(NoteState::default());
            self.retire_editor();
            self.n = NoteState::default();
        }
    }

    pub(super) fn open_in_new_tab(&mut self, rel: &str) {
        self.push_tab(Tab::Note(NoteState::default()));
        self.open_note(rel, true);
    }

    pub(super) fn open_graph(&mut self) {
        if let Some(i) = self.tabs.iter().position(|t| matches!(t, Tab::Graph(_))) {
            self.switch_tab(i);
        } else {
            self.push_tab(Tab::Graph(GraphState::global()));
        }
    }

    pub(super) fn open_canvas(&mut self, rel: &str) {
        if let Some(i) = self.tabs.iter().position(|t| matches!(t, Tab::Canvas(c) if c.rel == rel)) {
            self.switch_tab(i);
            return;
        }
        let Some(v) = &self.vault else { return };
        let c = CanvasState::load(v, rel);
        if !self.n.dirty && self.n.cur.is_none() && self.active_is_note() {
            self.tabs[self.active] = Tab::Canvas(c);
        } else {
            self.push_tab(Tab::Canvas(c));
        }
    }

    pub(super) fn new_canvas(&mut self) {
        let folder = self.cfg.new_note_folder.clone();
        let Some(v) = self.vault.as_mut() else { return };
        match v.create_file(&folder, "未命名白板", "canvas", "{\n  \"nodes\": [],\n  \"edges\": []\n}\n") {
            Ok(rel) => self.open_canvas(&rel),
            Err(e) => self.message("無法建立白板", e.to_string()),
        }
    }

    /// Save canvases with unsaved changes (all of them if `force`, else only after a pause).
    pub(super) fn save_canvases(&mut self, force: bool) {
        let Some(v) = &self.vault else { return };
        let mut err = None;
        for t in self.tabs.iter_mut() {
            if let Tab::Canvas(c) = t {
                if c.dirty && (force || c.last_edit.elapsed() >= AUTOSAVE_AFTER) {
                    if let Err(e) = c.save(v) {
                        err = Some(e.to_string());
                    }
                }
            }
        }
        if let Some(e) = err {
            self.set_status(format!("白板存檔失敗：{e}"));
        }
    }

    fn tab_title(&self, i: usize) -> (String, bool) {
        if i == self.active {
            if let Tab::Note(_) = &self.tabs[i] {
                return (self.n.cur.as_deref().map(vault::stem_of).unwrap_or_else(|| "新分頁".into()), self.n.dirty);
            }
        }
        match &self.tabs[i] {
            Tab::Note(s) => (s.cur.as_deref().map(vault::stem_of).unwrap_or_else(|| "新分頁".into()), s.dirty),
            Tab::Graph(_) => ("關聯圖".into(), false),
            Tab::Canvas(c) => (vault::stem_of(&c.rel).trim_end_matches(".canvas").to_string(), c.dirty),
        }
    }

    pub(super) fn tab_bar(&mut self, ui: &mut Ui) {
        let mut switch = None;
        let mut close = None;
        let mut new_tab = false;
        let mut active_rect: Option<egui::Rect> = None;
        ScrollArea::horizontal().id_salt("tabs").max_height(34.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for i in 0..self.tabs.len() {
                    let (title, dirty) = self.tab_title(i);
                    let short: String = title.chars().take(22).collect();
                    let short = if title.chars().count() > 22 { format!("{short}…") } else { short };
                    let icon = match &self.tabs[i] {
                        Tab::Note(_) => ic::FILE_TEXT,
                        Tab::Graph(_) => ic::GRAPH,
                        Tab::Canvas(_) => ic::SQUARES_FOUR,
                    };
                    let selected = i == self.active;
                    let font = egui::FontId::proportional(13.5);
                    let galley = ui.fonts_mut(|f| f.layout_no_wrap(format!("{icon}  {short}"), font.clone(), Color32::PLACEHOLDER));
                    let w = galley.size().x + 44.0;
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::click());
                    let label = title.clone();
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, &label));
                    let ctx = ui.ctx().clone();
                    let h = style::anim(&ctx, resp.id.with("h"), resp.hovered(), 0.12);
                    let v = ui.visuals().clone();
                    let bg = Color32::TRANSPARENT.lerp_to_gamma(v.widgets.hovered.weak_bg_fill, h * 0.7);
                    let bg = if selected { v.faint_bg_color } else { bg };
                    ui.painter().rect_filled(rect.shrink2(egui::vec2(0.0, 2.0)), 7.0, bg);
                    let fg = if selected { v.strong_text_color() } else { v.text_color().gamma_multiply(0.75).lerp_to_gamma(v.strong_text_color(), h) };
                    ui.painter().galley(egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0), galley, fg);
                    // close button on the right; a dot instead while unsaved (like many editors)
                    let cr = egui::Rect::from_center_size(egui::pos2(rect.right() - 15.0, rect.center().y), egui::vec2(18.0, 18.0));
                    let cresp = ui.interact(cr, resp.id.with("close"), egui::Sense::click());
                    let close_label = format!("關閉分頁：{title}");
                    cresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &close_label));
                    let ch = style::anim(&ctx, cresp.id.with("h"), cresp.hovered(), 0.1);
                    if ch > 0.0 {
                        ui.painter().rect_filled(cr, 4.0, v.widgets.hovered.weak_bg_fill.gamma_multiply(ch));
                    }
                    let show_x = resp.hovered() || cresp.hovered() || (selected && !dirty);
                    let glyph = if dirty && !cresp.hovered() && !resp.hovered() { ic::CIRCLE } else { ic::X };
                    if show_x || dirty {
                        let gc = if glyph == ic::CIRCLE { Color32::from_rgb(0xE0, 0xA0, 0x40) } else { v.text_color().gamma_multiply(0.6 + 0.4 * ch) };
                        let gtext = if glyph == ic::CIRCLE { style::filled(ic::CIRCLE, 9.0) } else { RichText::new(ic::X).size(12.0) };
                        let gal = egui::WidgetText::from(gtext).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::FontSelection::Default);
                        ui.painter().galley(cr.center() - gal.size() / 2.0, gal, gc);
                    }
                    if cresp.on_hover_text("關閉分頁（Ctrl+W）").clicked() {
                        close = Some(i);
                    } else if resp.clicked() {
                        switch = Some(i);
                    }
                    if resp.middle_clicked() {
                        close = Some(i);
                    }
                    if selected {
                        active_rect = Some(rect);
                    }
                    if title.chars().count() > 22 {
                        resp.on_hover_text(title);
                    }
                }
                if style::icon_button(ui, ic::PLUS, "新分頁").clicked() {
                    new_tab = true;
                }
            });
            // the accent line under the active tab glides to the new tab
            if let Some(r) = active_rect {
                let ctx = ui.ctx().clone();
                let x = style::glide(&ctx, Id::unique("tab-ind-x"), r.left() + 8.0, 0.2);
                let w = style::glide(&ctx, Id::unique("tab-ind-w"), r.width() - 16.0, 0.2);
                let acc = ui.visuals().selection.stroke.color;
                ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x, r.bottom() - 3.0), egui::vec2(w.max(0.0), 2.5)), 2.0, acc);
            }
        });
        if let Some(i) = close {
            self.close_tab(i);
        } else if let Some(i) = switch {
            self.switch_tab(i);
        } else if new_tab {
            self.push_tab(Tab::Note(NoteState::default()));
        }
    }

    pub(super) fn graph_tab(&mut self, ui: &mut Ui) {
        let SumiApp { tabs, vault, active, .. } = self;
        let (Some(Tab::Graph(g)), Some(v)) = (tabs.get_mut(*active), vault.as_ref()) else { return };
        let mut force = false;
        ui.horizontal(|ui| {
            ui.label("篩選");
            force |= ui.add(TextEdit::singleline(&mut g.filter).hint_text("檔名包含…").desired_width(160.0)).changed();
            force |= ui.checkbox(&mut g.show_orphans, "顯示沒有連結的筆記").changed();
            force |= ui.checkbox(&mut g.show_ghosts, "顯示還沒建立的筆記").changed();
            if ui.button("重新排列").clicked() {
                g.reset_layout();
            }
            if ui.button("置中").clicked() {
                g.refit();
            }
            ui.label(RichText::new(format!("{} 個節點　拖曳移動、滾輪縮放、點一下開啟", g.nodes.len())).small().weak());
        });
        g.sync(v, None, force);
        let size = ui.available_size();
        let clicked = g.ui(ui, None, size);
        if let Some((rel, new_tab)) = clicked {
            self.open_graph_target(&rel, new_tab);
        }
    }

    pub(super) fn open_graph_target(&mut self, rel: &str, new_tab: bool) {
        if let Some(ghost) = rel.strip_prefix('?') {
            let t = ghost.to_string();
            self.ensure_note_tab();
            self.follow_wiki(&t);
            return;
        }
        if new_tab {
            self.open_in_new_tab(rel);
        } else {
            self.ensure_note_tab();
            self.open_note(rel, true);
        }
    }

    pub(super) fn canvas_tab(&mut self, ui: &mut Ui) {
        let mut add_note = false;
        {
            let SumiApp { tabs, active, .. } = self;
            let Some(Tab::Canvas(c)) = tabs.get_mut(*active) else { return };
            if let Some(e) = &c.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return;
            }
            ui.horizontal(|ui| {
                if ui.button("＋ 文字卡").clicked() {
                    c.add_text(None);
                }
                if ui.button("＋ 筆記卡").clicked() {
                    add_note = true;
                }
                if ui.button("＋ 群組").clicked() {
                    c.add_group();
                }
                ui.separator();
                ui.add_enabled_ui(c.has_selection(), |ui| {
                    ui.label("顏色");
                    for (code, name) in [("", "無"), ("1", "紅"), ("2", "橘"), ("3", "黃"), ("4", "綠"), ("5", "藍"), ("6", "紫")] {
                        let col = crate::canvas::color_of(code).unwrap_or(ui.visuals().weak_text_color());
                        if ui.add(egui::Button::new(RichText::new("●").color(col))).on_hover_text(name).clicked() {
                            c.set_color(code);
                        }
                    }
                    if ui.button("🗑 刪除").clicked() {
                        c.delete_selected();
                    }
                });
                if ui.button("置中").clicked() {
                    c.fit_view();
                }
                ui.label(RichText::new("空白處按兩下新增卡片；選取後拖右側圓點連線、拖右下角調整大小").small().weak());
            });
        }
        if add_note {
            self.switcher = Some(Switcher { query: String::new(), selected: 0, just_opened: true, purpose: SwitcherPurpose::CanvasCard });
        }
        let SumiApp { tabs, vault, active, .. } = self;
        let (Some(Tab::Canvas(c)), Some(v)) = (tabs.get_mut(*active), vault.as_ref()) else { return };
        let open = c.ui(ui, v);
        if c.dirty {
            ui.ctx().request_repaint_after(AUTOSAVE_AFTER);
        }
        if let Some((rel, new_tab)) = open {
            if new_tab {
                self.open_in_new_tab(&rel);
            } else {
                self.push_tab(Tab::Note(NoteState::default()));
                self.open_note(&rel, true);
            }
        }
    }

    // ------------------------------------------------------------------ command palette

    pub(super) fn palette_ui(&mut self, ctx: &egui::Context) {
        let Some(p) = self.palette.as_mut() else { return };
        let q = p.query.trim().to_lowercase();
        let items: Vec<(Cmd, &str, &str)> = COMMANDS.iter().copied().filter(|(_, name, _)| q.is_empty() || name.to_lowercase().contains(&q)).collect();
        let mut run = None;
        let mut close = false;
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) && !items.is_empty() {
                p.selected = (p.selected + 1) % items.len();
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) && !items.is_empty() {
                p.selected = (p.selected + items.len() - 1) % items.len();
            }
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                close = true;
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                run = items.get(p.selected).map(|c| c.0);
            }
        });
        egui::Window::new("命令面板")
            .collapsible(false)
            .resizable(false)
            .title_bar(false)
            .anchor(Align2::CENTER_TOP, [0.0, 80.0])
            .fixed_size([520.0, 420.0])
            .show(ctx, |ui| {
                let r = ui.add(TextEdit::singleline(&mut p.query).hint_text("輸入命令…").desired_width(f32::INFINITY));
                if p.just_opened {
                    r.request_focus();
                    p.just_opened = false;
                }
                if r.changed() {
                    p.selected = 0;
                }
                ui.separator();
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for (i, (cmd, name, keys)) in items.iter().enumerate() {
                        let resp = ui
                            .horizontal(|ui| {
                                let r = ui.selectable_label(i == p.selected, *name);
                                if !keys.is_empty() {
                                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(RichText::new(*keys).small().weak().monospace());
                                    });
                                }
                                r
                            })
                            .inner;
                        if i == p.selected {
                            resp.scroll_to_me(None);
                        }
                        if resp.clicked() {
                            run = Some(*cmd);
                        }
                    }
                });
            });
        if close || run.is_some() {
            self.palette = None;
        }
        if let Some(c) = run {
            self.run_command(c, ctx);
        }
    }

    pub(super) fn run_command(&mut self, c: Cmd, ctx: &egui::Context) {
        let has_vault = self.vault.is_some();
        if !has_vault && !matches!(c, Cmd::OpenVault | Cmd::Settings | Cmd::Help | Cmd::ToggleTheme) {
            self.set_status("請先開啟一個筆記庫");
            return;
        }
        match c {
            Cmd::NewNote => {
                let f = self.cfg.new_note_folder.clone();
                self.ensure_note_tab();
                self.new_note_in(&f);
            }
            Cmd::NewNoteTab => {
                self.push_tab(Tab::Note(NoteState::default()));
                let f = self.cfg.new_note_folder.clone();
                self.new_note_in(&f);
            }
            Cmd::QuickOpen => self.switcher = Some(Switcher::new(SwitcherPurpose::Open)),
            Cmd::Search => {
                self.cfg.show_left = true;
                self.left_tab = LeftTab::Search;
                self.focus_search = true;
            }
            Cmd::Daily => self.open_daily(),
            Cmd::InsertTemplate => {
                if self.n.cur.is_none() {
                    self.set_status("請先開啟一篇筆記，再插入範本");
                } else {
                    self.switcher = Some(Switcher::new(SwitcherPurpose::Template));
                }
            }
            Cmd::UniqueNote => self.new_unique_note(),
            Cmd::RandomNote => self.random_note(),
            Cmd::Graph => self.open_graph(),
            Cmd::NewCanvas => self.new_canvas(),
            Cmd::ToggleBookmark => {
                if let Some(rel) = self.current_file() {
                    self.toggle_bookmark(&rel);
                }
            }
            Cmd::History => self.open_history(),
            Cmd::Extract => self.start_extract(ctx),
            Cmd::ExportNote => {
                if let Some(rel) = self.n.cur.clone() {
                    self.export_html(Some(vec![rel]));
                }
            }
            Cmd::ExportVault => self.export_html(None),
            Cmd::Rename => {
                if self.n.cur.is_some() {
                    self.n.focus_title = true;
                }
            }
            Cmd::Delete => {
                if let Some(rel) = self.current_file() {
                    let is_folder = false;
                    self.dialog = Some(Dialog::ConfirmDelete { rel, is_folder });
                }
            }
            Cmd::CycleView => {
                self.cfg.view_mode = match self.cfg.view_mode {
                    ViewMode::Edit => ViewMode::Split,
                    ViewMode::Split => ViewMode::Preview,
                    ViewMode::Preview => ViewMode::Edit,
                }
            }
            Cmd::Find | Cmd::Replace => {
                if self.n.cur.is_some() {
                    if self.cfg.view_mode == ViewMode::Preview {
                        self.cfg.view_mode = ViewMode::Split;
                    }
                    let q = self.n.find.as_ref().map(|f| f.query.clone()).unwrap_or_default();
                    let r = self.n.find.as_ref().map(|f| f.replace.clone()).unwrap_or_default();
                    self.n.find = Some(FindBar { query: q, replace: r, show_replace: c == Cmd::Replace, focus: true, current: 0, scroll: true });
                }
            }
            Cmd::CloseTab => self.close_tab(self.active),
            Cmd::Back => self.go_back(),
            Cmd::Forward => self.go_forward(),
            Cmd::Rescan => {
                if let Some(v) = self.vault.as_mut() {
                    v.rescan();
                }
                self.set_status("已重新讀取");
            }
            Cmd::InsertDate => self.insert_at_cursor(ctx, &now().format("%Y-%m-%d").to_string()),
            Cmd::InsertTime => self.insert_at_cursor(ctx, &now().format("%H:%M").to_string()),
            Cmd::CopyLink => {
                if let Some(rel) = &self.n.cur {
                    ctx.copy_text(format!("[[{}]]", vault::stem_of(rel)));
                    self.set_status("已複製連結");
                }
            }
            Cmd::ToUtf8 => {
                if let (Some(v), Some(rel)) = (self.vault.as_mut(), self.n.cur.clone()) {
                    if v.get(&rel).map_or(false, |n| n.big5) {
                        // keep unsaved edits: write the buffer as UTF-8
                        let buf = self.n.buf.clone();
                        match v.convert_to_utf8(&rel).and_then(|_| v.save(&rel, &buf)) {
                            Ok(()) => {
                                self.n.dirty = false;
                                self.set_status("已轉成 UTF-8");
                            }
                            Err(e) => self.message("無法轉換", e.to_string()),
                        }
                    } else {
                        self.set_status("這篇已經是 UTF-8");
                    }
                }
            }
            Cmd::ToggleLeft => self.cfg.show_left = !self.cfg.show_left,
            Cmd::ToggleRight => self.cfg.show_right = !self.cfg.show_right,
            Cmd::FocusMode => {
                if self.cfg.show_left || self.cfg.show_right {
                    self.ux.focus_restore = Some((self.cfg.show_left, self.cfg.show_right));
                    self.cfg.show_left = false;
                    self.cfg.show_right = false;
                    self.set_status("專注模式：再按一次 Ctrl+Shift+Enter 恢復兩側欄");
                } else {
                    let (l, r) = self.ux.focus_restore.take().unwrap_or((true, true));
                    self.cfg.show_left = l;
                    self.cfg.show_right = r;
                }
            }
            Cmd::ToggleTheme => {
                let dark = ctx.global_style().visuals.dark_mode;
                self.cfg.theme = if dark { Theme::Light } else { Theme::Dark };
                apply_theme(ctx, self.cfg.theme);
            }
            Cmd::OpenVault => self.pick_vault(),
            Cmd::Settings => self.dialog = Some(Dialog::Settings),
            Cmd::Help => self.dialog = Some(Dialog::Help),
            Cmd::VatImport => self.vat_import_dialog(),
            Cmd::VatExport => {
                self.vat_export();
            }
        }
    }

    /// The note or canvas shown in the active tab.
    pub(super) fn current_file(&self) -> Option<String> {
        match self.tabs.get(self.active) {
            Some(Tab::Canvas(c)) => Some(c.rel.clone()),
            _ => self.n.cur.clone(),
        }
    }

    pub(super) fn insert_at_cursor(&mut self, ctx: &egui::Context, text: &str) {
        if self.n.cur.is_none() || self.n.read_only {
            return;
        }
        let at = cursor_byte(ctx, self.editor_id(), &self.n.buf);
        self.n.buf.insert_str(at, text);
        let ci = self.n.buf[..at + text.len()].chars().count();
        let mut st = TextEdit::load_state(ctx, self.editor_id()).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(ci))));
        TextEdit::store_state(ctx, self.editor_id(), st);
        ctx.memory_mut(|m| m.request_focus(self.editor_id()));
        self.n.dirty = true;
        self.n.last_edit = Instant::now();
    }

    // ------------------------------------------------------------------ daily notes, templates

    pub(super) fn open_daily(&mut self) {
        let fmt = vault::moment_to_chrono(&self.vs.daily_format);
        let name = now().format(&fmt).to_string();
        let name = name.replace(['\\', ':', '*', '?', '"', '<', '>', '|'], "-");
        let (folder, stem) = match name.rfind('/') {
            Some(i) => (vault::join_folder(&self.vs.daily_folder, &name[..i]), name[i + 1..].to_string()),
            None => (self.vs.daily_folder.trim_matches('/').to_string(), name.clone()),
        };
        let rel = if folder.is_empty() { format!("{stem}.md") } else { format!("{folder}/{stem}.md") };
        self.ensure_note_tab();
        let exists = self.vault.as_ref().map_or(false, |v| v.contains(&rel));
        if exists {
            self.open_note(&rel, true);
            return;
        }
        let content = self.template_text(&self.vs.daily_template.clone(), &stem).unwrap_or_default();
        let Some(v) = self.vault.as_mut() else { return };
        match v.create_note(&folder, &stem, &content) {
            Ok(r) => {
                self.open_note(&r, true);
                self.set_status("已建立今天的每日筆記");
            }
            Err(e) => self.message("無法建立每日筆記", e.to_string()),
        }
    }

    /// Notes inside the templates folder.
    pub(super) fn template_list(&self) -> Vec<String> {
        let Some(v) = &self.vault else { return Vec::new() };
        let f = self.vs.templates_folder.trim_matches('/').to_lowercase();
        v.notes.values().filter(|n| !f.is_empty() && vault::key(&n.rel).starts_with(&format!("{f}/"))).map(|n| n.rel.clone()).collect()
    }

    fn template_text(&self, tpl: &str, title: &str) -> Option<String> {
        if tpl.trim().is_empty() {
            return None;
        }
        let v = self.vault.as_ref()?;
        let rel = v.resolve_wiki(tpl, None).or_else(|| v.get(tpl).map(|n| n.rel.clone()))?;
        let text = v.get(&rel)?.content.clone();
        Some(vault::fill_template(&text, title, now()))
    }

    pub(super) fn insert_template(&mut self, ctx: &egui::Context, rel: &str) {
        let title = self.n.cur.as_deref().map(vault::stem_of).unwrap_or_default();
        let Some(text) = self.template_text(rel, &title) else { return };
        if self.n.buf.trim().is_empty() {
            self.n.buf = text;
            self.n.dirty = true;
            self.n.last_edit = Instant::now();
        } else {
            self.insert_at_cursor(ctx, &text);
        }
    }

    pub(super) fn new_unique_note(&mut self) {
        let name = now().format("%Y%m%d%H%M").to_string();
        let folder = self.cfg.new_note_folder.clone();
        self.ensure_note_tab();
        let Some(v) = self.vault.as_mut() else { return };
        match v.create_note(&folder, &name, "") {
            Ok(r) => self.open_note(&r, true),
            Err(e) => self.message("無法建立筆記", e.to_string()),
        }
    }

    pub(super) fn random_note(&mut self) {
        let Some(v) = &self.vault else { return };
        let n = v.note_count();
        if n == 0 {
            return;
        }
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as usize).unwrap_or(0);
        let rel = v.notes.values().nth(seed % n).map(|x| x.rel.clone());
        if let Some(rel) = rel {
            self.ensure_note_tab();
            self.open_note(&rel, true);
        }
    }

    // ------------------------------------------------------------------ bookmarks

    pub(super) fn toggle_bookmark(&mut self, rel: &str) {
        if let Some(i) = self.vs.bookmarks.iter().position(|b| b == rel) {
            self.vs.bookmarks.remove(i);
            self.set_status("已移除書籤");
        } else {
            self.vs.bookmarks.push(rel.to_string());
            self.set_status("已加入書籤");
        }
        self.save_vault_settings();
    }

    pub(super) fn save_vault_settings(&mut self) {
        if let Some(v) = &self.vault {
            if let Err(e) = self.vs.save(&v.root) {
                self.set_status(format!("無法儲存筆記庫設定：{e}"));
            }
        }
    }

    /// Keep bookmarks pointing at a file after it moved; drop them when it is deleted.
    pub(super) fn bookmarks_moved(&mut self, old: &str, new: Option<&str>) {
        let mut changed = false;
        let old_dir = format!("{old}/");
        for b in self.vs.bookmarks.iter_mut() {
            if b == old {
                if let Some(n) = new {
                    *b = n.to_string();
                }
                changed = true;
            } else if let (Some(n), Some(rest)) = (new, b.strip_prefix(&old_dir)) {
                *b = format!("{n}/{rest}");
                changed = true;
            }
        }
        if new.is_none() {
            let before = self.vs.bookmarks.len();
            self.vs.bookmarks.retain(|b| b != old && !b.starts_with(&old_dir));
            changed |= before != self.vs.bookmarks.len();
        }
        if changed {
            self.save_vault_settings();
        }
    }

    pub(super) fn bookmarks_tab(&mut self, ui: &mut Ui) {
        if self.vs.bookmarks.is_empty() {
            ui.label(RichText::new("還沒有書籤。按筆記標題旁的 ☆，或 Ctrl+D 加入。").weak());
            return;
        }
        let mut open = None;
        let mut remove = None;
        ScrollArea::vertical().id_salt("bookmarks").auto_shrink([false, false]).show(ui, |ui| {
            for b in &self.vs.bookmarks {
                let exists = self.vault.as_ref().map_or(false, |v| v.contains(b) || v.canvases.contains(b));
                ui.horizontal(|ui| {
                    let icon = if b.ends_with(".canvas") { "🎨" } else { "★" };
                    let mut t = RichText::new(format!("{icon} {}", vault::stem_of(b).trim_end_matches(".canvas")));
                    if !exists {
                        t = t.weak().strikethrough();
                    }
                    let r = ui.selectable_label(self.current_file().as_deref() == Some(b.as_str()), t);
                    if r.clicked() && exists {
                        open = Some(b.clone());
                    }
                    r.context_menu(|ui| {
                        if ui.button("移除書籤").clicked() {
                            remove = Some(b.clone());
                        }
                    });
                });
            }
        });
        if let Some(b) = remove {
            self.toggle_bookmark(&b);
        }
        if let Some(b) = open {
            if b.ends_with(".canvas") {
                self.open_canvas(&b);
            } else {
                self.ensure_note_tab();
                self.open_note(&b, true);
            }
        }
    }

    // ------------------------------------------------------------------ history, extract, export

    pub(super) fn open_history(&mut self) {
        let Some(rel) = self.n.cur.clone() else {
            self.set_status("請先開啟一篇筆記");
            return;
        };
        let Some(v) = &self.vault else { return };
        let list = v.snapshots(&rel);
        if list.is_empty() {
            self.message("檔案還原", "這篇筆記還沒有較舊的版本。每次存檔時，若距離上一個版本超過 5 分鐘，就會保留一份舊版本（每篇最多 30 份）。");
            return;
        }
        let preview = std::fs::read_to_string(&list[0].1).unwrap_or_default();
        self.dialog = Some(Dialog::History { rel, list, sel: 0, preview });
    }

    pub(super) fn start_extract(&mut self, ctx: &egui::Context) {
        if self.n.cur.is_none() || self.n.read_only {
            return;
        }
        let range = TextEdit::load_state(ctx, self.editor_id()).and_then(|s| s.cursor.char_range());
        let Some(r) = range else {
            self.set_status("請先在編輯器裡選取要移出的文字");
            return;
        };
        let (a, b) = (r.primary.index.0.min(r.secondary.index.0), r.primary.index.0.max(r.secondary.index.0));
        if a == b {
            self.set_status("請先在編輯器裡選取要移出的文字");
            return;
        }
        let to_b = |ci: usize| self.n.buf.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(self.n.buf.len());
        let (sb, eb) = (to_b(a), to_b(b));
        let text = self.n.buf[sb..eb].to_string();
        let first: String = text.lines().next().unwrap_or("").trim_start_matches('#').trim().chars().take(40).collect();
        let name: String = first.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '[' | ']' | '#' | '^')).collect();
        self.dialog = Some(Dialog::Extract { name: if name.trim().is_empty() { "新筆記".into() } else { name.trim().to_string() }, start: sb, end: eb, text });
    }

    pub(super) fn finish_extract(&mut self, name: &str, start: usize, end: usize, expected: &str) {
        // the note may have changed while the dialog was open: find the text again
        let nearest = (!expected.is_empty())
            .then(|| self.n.buf.match_indices(expected).map(|(p, _)| p).min_by_key(|p| p.abs_diff(start)))
            .flatten();
        let (start, end) = if self.n.buf.get(start..end) == Some(expected) {
            (start, end)
        } else if let Some(p) = nearest {
            // the note changed meanwhile: use the copy closest to where it was
            (p, p + expected.len())
        } else {
            self.set_status("選取的文字已經改變，沒有移動任何內容");
            return;
        };
        let text = expected.to_string();
        let folder = self.n.cur.as_deref().map(|c| vault::parent_of(c).to_string()).unwrap_or_default();
        let Some(v) = self.vault.as_mut() else { return };
        match v.create_note(&folder, name, &text) {
            Ok(rel) => {
                let link = format!("[[{}]]", vault::stem_of(&rel));
                self.n.buf.replace_range(start..end, &link);
                self.n.dirty = true;
                self.n.last_edit = Instant::now();
                self.set_status(format!("已移到新筆記「{}」", vault::stem_of(&rel)));
            }
            Err(e) => self.message("無法建立筆記", e.to_string()),
        }
    }

    pub(super) fn export_html(&mut self, only: Option<Vec<String>>) {
        if !self.save_current() {
            return;
        }
        let Some(dest) = rfd::FileDialog::new().set_title("選擇匯出的資料夾（筆記庫以外）").pick_folder() else { return };
        let Some(v) = &self.vault else { return };
        match crate::export::export(v, &dest, only.as_deref()) {
            Ok(n) => {
                self.message("匯出完成", format!("已匯出 {n} 篇到：\n{}\n\n用瀏覽器打開 index.html 就能閱讀；要 PDF 的話用瀏覽器「列印」→「另存為 PDF」。", dest.display()));
            }
            Err(e) => self.message("匯出失敗", e.to_string()),
        }
    }

    // ------------------------------------------------------------------ find & replace

    /// Draw the find bar; returns the matches for highlighting.
    pub(super) fn find_bar(&mut self, ui: &mut Ui) -> Vec<(usize, usize)> {
        let Some(f) = self.n.find.as_mut() else { return Vec::new() };
        let matches = find_matches(&self.n.buf, &f.query);
        let mut close = false;
        let mut replace_one = false;
        let mut replace_all = false;
        ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut f.query).hint_text("尋找…").desired_width(200.0));
            if f.focus {
                r.request_focus();
                f.focus = false;
            }
            if r.changed() {
                f.current = 0;
                f.scroll = true;
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let shift = ui.input(|i| i.modifiers.shift);
            if (enter && !shift) || ui.small_button("↓").on_hover_text("下一個（Enter）").clicked() {
                if !matches.is_empty() {
                    f.current = (f.current + 1) % matches.len();
                    f.scroll = true;
                }
                if enter {
                    r.request_focus();
                }
            }
            if (enter && shift) || ui.small_button("↑").on_hover_text("上一個（Shift+Enter）").clicked() {
                if !matches.is_empty() {
                    f.current = (f.current + matches.len() - 1) % matches.len();
                    f.scroll = true;
                }
                if enter {
                    r.request_focus();
                }
            }
            let shown = if matches.is_empty() { 0 } else { f.current.min(matches.len() - 1) + 1 };
            ui.label(RichText::new(format!("{shown}／{}", matches.len())).small().weak());
            if ui.small_button("取代…").clicked() {
                f.show_replace = !f.show_replace;
            }
            if ui.small_button("✕").on_hover_text("關閉（Esc）").clicked() || (r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape))) {
                close = true;
            }
        });
        if f.show_replace {
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut f.replace).hint_text("取代為…").desired_width(200.0));
                if ui.add_enabled(!matches.is_empty() && !self.n.read_only, egui::Button::new("取代")).clicked() {
                    replace_one = true;
                }
                if ui.add_enabled(!matches.is_empty() && !self.n.read_only, egui::Button::new("全部取代")).clicked() {
                    replace_all = true;
                }
            });
        }
        let f = self.n.find.as_mut().unwrap();
        if replace_one && !matches.is_empty() {
            let (s, e) = matches[f.current.min(matches.len() - 1)];
            self.n.buf.replace_range(s..e, &f.replace.clone());
            self.n.dirty = true;
            self.n.last_edit = Instant::now();
        }
        if replace_all && !matches.is_empty() {
            let rep = f.replace.clone();
            for (s, e) in matches.iter().rev() {
                self.n.buf.replace_range(*s..*e, &rep);
            }
            self.n.dirty = true;
            self.n.last_edit = Instant::now();
            let n = matches.len();
            self.set_status(format!("已取代 {n} 處"));
        }
        if close {
            let cur = self.n.find.as_ref().map(|f| f.current).unwrap_or(0);
            if let Some((s, _)) = matches.get(cur) {
                self.n.jump_to = Some(*s);
            }
            self.n.find = None;
            return Vec::new();
        }
        if replace_one || replace_all {
            let q = self.n.find.as_ref().map(|f| f.query.clone()).unwrap_or_default();
            return find_matches(&self.n.buf, &q);
        }
        matches
    }

    // ------------------------------------------------------------------ properties & hover preview

    pub(super) fn properties_ui(ui: &mut Ui, text: &str) {
        let Some(fm) = markdown::frontmatter(text) else { return };
        if fm.props.is_empty() {
            return;
        }
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("屬性").small().weak());
            egui::Grid::new("props").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                for (k, v) in &fm.props {
                    ui.label(RichText::new(k).strong());
                    match v {
                        markdown::PropValue::List(items) => {
                            ui.horizontal_wrapped(|ui| {
                                for it in items {
                                    egui::Frame::new()
                                        .fill(ui.visuals().faint_bg_color)
                                        .corner_radius(8.0)
                                        .inner_margin(egui::Margin::symmetric(6, 1))
                                        .show(ui, |ui| ui.label(it));
                                }
                            });
                        }
                        markdown::PropValue::Text(t) => {
                            ui.label(t);
                        }
                    }
                    ui.end_row();
                }
            });
        });
        ui.add_space(6.0);
    }

    /// Show a note's beginning in a tooltip while Ctrl is held over a link.
    /// Free what is no longer on screen: editor undo histories of closed notes
    /// and decoded images (with their GPU textures) that no open view shows.
    pub(super) fn housekeeping(&mut self, ctx: &egui::Context) {
        if !self.ux.retired_editors.is_empty() {
            let live: Vec<Id> = std::iter::once(self.editor_id())
                .chain(self.tabs.iter().filter_map(|t| match t {
                    Tab::Note(st) => st.cur.as_ref().map(|c| Id::unique(("sumi-editor", c.as_str(), st.edit_gen))),
                    _ => None,
                }))
                .collect();
            let ids = std::mem::take(&mut self.ux.retired_editors);
            ctx.data_mut(|d| {
                for id in ids.into_iter().filter(|id| !live.contains(id)) {
                    d.remove::<egui::text_edit::TextEditState>(id);
                    d.remove_temp::<egui::text_edit::TextEditState>(id);
                }
            });
        }
        // every few seconds
        let due = self.ux.last_image_sweep.map_or(true, |t| t.elapsed() > Duration::from_secs(5));
        if !due {
            return;
        }
        self.ux.last_image_sweep = Some(Instant::now());
        // Read-only code blocks in the preview are text fields too, and egui keeps
        // their state forever. Past a limit, drop them all but keep our own editors'.
        let busy = self.dialog.is_some() || self.switcher.is_some() || self.palette.is_some();
        let count = ctx.memory(|m| m.data.count::<egui::text_edit::TextEditState>());
        // never in the middle of typing: the focused field (and an open IME composition) must keep its state
        let focused = ctx.memory(|m| m.focused());
        let composing = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_))));
        if count > 150 && !busy && !composing {
            let mut keep: Vec<Id> = vec![self.editor_id(), title_id()];
            keep.extend(focused);
            for t in &self.tabs {
                if let Tab::Note(st) = t {
                    if let Some(c) = &st.cur {
                        keep.push(Id::unique(("sumi-editor", c.as_str(), st.edit_gen)));
                    }
                }
            }
            let saved: Vec<(Id, egui::text_edit::TextEditState)> = keep.iter().filter_map(|id| TextEdit::load_state(ctx, *id).map(|s| (*id, s))).collect();
            ctx.data_mut(|d| {
                d.remove_by_type::<egui::text_edit::TextEditState>();
                // small flags (e.g. the code blocks' "copied" marks) pile up the same way
                if d.count::<bool>() > 150 {
                    d.remove_by_type::<bool>();
                }
            });
            for (id, st) in saved {
                TextEdit::store_state(ctx, id, st);
            }
        }
        let mut wanted: std::collections::HashSet<String> = self.n.preview_images.iter().cloned().collect();
        for t in &self.tabs {
            if let Tab::Note(st) = t {
                wanted.extend(st.preview_images.iter().cloned());
            }
        }
        // images the loaders know about right now
        let mut known: std::collections::HashSet<String> = std::mem::take(&mut self.ux.images_seen);
        known.extend(wanted.iter().cloned());
        let hover_open = self.ux.hover_for.is_some() && ctx.input(|i| i.modifiers.command);
        for uri in known.iter() {
            if !wanted.contains(uri) && !hover_open {
                ctx.forget_image(uri);
            }
        }
        known.retain(|u| wanted.contains(u) || hover_open);
        self.ux.images_seen = known;
    }

    pub(super) fn hover_preview(&mut self, resp: &egui::Response, rel: &str) {
        if !resp.hovered() || !resp.ctx.input(|i| i.modifiers.command) {
            return;
        }
        let Some(text) = self.vault.as_ref().and_then(|v| v.get(rel)).map(|n| {
            let start = markdown::frontmatter(&n.content).map(|f| f.end).unwrap_or(0);
            n.content[start..].lines().take(30).collect::<Vec<_>>().join("\n")
        }) else {
            return;
        };
        if self.ux.hover_for.as_deref() != Some(rel) {
            // a new note under the pointer: start a fresh cache instead of growing one forever
            self.hover_cache = CommonMarkCache::default();
            self.ux.hover_for = Some(rel.to_string());
        }
        let cache = &mut self.hover_cache;
        resp.clone().on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            ui.label(RichText::new(vault::stem_of(rel)).strong());
            ui.separator();
            CommonMarkViewer::new().show(ui, cache, &text);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_is_case_insensitive_and_unicode_safe() {
        let t = "Abc 中文 aBC İx abc";
        let m = find_matches(t, "abc");
        assert_eq!(m.len(), 3);
        for (s, e) in &m {
            assert!(t.is_char_boundary(*s) && t.is_char_boundary(*e));
            assert_eq!(t[*s..*e].to_lowercase(), "abc");
        }
        assert_eq!(find_matches(t, "中文").len(), 1);
        assert!(find_matches(t, "").is_empty());
        let m = find_matches("İİ", "i");
        for (s, e) in &m {
            assert!("İİ".is_char_boundary(*s) && "İİ".is_char_boundary(*e));
        }
    }

    #[test]
    fn command_names_unique() {
        let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.1).collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(n, names.len());
    }
}
