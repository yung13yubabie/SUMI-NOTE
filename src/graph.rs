//! Graph view: every note is a dot, every link a line. A small
//! force-directed layout runs for a few hundred steps, then stops.

use crate::vault::{self, Vault};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::collections::{HashMap, HashSet, VecDeque};

pub struct Node {
    pub rel: String,
    pub label: String,
    pub pos: Vec2,
    vel: Vec2,
    pub degree: usize,
    /// Not a real note: a link target that does not exist yet.
    pub ghost: bool,
    pinned: bool,
}

pub struct GraphState {
    pub nodes: Vec<Node>,
    pub edges: Vec<(usize, usize)>,
    version: u64,
    center_rel: Option<String>,
    pan: Vec2,
    zoom: f32,
    steps: usize,
    pub filter: String,
    pub show_orphans: bool,
    pub show_ghosts: bool,
    /// Local graph: only notes within `depth` links of the open note.
    pub local: bool,
    pub depth: usize,
    drag: Option<usize>,
    fitted: bool,
    /// Smooth zoom: where the zoom is heading, around which screen point.
    zoom_to: Option<(f32, Pos2)>,
    /// Smooth "fit": the pan/zoom the view glides to.
    view_to: Option<(Vec2, f32)>,
    /// How strongly each node is highlighted (0..1), eased over a few frames.
    glow: HashMap<usize, f32>,
    /// Time the graph first appeared, for the grow-in animation.
    born: Option<f64>,
    /// The user panned or zoomed: stop fitting the view automatically.
    user_moved: bool,
    /// Fitted again once the layout settled.
    fitted_final: bool,
    last_size: Vec2,
}

fn seed_pos(s: &str, i: usize) -> Vec2 {
    let mut h: u64 = 1469598103934665603;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    let a = (h % 6283) as f32 / 1000.0;
    let r = 50.0 + (i as f32).sqrt() * 30.0;
    Vec2::new(a.cos() * r, a.sin() * r)
}

impl GraphState {
    pub fn global() -> Self {
        GraphState {
            nodes: Vec::new(),
            edges: Vec::new(),
            version: u64::MAX,
            center_rel: None,
            pan: Vec2::ZERO,
            zoom: 1.0,
            steps: 0,
            filter: String::new(),
            show_orphans: true,
            show_ghosts: false,
            local: false,
            depth: 1,
            drag: None,
            fitted: false,
            zoom_to: None,
            view_to: None,
            glow: HashMap::new(),
            born: None,
            user_moved: false,
            fitted_final: false,
            last_size: Vec2::ZERO,
        }
    }

    pub fn local() -> Self {
        GraphState { local: true, ..Self::global() }
    }

