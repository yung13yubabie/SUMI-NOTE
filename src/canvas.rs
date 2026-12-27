//! Canvas: a whiteboard of cards and arrows, stored in the open JSON Canvas
//! format (`.canvas`) that Obsidian also uses, so files open in both apps.

use crate::vault::{self, Vault};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use serde_json::{json, Map, Value};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    File,
    Link,
    Group,
    /// A type we do not know (a plugin's, or a newer format): kept as it is.
    Other,
}

pub struct CNode {
    pub id: String,
    pub kind: Kind,
    pub rect: Rect, // world coordinates
    pub text: String,
    pub file: String,
    pub url: String,
    pub label: String,
    pub color: String,
    /// Every field of the original JSON object, so unknown ones survive a save.
    raw: Map<String, Value>,
}

pub struct CEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub from_side: String,
    pub to_side: String,
    pub label: String,
    raw: Map<String, Value>,
}

enum Drag {
    Pan,
    Move(usize),
    Resize(usize),
    Connect(usize),
}

pub struct CanvasState {
    pub rel: String,
    pub nodes: Vec<CNode>,
    pub edges: Vec<CEdge>,
    root: Map<String, Value>,
    pan: Vec2,
    zoom: f32,
    selected: Option<usize>,
    editing: Option<usize>,
    drag: Option<Drag>,
    pub dirty: bool,
    pub last_edit: Instant,
    md_cache: CommonMarkCache,
    fitted: bool,
    pub error: Option<String>,
}

fn num(v: &Map<String, Value>, k: &str) -> f32 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32
}

fn s(v: &Map<String, Value>, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// Colours "1".."6" in the canvas format, or "#rrggbb".
pub fn color_of(c: &str) -> Option<Color32> {
    Some(match c {
        "1" => Color32::from_rgb(0xE9, 0x31, 0x47),
        "2" => Color32::from_rgb(0xEC, 0x75, 0x00),
        "3" => Color32::from_rgb(0xE0, 0xAC, 0x00),
        "4" => Color32::from_rgb(0x08, 0xB9, 0x4E),
        "5" => Color32::from_rgb(0x08, 0x6D, 0xDD),
        "6" => Color32::from_rgb(0x78, 0x52, 0xEE),
        h if h.starts_with('#') && h.len() == 7 => {
            let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
            Color32::from_rgb(p(1)?, p(3)?, p(5)?)
        }
        _ => return None,
    })
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) as u64;
    format!("{:016x}", t ^ N.fetch_add(0x9E37_79B9, Ordering::Relaxed).rotate_left(17))
}

impl CanvasState {
    pub fn load(v: &Vault, rel: &str) -> CanvasState {
        let mut st = CanvasState {
            rel: rel.to_string(),
            nodes: Vec::new(),
            edges: Vec::new(),
            root: Map::new(),
            pan: Vec2::ZERO,
            zoom: 1.0,
            selected: None,
            editing: None,
            drag: None,
            dirty: false,
            last_edit: Instant::now(),
            md_cache: CommonMarkCache::default(),
            fitted: false,
            error: None,
        };
        let text = match std::fs::read(v.abs(rel)) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(t) => t,
                Err(_) => {
                    st.error = Some("這個 Canvas 檔不是 UTF-8 編碼，為避免損壞內容，不會存檔。".into());
                    return st;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                st.error = Some(format!("無法讀取這個 Canvas 檔：{e}。為避免覆蓋它，不會存檔。"));
                return st;
            }
        };
        let root: Value = if text.trim().is_empty() {
            json!({ "nodes": [], "edges": [] })
        } else {
            match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => {
                    st.error = Some(format!("無法讀取這個 Canvas 檔：{e}。為避免損壞內容，不會存檔。"));
                    return st;
                }
            }
        };
        let Value::Object(mut root) = root else {
            st.error = Some("這不是 Canvas 檔".into());
            return st;
        };
        if let Some(Value::Array(nodes)) = root.remove("nodes") {
            for n in nodes {
                let Value::Object(m) = n else { continue };
                let kind = match s(&m, "type").as_str() {
                    "file" => Kind::File,
                    "link" => Kind::Link,
                    "group" => Kind::Group,
                    "text" | "" => Kind::Text,
                    _ => Kind::Other,
                };
                let (x, y, w, h) = (num(&m, "x"), num(&m, "y"), num(&m, "width").max(40.0), num(&m, "height").max(30.0));
                st.nodes.push(CNode {
                    id: s(&m, "id"),
                    kind,
                    rect: Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h)),
                    text: s(&m, "text"),
                    file: s(&m, "file"),
                    url: s(&m, "url"),
                    label: s(&m, "label"),
                    color: s(&m, "color"),
                    raw: m,
                });
            }
        }
        if let Some(Value::Array(edges)) = root.remove("edges") {
            for e in edges {
                let Value::Object(m) = e else { continue };
                st.edges.push(CEdge {
                    id: s(&m, "id"),
                    from: s(&m, "fromNode"),
                    to: s(&m, "toNode"),
                    from_side: s(&m, "fromSide"),
                    to_side: s(&m, "toSide"),
                    label: s(&m, "label"),
                    raw: m,
                });
            }
        }
        // groups are drawn first so cards sit on top of them
        st.nodes.sort_by_key(|n| n.kind != Kind::Group);
        st.root = root;
        st
    }

    /// Files were renamed or moved: update file cards (does not mark the canvas dirty;
    /// the file on disk was already updated by the vault).
    pub fn remap_files(&mut self, map: &dyn Fn(&str) -> String) {
        for n in self.nodes.iter_mut() {
            if n.kind == Kind::File {
                let new = map(&n.file);
                if new != n.file {
                    n.file = new;
                }
            }
        }
    }

    pub fn to_json(&self) -> String {
        let mut root = self.root.clone();
        let nodes: Vec<Value> = self
            .nodes
            .iter()
            .map(|n| {
                let mut m = n.raw.clone();
                m.insert("id".into(), json!(n.id));
                let t = match n.kind {
                    Kind::Text => Some("text"),
                    Kind::File => Some("file"),
                    Kind::Link => Some("link"),
                    Kind::Group => Some("group"),
                    Kind::Other => None, // keep the original "type"
                };
                if let Some(t) = t {
                    m.insert("type".into(), json!(t));
                }
                m.insert("x".into(), json!(n.rect.min.x.round() as i64));
                m.insert("y".into(), json!(n.rect.min.y.round() as i64));
                m.insert("width".into(), json!(n.rect.width().round() as i64));
                m.insert("height".into(), json!(n.rect.height().round() as i64));
                match n.kind {
                    Kind::Text => {
                        m.insert("text".into(), json!(n.text));
                    }
                    Kind::File => {
                        m.insert("file".into(), json!(n.file));
                    }
                    Kind::Link => {
                        m.insert("url".into(), json!(n.url));
                    }
                    Kind::Group => {
                        if !n.label.is_empty() {
                            m.insert("label".into(), json!(n.label));
                        }
                    }
                    Kind::Other => {}
                }
                if n.color.is_empty() {
                    m.remove("color");
                } else {
                    m.insert("color".into(), json!(n.color));
                }
                Value::Object(m)
            })
            .collect();
        let edges: Vec<Value> = self
            .edges
            .iter()
            .map(|e| {
                let mut m = e.raw.clone();
                m.insert("id".into(), json!(e.id));
                m.insert("fromNode".into(), json!(e.from));
                m.insert("toNode".into(), json!(e.to));
                if !e.from_side.is_empty() {
                    m.insert("fromSide".into(), json!(e.from_side));
                }
                if !e.to_side.is_empty() {
                    m.insert("toSide".into(), json!(e.to_side));
                }
                if !e.label.is_empty() {
                    m.insert("label".into(), json!(e.label));
                }
                Value::Object(m)
            })
            .collect();
        root.insert("nodes".into(), Value::Array(nodes));
        root.insert("edges".into(), Value::Array(edges));
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
    }

    pub fn save(&mut self, v: &Vault) -> std::io::Result<()> {
        if self.error.is_some() {
            return Ok(());
        }
        vault::atomic_write(&v.abs(&self.rel), self.to_json().as_bytes())?;
        self.dirty = false;
        Ok(())
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    pub fn add_text(&mut self, at: Option<Pos2>) {
        let p = at.unwrap_or(Pos2::new(-self.pan.x - 130.0, -self.pan.y - 60.0));
        self.nodes.push(CNode {
            id: new_id(),
            kind: Kind::Text,
            rect: Rect::from_min_size(p, Vec2::new(260.0, 120.0)),
            text: String::new(),
            file: String::new(),
            url: String::new(),
            label: String::new(),
            color: String::new(),
            raw: Map::new(),
        });
        self.selected = Some(self.nodes.len() - 1);
        self.editing = self.selected;
        self.touch();
    }

    pub fn add_file(&mut self, rel: &str) {
        let p = Pos2::new(-self.pan.x - 200.0, -self.pan.y - 150.0);
        self.nodes.push(CNode {
            id: new_id(),
            kind: Kind::File,
            rect: Rect::from_min_size(p, Vec2::new(400.0, 300.0)),
            text: String::new(),
            file: rel.to_string(),
            url: String::new(),
            label: String::new(),
            color: String::new(),
            raw: Map::new(),
        });
        self.selected = Some(self.nodes.len() - 1);
        self.touch();
    }

    pub fn add_group(&mut self) {
        let p = Pos2::new(-self.pan.x - 300.0, -self.pan.y - 200.0);
        self.nodes.insert(
            0,
            CNode {
                id: new_id(),
                kind: Kind::Group,
                rect: Rect::from_min_size(p, Vec2::new(600.0, 400.0)),
                text: String::new(),
                file: String::new(),
                url: String::new(),
                label: "群組".into(),
                color: String::new(),
                raw: Map::new(),
            },
        );
        self.selected = Some(0);
        self.editing = None;
        self.touch();
    }

    pub fn delete_selected(&mut self) {
        if let Some(i) = self.selected.take() {
            if i < self.nodes.len() {
                let id = self.nodes.remove(i).id;
                self.edges.retain(|e| e.from != id && e.to != id);
                self.editing = None;
                self.touch();
            }
        }
    }

    pub fn set_color(&mut self, c: &str) {
        if let Some(i) = self.selected {
            if let Some(n) = self.nodes.get_mut(i) {
                n.color = c.to_string();
                self.touch();
            }
        }
    }

    pub fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    pub fn editing(&self) -> bool {
        self.editing.is_some()
    }

    fn fit(&mut self, rect: Rect) {
        if self.nodes.is_empty() {
            self.pan = Vec2::ZERO;
            self.zoom = 1.0;
            self.fitted = true;
            return;
        }
        let mut b = self.nodes[0].rect;
        for n in &self.nodes {
            b = b.union(n.rect);
        }
        self.zoom = ((rect.width() - 80.0) / b.width()).min((rect.height() - 80.0) / b.height()).clamp(0.1, 1.0);
        self.pan = -b.center().to_vec2();
        self.fitted = true;
    }

    /// Draw and handle input. Returns a note to open (rel, in new tab).
    pub fn ui(&mut self, ui: &mut Ui, v: &Vault) -> Option<(String, bool)> {
        let size = ui.available_size();
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        if !self.fitted {
            self.fit(rect);
        }
        let painter = ui.painter_at(rect);
        let vis = ui.visuals().clone();
        painter.rect_filled(rect, 0.0, vis.extreme_bg_color);
        // dotted grid
        let step = 40.0 * self.zoom;
        if step > 8.0 {
            let origin = rect.center() + self.pan * self.zoom;
            let mut x = origin.x - ((origin.x - rect.left()) / step).floor() * step;
            while x < rect.right() {
                let mut y = origin.y - ((origin.y - rect.top()) / step).floor() * step;
                while y < rect.bottom() {
                    painter.circle_filled(Pos2::new(x, y), 1.0, vis.weak_text_color().gamma_multiply(0.25));
                    y += step;
                }
                x += step;
            }
        }
        let zoom = self.zoom;
        let pan = self.pan;
        let to_screen = move |p: Pos2| rect.center() + (p.to_vec2() + pan) * zoom;
        let to_world = move |s: Pos2| ((s - rect.center()) / zoom - pan).to_pos2();
        let srect = |r: Rect| Rect::from_min_max(to_screen(r.min), to_screen(r.max));

        // wheel: zoom around pointer
        if resp.hovered() && self.editing.is_none() {
            let (scroll, zd) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            let factor = zd * (scroll.y / 400.0).exp();
            if (factor - 1.0).abs() > 0.001 {
                if let Some(mp) = ui.input(|i| i.pointer.hover_pos()) {
                    let before = to_world(mp);
                    self.zoom = (self.zoom * factor).clamp(0.1, 4.0);
                    let after = ((mp - rect.center()) / self.zoom - self.pan).to_pos2();
                    self.pan += after - before;
                }
            }
        }

        let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
        // topmost node under the pointer (groups only by their title bar or when nothing else)
        let hit = |nodes: &Vec<CNode>, p: Pos2| -> Option<usize> {
            let w = to_world(p);
            let mut found = None;
            for (i, n) in nodes.iter().enumerate() {
                if n.rect.contains(w) {
                    found = Some(i);
                }
            }
            found
        };
        let hovered = pointer.and_then(|p| hit(&self.nodes, p));
        let handle_size = 10.0;
        let resize_hit = |n: &CNode, p: Pos2| -> bool {
            let r = srect(n.rect);
            Rect::from_center_size(r.right_bottom(), Vec2::splat(handle_size * 1.6)).contains(p)
        };
        let connect_hit = |n: &CNode, p: Pos2| -> bool {
            let r = srect(n.rect);
            p.distance(Pos2::new(r.right() + 10.0, r.center().y)) < 9.0
        };

        // --- input
        if resp.drag_started() {
            let p = ui.input(|i| i.pointer.press_origin()).unwrap_or_default();
            self.drag = Some(Drag::Pan);
            if let Some(sel) = self.selected {
                if sel < self.nodes.len() && resize_hit(&self.nodes[sel], p) {
                    self.drag = Some(Drag::Resize(sel));
                } else if sel < self.nodes.len() && connect_hit(&self.nodes[sel], p) {
                    self.drag = Some(Drag::Connect(sel));
                }
            }
            if matches!(self.drag, Some(Drag::Pan)) {
                if let Some(i) = hit(&self.nodes, p) {
                    if self.editing != Some(i) {
                        self.selected = Some(i);
                        self.drag = Some(Drag::Move(i));
                    }
                }
            }
        }
        if resp.dragged() {
            let d = resp.drag_delta() / self.zoom;
            let n_nodes = self.nodes.len();
            if matches!(self.drag, Some(Drag::Move(i) | Drag::Resize(i) | Drag::Connect(i)) if i >= n_nodes) {
                self.drag = None;
            }
            match self.drag {
                Some(Drag::Pan) => self.pan += d,
                Some(Drag::Move(i)) => {
                    if self.nodes[i].kind == Kind::Group {
                        // a group drags the cards inside it
                        let g = self.nodes[i].rect;
                        for (j, n) in self.nodes.iter_mut().enumerate() {
                            if j != i && g.contains_rect(n.rect) {
                                n.rect = n.rect.translate(d);
                            }
                        }
                    }
                    self.nodes[i].rect = self.nodes[i].rect.translate(d);
                    self.touch();
                }
                Some(Drag::Resize(i)) => {
                    let r = &mut self.nodes[i].rect;
                    r.max += d;
                    r.max.x = r.max.x.max(r.min.x + 60.0);
                    r.max.y = r.max.y.max(r.min.y + 40.0);
                    self.touch();
                }
                _ => {}
            }
        }
        if resp.drag_stopped() {
            if let Some(Drag::Connect(from)) = self.drag {
                if let Some(to) = pointer.and_then(|p| hit(&self.nodes, p)) {
                    if to != from && from < self.nodes.len() {
                        let (a, b) = (self.nodes[from].id.clone(), self.nodes[to].id.clone());
                        let (fs, ts) = sides(self.nodes[from].rect, self.nodes[to].rect);
                        self.edges.push(CEdge { id: new_id(), from: a, to: b, from_side: fs.into(), to_side: ts.into(), label: String::new(), raw: Map::new() });
                        self.touch();
                    }
                }
            }
            self.drag = None;
        }
        let mut open: Option<(String, bool)> = None;
        if resp.clicked() {
            self.selected = hovered;
            if self.editing.is_some() && self.editing != hovered {
                self.editing = None;
            }
        }
        if resp.double_clicked() {
            match hovered {
                None => {
                    let w = to_world(pointer.unwrap_or(rect.center()));
                    self.add_text(Some(w - Vec2::new(130.0, 60.0)));
                }
                Some(i) => match self.nodes[i].kind {
                    Kind::Text | Kind::Group => {
                        self.editing = Some(i);
                        self.selected = Some(i);
                    }
                    Kind::File => {
                        if let Some(r) = v.resolve_wiki(&self.nodes[i].file, None).or_else(|| v.get(&self.nodes[i].file).map(|n| n.rel.clone())) {
                            open = Some((r, ui.input(|i| i.modifiers.command)));
                        }
                    }
                    Kind::Link => {
                        let url = self.nodes[i].url.clone();
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                    Kind::Other => {}
                },
            }
        }
        // keys
        if self.editing.is_none() && ui.memory(|m| m.focused().is_none()) {
            if ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
                self.delete_selected();
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.editing = None;
        }

        // --- edges
        let index_of = |id: &str| self.nodes.iter().position(|n| n.id == id);
        let edge_col = vis.text_color().gamma_multiply(0.6);
        for e in &self.edges {
            let (Some(a), Some(b)) = (index_of(&e.from), index_of(&e.to)) else { continue };
            let ra = srect(self.nodes[a].rect);
            let rb = srect(self.nodes[b].rect);
            let pa = side_point(ra, &e.from_side, rb.center());
            let pb = side_point(rb, &e.to_side, ra.center());
            let col = color_of(e.raw.get("color").and_then(|c| c.as_str()).unwrap_or("")).unwrap_or(edge_col);
            painter.line_segment([pa, pb], Stroke::new(2.0, col));
            // arrow head at the target
            let dir = (pb - pa).normalized();
            let n = Vec2::new(-dir.y, dir.x);
            let back = pb - dir * 10.0;
            painter.add(egui::Shape::convex_polygon(vec![pb, back + n * 5.0, back - n * 5.0], col, Stroke::NONE));
            if !e.label.is_empty() {
                let mid = pa + (pb - pa) / 2.0;
                let g = painter.layout_no_wrap(e.label.clone(), egui::FontId::proportional(12.0 * zoom.max(0.6)), vis.text_color());
                let r = Rect::from_center_size(mid, g.size() + Vec2::splat(6.0));
                painter.rect_filled(r, 3.0, vis.extreme_bg_color);
                painter.galley(r.min + Vec2::splat(3.0), g, vis.text_color());
            }
        }
        if let (Some(Drag::Connect(from)), Some(p)) = (&self.drag, ui.input(|i| i.pointer.hover_pos())) {
            let Some(node) = self.nodes.get(*from) else { return open };
            let r = srect(node.rect);
            painter.line_segment([Pos2::new(r.right(), r.center().y), p], Stroke::new(2.0, vis.hyperlink_color));
        }

        // --- nodes
        let mut text_change: Option<(usize, String)> = None;
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            let r = srect(n.rect);
            if !rect.intersects(r) {
                continue;
            }
            let accent = color_of(&n.color).unwrap_or(vis.weak_text_color());
            let selected = self.selected == Some(i);
            let stroke = Stroke::new(if selected { 2.5 } else { 1.5 }, if selected { vis.hyperlink_color } else { accent });
            match n.kind {
                Kind::Group => {
                    painter.rect_filled(r, 8.0, accent.gamma_multiply(0.06));
                    painter.rect_stroke(r, 8.0, stroke, egui::StrokeKind::Inside);
                    if self.editing == Some(i) {
                        let mut label = n.label.clone();
                        let lr = Rect::from_min_size(r.min - Vec2::new(0.0, 26.0), Vec2::new(r.width().min(300.0), 24.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(lr));
                        let te = child.add(egui::TextEdit::singleline(&mut label).desired_width(lr.width()));
                        te.request_focus();
                        if te.changed() {
                            text_change = Some((i, label));
                        }
                    } else {
                        painter.text(r.min - Vec2::new(0.0, 4.0), egui::Align2::LEFT_BOTTOM, &n.label, egui::FontId::proportional(14.0 * zoom.max(0.6)), vis.text_color());
                    }
                }
                _ => {
                    painter.rect_filled(r, 6.0, vis.panel_fill);
                    painter.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), 4.0)), 2.0, accent.gamma_multiply(if n.color.is_empty() { 0.0 } else { 1.0 }));
                    painter.rect_stroke(r, 6.0, stroke, egui::StrokeKind::Inside);
                    let inner = r.shrink(8.0 * zoom.max(0.5));
                    if inner.width() < 10.0 || inner.height() < 10.0 {
                        continue;
                    }
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
                    child.set_clip_rect(inner.intersect(rect));
                    for f in child.style_mut().text_styles.values_mut() {
                        f.size *= zoom.clamp(0.3, 3.0);
                    }
                    match n.kind {
                        Kind::Text if self.editing == Some(i) => {
                            let mut t = n.text.clone();
                            let te = child.add(egui::TextEdit::multiline(&mut t).desired_width(inner.width()).desired_rows(4).frame(egui::Frame::NONE));
                            te.request_focus();
                            if te.changed() {
                                text_change = Some((i, t));
                            }
                        }
                        Kind::Text => {
                            let text = n.text.clone();
                            CommonMarkViewer::new().show(&mut child, &mut self.md_cache, &text);
                        }
                        Kind::File => {
                            let note = v.resolve_wiki(&n.file, None).and_then(|r| v.get(&r)).or_else(|| v.get(&n.file));
                            child.label(egui::RichText::new(format!("📄 {}", vault::stem_of(&n.file))).strong());
                            match note {
                                Some(note) => {
                                    // a light, plain-text excerpt keeps big notes inside the card
                                    let start = crate::markdown::frontmatter(&note.content).map(|f| f.end).unwrap_or(0);
                                    let masked = crate::markdown::mask_code(&note.content[start..]);
                                    let max_lines = ((inner.height() / (16.0 * zoom.max(0.3))) as usize).max(1);
                                    for line in masked.lines().filter(|l| !l.trim().is_empty()).take(max_lines) {
                                        let t = line.trim();
                                        let hashes = t.chars().take_while(|&c| c == '#').count();
                                        if hashes > 0 && t[hashes..].starts_with(' ') {
                                            child.label(egui::RichText::new(t[hashes..].trim()).strong());
                                        } else {
                                            child.add(egui::Label::new(t).truncate());
                                        }
                                    }
                                }
                                None => {
                                    child.label(egui::RichText::new(format!("（{}）", n.file)).weak());
                                }
                            }
                        }
                        Kind::Link => {
                            child.label(egui::RichText::new(format!("🔗 {}", n.url)).color(vis.hyperlink_color));
                        }
                        Kind::Group => {}
                        Kind::Other => {
                            let t = n.raw.get("type").and_then(|t| t.as_str()).unwrap_or("?").to_string();
                            child.label(egui::RichText::new(format!("（不支援的卡片類型：{t}，會原樣保留）")).weak());
                        }
                    }
                }
            }
            if selected {
                painter.rect_filled(Rect::from_center_size(r.right_bottom(), Vec2::splat(handle_size)), 2.0, vis.hyperlink_color);
                painter.circle_stroke(Pos2::new(r.right() + 10.0, r.center().y), 6.0, Stroke::new(2.0, vis.hyperlink_color));
            }
        }
        if let Some((i, t)) = text_change {
            match self.nodes[i].kind {
                Kind::Group => self.nodes[i].label = t,
                _ => self.nodes[i].text = t,
            }
            self.touch();
        }
        if let Some(p) = pointer {
            if self.selected.map_or(false, |s| s < self.nodes.len() && (resize_hit(&self.nodes[s], p))) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
            } else if self.selected.map_or(false, |s| s < self.nodes.len() && connect_hit(&self.nodes[s], p)) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }
        if self.nodes.is_empty() {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "在空白處按兩下新增卡片", egui::FontId::proportional(16.0), vis.weak_text_color());
        }
        open
    }

    pub fn fit_view(&mut self) {
        self.fitted = false;
    }
}