    /// Rebuild nodes/edges when the vault or the centre note changed. Keeps positions.
    pub fn sync(&mut self, v: &Vault, current: Option<&str>, force: bool) {
        let center = if self.local { current.map(str::to_string) } else { None };
        if !force && self.version == v.version && self.center_rel == center {
            return;
        }
        let old: HashMap<String, (Vec2, bool)> = self.nodes.iter().map(|n| (n.rel.clone(), (n.pos, n.pinned))).collect();
        let mut edges_rel = v.edges();
        let mut ghost_set: HashSet<String> = HashSet::new();
        if self.show_ghosts {
            let mut first: HashMap<String, String> = HashMap::new();
            for (src, t) in v.unresolved() {
                // one node per target, keeping the spelling seen first
                let g = first.entry(t.to_lowercase()).or_insert_with(|| format!("?{t}")).clone();
                ghost_set.insert(g.clone());
                edges_rel.push((src, g));
            }
        }
        let mut rels: Vec<String> = v.notes.values().map(|n| n.rel.clone()).collect();
        rels.extend(ghost_set.iter().cloned());
        // keep only the neighbourhood for a local graph
        if let Some(c) = &center {
            let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
            for (a, b) in &edges_rel {
                adj.entry(a.as_str()).or_default().push(b.as_str());
                adj.entry(b.as_str()).or_default().push(a.as_str());
            }
            let mut keep: HashSet<String> = HashSet::new();
            let mut q = VecDeque::new();
            keep.insert(c.clone());
            q.push_back((c.as_str(), 0usize));
            while let Some((r, d)) = q.pop_front() {
                if d >= self.depth {
                    continue;
                }
                for &nb in adj.get(r).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if keep.insert(nb.to_string()) {
                        q.push_back((nb, d + 1));
                    }
                }
            }
            rels.retain(|r| keep.contains(r));
        }
        let filter = self.filter.trim().to_lowercase();
        if !filter.is_empty() {
            rels.retain(|r| r.to_lowercase().contains(&filter));
        }
        let index: HashMap<String, usize> = rels.iter().enumerate().map(|(i, r)| (r.clone(), i)).collect();
        let mut edges = Vec::new();
        let mut degree = vec![0usize; rels.len()];
        for (a, b) in &edges_rel {
            if let (Some(&i), Some(&j)) = (index.get(a), index.get(b)) {
                if i != j {
                    edges.push((i, j));
                    degree[i] += 1;
                    degree[j] += 1;
                }
            }
        }
        let mut nodes: Vec<Node> = rels
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let ghost = r.starts_with('?');
                let (pos, pinned) = old.get(r).copied().unwrap_or((seed_pos(r, i), false));
                Node {
                    label: if ghost { r[1..].to_string() } else { vault::stem_of(r) },
                    rel: r.clone(),
                    pos,
                    vel: Vec2::ZERO,
                    degree: degree[i],
                    ghost,
                    pinned,
                }
            })
            .collect();
        if !self.show_orphans && center.is_none() {
            let keep: Vec<bool> = nodes.iter().map(|n| n.degree > 0).collect();
            let mut remap = vec![usize::MAX; nodes.len()];
            let mut k = 0;
            for (i, &kp) in keep.iter().enumerate() {
                if kp {
                    remap[i] = k;
                    k += 1;
                }
            }
            let mut i = 0;
            nodes.retain(|_| {
                i += 1;
                keep[i - 1]
            });
            edges = edges.into_iter().map(|(a, b)| (remap[a], remap[b])).collect();
        }
        let new_nodes = nodes.iter().filter(|n| !old.contains_key(&n.rel)).count();
        self.nodes = nodes;
        self.edges = edges;
        self.version = v.version;
        if self.center_rel != center {
            self.fitted = false;
        }
        if self.center_rel != center {
            self.born = None; // the local graph grows in again for the new note
        }
        self.glow.clear();
        self.center_rel = center;
        if new_nodes > 0 || force {
            self.steps = 0;
            self.fitted_final = false;
        }
    }

    pub fn reset_layout(&mut self) {
        for (i, n) in self.nodes.iter_mut().enumerate() {
            n.pos = seed_pos(&n.rel, i);
            n.pinned = false;
        }
        self.steps = 0;
        self.fitted = false;
        self.fitted_final = false;
        self.user_moved = false;
    }

    fn running(&self) -> bool {
        self.steps < 400
    }

    /// One step of a Fruchterman–Reingold style layout.
    fn step(&mut self) {
        let n = self.nodes.len();
        if n == 0 {
            self.steps = usize::MAX / 2;
            return;
        }
        let k = 60.0f32;
        let temp = 12.0 * (1.0 - self.steps as f32 / 400.0).max(0.05);
        let mut force = vec![Vec2::ZERO; n];
        if n <= 1500 {
            for i in 0..n {
                for j in (i + 1)..n {
                    let d = self.nodes[i].pos - self.nodes[j].pos;
                    let dist2 = d.length_sq().max(1.0);
                    if dist2 > 250_000.0 {
                        continue;
                    }
                    let f = d * (k * k / dist2);
                    force[i] += f;
                    force[j] -= f;
                }
            }
        } else {
            // large vaults: repulsion only inside grid cells
            let cell = 120.0;
            let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
            for (i, nd) in self.nodes.iter().enumerate() {
                grid.entry(((nd.pos.x / cell) as i32, (nd.pos.y / cell) as i32)).or_default().push(i);
            }
            for (&(cx, cy), list) in &grid {
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        if let Some(other) = grid.get(&(cx + dx, cy + dy)) {
                            for &i in list {
                                for &j in other {
                                    if i < j {
                                        let d = self.nodes[i].pos - self.nodes[j].pos;
                                        let f = d * (k * k / d.length_sq().max(1.0));
                                        force[i] += f;
                                        force[j] -= f;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for &(a, b) in &self.edges {
            let d = self.nodes[a].pos - self.nodes[b].pos;
            let dist = d.length().max(0.01);
            let f = d / dist * (dist * dist / k) * 0.5;
            force[a] -= f;
            force[b] += f;
        }
        for (i, nd) in self.nodes.iter_mut().enumerate() {
            if nd.pinned {
                continue;
            }
            let g = -nd.pos * 0.02; // gravity
            let f = force[i] + g;
            nd.vel = (nd.vel + f) * 0.5;
            let len = nd.vel.length();
            let mv = if len > temp { nd.vel / len * temp } else { nd.vel };
            nd.pos += mv;
        }
        self.steps += 1;
    }

    /// Draw the graph. Returns the note to open (and whether Ctrl was held, for a new tab).
    pub fn ui(&mut self, ui: &mut Ui, current: Option<&str>, size: Vec2) -> Option<(String, bool)> {
        if self.running() {
            for _ in 0..4 {
                self.step();
            }
            ui.ctx().request_repaint();
        }
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let vis = ui.visuals().clone();
        painter.rect_filled(rect, 4.0, vis.extreme_bg_color);

        if !self.fitted && !self.nodes.is_empty() && (self.steps > 60 || !self.running()) {
            self.fit(rect);
        }
        // fit again when the layout has settled, and when the box changes size
        if (rect.size() - self.last_size).length() > 2.0 {
            self.last_size = rect.size();
            if !self.user_moved && self.fitted {
                self.fitted_final = false;
            }
        }
        if !self.running() && !self.fitted_final && !self.user_moved && !self.nodes.is_empty() {
            self.fit(rect);
            self.fitted_final = true;
        }
        let to_screen = |p: Vec2, pan: Vec2, zoom: f32| -> Pos2 { rect.center() + (p + pan) * zoom };
        let to_world = |s: Pos2, pan: Vec2, zoom: f32| -> Vec2 { (s - rect.center()) / zoom - pan };

        let reduce = crate::style::reduce_motion(ui.ctx());
        let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.1);
        // zoom with the wheel around the pointer; the zoom glides to its target
        if resp.hovered() {
            let (scroll, zoom_delta) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = zoom_delta * (scroll / 400.0).exp();
            if (factor - 1.0).abs() > 0.001 {
                if let Some(mp) = ui.input(|i| i.pointer.hover_pos()) {
                    self.user_moved = true;
                    let base = self.zoom_to.map_or(self.zoom, |z| z.0);
                    self.zoom_to = Some(((base * factor).clamp(0.05, 8.0), mp));
                    self.view_to = None;
                }
            }
        }
        if let Some((target, anchor)) = self.zoom_to {
            let before = to_world(anchor, self.pan, self.zoom);
            let k = if reduce { 1.0 } else { (dt * 16.0).min(1.0) };
            self.zoom += (target - self.zoom) * k;
            if (self.zoom - target).abs() < target * 0.002 {
                self.zoom = target;
                self.zoom_to = None;
            } else {
                ui.ctx().request_repaint();
            }
            let after = to_world(anchor, self.pan, self.zoom);
            self.pan += after - before;
        }
        if let Some((pan, zoom)) = self.view_to {
            let k = if reduce { 1.0 } else { (dt * 9.0).min(1.0) };
            self.pan += (pan - self.pan) * k;
            self.zoom += (zoom - self.zoom) * k;
            if (self.pan - pan).length() < 0.5 && (self.zoom - zoom).abs() < zoom * 0.003 {
                self.pan = pan;
                self.zoom = zoom;
                self.view_to = None;
            } else {
                ui.ctx().request_repaint();
            }
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let radius = |n: &Node| 3.0 + (n.degree as f32).sqrt() * 2.0;
        let mut hovered: Option<usize> = None;
        if let Some(mp) = pointer.filter(|p| rect.contains(*p)) {
            let mut best = f32::INFINITY;
            for (i, n) in self.nodes.iter().enumerate() {
                let d = to_screen(n.pos, self.pan, self.zoom).distance(mp);
                if d < (radius(n) * self.zoom).max(6.0) + 2.0 && d < best {
                    best = d;
                    hovered = Some(i);
                }
            }
        }
        // dragging: a node, or the canvas
        if resp.drag_started() {
            self.drag = hovered;
        }
        if resp.dragged() {
            self.view_to = None;
            self.user_moved = true;
            let delta = resp.drag_delta() / self.zoom;
            match self.drag {
                Some(i) if i < self.nodes.len() => {
                    self.nodes[i].pos += delta;
                    self.nodes[i].pinned = true;
                }
                Some(_) => self.drag = None,
                None => self.pan += delta,
            }
        }
        if resp.drag_stopped() {
            self.drag = None;
        }

        let neighbours: HashSet<usize> = match hovered {
            Some(h) => self.edges.iter().filter_map(|&(a, b)| if a == h { Some(b) } else if b == h { Some(a) } else { None }).collect(),
            None => HashSet::new(),
        };
        // ease each node's highlight toward its target; keep only the ones still glowing
        let step = if reduce { 1.0 } else { (dt * 10.0).min(1.0) };
        for &i in hovered.iter().chain(neighbours.iter()) {
            self.glow.entry(i).or_insert(0.0);
        }
        let mut glowing = false;
        self.glow.retain(|i, g| {
            let want = if hovered == Some(*i) || neighbours.contains(i) { 1.0 } else { 0.0 };
            *g += (want - *g) * step;
            if (want - *g).abs() > 0.01 {
                glowing = true;
            }
            *i < usize::MAX && (*g > 0.01 || want > 0.0)
        });
        let focus = self.glow.values().cloned().fold(0.0, f32::max);
        if glowing {
            ui.ctx().request_repaint();
        }
        // grow in when the graph first appears
        let now = ui.input(|i| i.time);
        let born = *self.born.get_or_insert(now);
        let grow = if reduce { 1.0 } else { egui::emath::easing::cubic_out((((now - born) as f32) / 0.6).clamp(0.0, 1.0)) };
        if grow < 1.0 {
            ui.ctx().request_repaint();
        }
        let edge_col = vis.weak_text_color().gamma_multiply(0.5);
        let hi = vis.hyperlink_color;
        for &(a, b) in &self.edges {
            let pa = to_screen(self.nodes[a].pos, self.pan, self.zoom);
            let pb = to_screen(self.nodes[b].pos, self.pan, self.zoom);
            let g = if hovered.map_or(false, |h| h == a || h == b) { self.glow.get(&a).unwrap_or(&0.0).min(*self.glow.get(&b).unwrap_or(&0.0)) } else { 0.0 };
            let base = edge_col.gamma_multiply(1.0 - 0.6 * focus * (1.0 - g));
            painter.line_segment([pa, pb], Stroke::new(0.8 + 0.9 * g, base.lerp_to_gamma(hi, g)));
        }
        let cur_lower = current.map(|c| c.to_lowercase());
        let font = egui::FontId::proportional(12.0);
        for (i, n) in self.nodes.iter().enumerate() {
            let p = to_screen(n.pos, self.pan, self.zoom);
            if !rect.expand(40.0).contains(p) {
                continue;
            }
            let g = *self.glow.get(&i).unwrap_or(&0.0);
            let r = (radius(n) * self.zoom.sqrt()).max(2.5) * grow * (1.0 + 0.35 * g);
            let is_cur = cur_lower.as_deref() == Some(n.rel.to_lowercase().as_str());
            let base = if is_cur {
                Color32::from_rgb(0xE0, 0x8A, 0x2E)
            } else if n.ghost {
                vis.weak_text_color().gamma_multiply(0.6)
            } else {
                vis.text_color().gamma_multiply(0.8)
            };
            // everything not related to the hovered note fades back a little
            let col = base.gamma_multiply(1.0 - 0.55 * focus * (1.0 - g)).lerp_to_gamma(hi, if is_cur { 0.0 } else { g });
            if g > 0.05 {
                painter.circle_filled(p, r + 5.0 * g, hi.gamma_multiply(0.18 * g));
            }
            painter.circle_filled(p, r, col);
            let dim = hovered.is_some() && hovered != Some(i) && !neighbours.contains(&i);
            let show_label = self.zoom > 0.8 || hovered == Some(i) || neighbours.contains(&i) || is_cur || (n.degree >= 4 && self.zoom > 0.4);
            if show_label {
                let c = if dim { vis.weak_text_color().gamma_multiply(0.5) } else { vis.text_color() };
                painter.text(p + Vec2::new(0.0, r + 2.0), egui::Align2::CENTER_TOP, &n.label, font.clone(), c);
            }
        }
        if hovered.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            if let Some(h) = hovered {
                if !self.nodes[h].ghost {
                    let ctrl = ui.input(|i| i.modifiers.command);
                    return Some((self.nodes[h].rel.clone(), ctrl));
                } else {
                    return Some((self.nodes[h].rel.clone(), false));
                }
            }
        }
        None
    }

    fn fit(&mut self, rect: Rect) {
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for n in &self.nodes {
            min = min.min(n.pos);
            max = max.max(n.pos);
        }
        let size = (max - min).max(Vec2::splat(50.0));
        let zoom = ((rect.width() - 60.0) / size.x).min((rect.height() - 60.0) / size.y).clamp(0.05, 2.0);
        let pan = -(min + size / 2.0);
        if self.steps < 5 || self.nodes.len() < 2 {
            self.zoom = zoom;
            self.pan = pan;
        } else {
            self.view_to = Some((pan, zoom)); // glide there
        }
        self.zoom_to = None;
        self.fitted = true;
    }

    pub fn refit(&mut self) {
        self.fitted = false;
        self.user_moved = false;
        self.fitted_final = false;
    }
}