/// Pick the sides an arrow should leave and enter by.
fn sides(a: Rect, b: Rect) -> (&'static str, &'static str) {
    let d = b.center() - a.center();
    if d.x.abs() > d.y.abs() {
        if d.x > 0.0 { ("right", "left") } else { ("left", "right") }
    } else if d.y > 0.0 {
        ("bottom", "top")
    } else {
        ("top", "bottom")
    }
}

fn side_point(r: Rect, side: &str, toward: Pos2) -> Pos2 {
    match side {
        "top" => r.center_top(),
        "bottom" => r.center_bottom(),
        "left" => r.left_center(),
        "right" => r.right_center(),
        _ => {
            let d = toward - r.center();
            if d.x.abs() * r.height() > d.y.abs() * r.width() {
                if d.x > 0.0 { r.right_center() } else { r.left_center() }
            } else if d.y > 0.0 {
                r.center_bottom()
            } else {
                r.center_top()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_unknown_fields() {
        let d = std::env::temp_dir().join(format!("sumi-canvas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = r#"{"nodes":[{"id":"a","type":"text","text":"你好","x":0,"y":0,"width":250,"height":60,"color":"4","custom":1},
            {"id":"b","type":"file","file":"筆記.md","x":300,"y":0,"width":400,"height":300},
            {"id":"g","type":"group","label":"組","x":-50,"y":-50,"width":900,"height":500}],
            "edges":[{"id":"e","fromNode":"a","toNode":"b","fromSide":"right","toSide":"left","label":"→","extra":true}],
            "meta":{"keep":"me"}}"#;
        std::fs::write(d.join("板.canvas"), src).unwrap();
        let v = Vault::open(&d).unwrap();
        assert!(v.canvases.contains("板.canvas"));
        let mut c = CanvasState::load(&v, "板.canvas");
        assert!(c.error.is_none());
        assert_eq!(c.nodes.len(), 3);
        assert_eq!(c.nodes[0].kind, Kind::Group); // groups first
        c.nodes[1].text = "改了".into();
        c.add_text(None);
        c.save(&v).unwrap();
        let out: Value = serde_json::from_str(&std::fs::read_to_string(d.join("板.canvas")).unwrap()).unwrap();
        assert_eq!(out["meta"]["keep"], "me");
        let a = out["nodes"].as_array().unwrap().iter().find(|n| n["id"] == "a").unwrap();
        assert_eq!(a["custom"], 1);
        assert_eq!(a["text"], "改了");
        assert_eq!(out["edges"][0]["extra"], true);
        assert_eq!(out["nodes"].as_array().unwrap().len(), 4);
        // broken file: never overwritten
        std::fs::write(d.join("壞.canvas"), "{not json").unwrap();
        let mut b = CanvasState::load(&v, "壞.canvas");
        assert!(b.error.is_some());
        b.save(&v).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("壞.canvas")).unwrap(), "{not json");
        let _ = std::fs::remove_dir_all(&d);
    }
}
