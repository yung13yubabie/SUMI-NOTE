//! Look and feel: colours, spacing, motion and a few custom widgets
//! (icon buttons, file-tree rows, a segmented switch, toasts, empty states).
//!
//! Icons are Phosphor (MIT licence, https://phosphoricons.com), embedded in
//! the .exe through the `egui-phosphor` crate (MIT / Apache-2.0).

use crate::config::Accent;
use eframe::egui::{self, emath, Align2, Color32, FontId, Id, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};
use std::time::{Duration, Instant};

pub use egui_phosphor::regular as ic;

/// Name of the font family that holds the filled icon variant.
pub const FILL_FAMILY: &str = "phosphor-fill";

#[derive(Clone, Copy, Default)]
struct ReduceMotion(bool);

fn motion_id() -> Id {
    Id::unique("sumi-reduce-motion")
}

pub fn reduce_motion(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<ReduceMotion>(motion_id())).map_or(false, |r| r.0)
}

fn accent_color(a: Accent, dark: bool) -> Color32 {
    let (d, l) = match a {
        Accent::Indigo => ((0x8E, 0xA2, 0xFF), (0x46, 0x5C, 0xD6)),
        Accent::Jade => ((0x4C, 0xC9, 0xA0), (0x12, 0x86, 0x67)),
        Accent::Wisteria => ((0xB7, 0x9C, 0xFF), (0x77, 0x54, 0xD4)),
        Accent::Amber => ((0xF2, 0xB1, 0x5A), (0xB0, 0x68, 0x10)),
        Accent::Rouge => ((0xFF, 0x8F, 0xA3), (0xC2, 0x3A, 0x57)),
        Accent::Slate => ((0xA9, 0xB6, 0xC8), (0x4A, 0x58, 0x6B)),
    };
    let (r, g, b) = if dark { d } else { l };
    Color32::from_rgb(r, g, b)
}

/// The accent colour as shown in the settings (always the dark-mode tint).
pub fn swatch(a: Accent) -> Color32 {
    accent_color(a, true)
}

/// Apply SumiNotes' style to both the light and the dark theme.
pub fn apply(ctx: &egui::Context, accent: Accent, reduce: bool) {
    ctx.data_mut(|d| d.insert_temp(motion_id(), ReduceMotion(reduce)));
    for (theme, dark) in [(egui::Theme::Dark, true), (egui::Theme::Light, false)] {
        ctx.style_mut_of(theme, |s| {
            let acc = accent_color(accent, dark);
            s.animation_time = if reduce { 0.0 } else { 0.16 };
            s.spacing.item_spacing = Vec2::new(8.0, 5.0);
            s.spacing.button_padding = Vec2::new(8.0, 3.0);
            s.spacing.interact_size.y = 24.0;
            s.spacing.indent = 14.0;
            s.spacing.menu_margin = egui::Margin::same(6);
            s.spacing.scroll = egui::style::ScrollStyle::floating();
            let v = &mut s.visuals;
            *v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            let rgb = |r, g, b| Color32::from_rgb(r, g, b);
            if dark {
                v.panel_fill = rgb(0x1C, 0x1D, 0x21);
                v.window_fill = rgb(0x24, 0x25, 0x2A);
                v.extreme_bg_color = rgb(0x16, 0x17, 0x1A);
                v.faint_bg_color = rgb(0x26, 0x28, 0x2E);
                v.window_stroke = Stroke::new(1.0, rgb(0x34, 0x36, 0x3D));
                v.window_shadow = egui::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(110) };
                v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) };
            } else {
                v.panel_fill = rgb(0xF5, 0xF5, 0xF2);
                v.window_fill = rgb(0xFF, 0xFF, 0xFF);
                v.extreme_bg_color = rgb(0xFF, 0xFF, 0xFF);
                v.faint_bg_color = rgb(0xEC, 0xEC, 0xE8);
                v.window_stroke = Stroke::new(1.0, rgb(0xDD, 0xDD, 0xD8));
                v.window_shadow = egui::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(38) };
                v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(30) };
            }
            v.hyperlink_color = acc;
            v.selection.bg_fill = acc.gamma_multiply(if dark { 0.32 } else { 0.24 });
            v.selection.stroke = Stroke::new(1.0, acc);
            v.text_cursor.stroke = Stroke::new(2.0, acc);
            v.text_cursor.blink = !reduce;
            v.window_corner_radius = egui::CornerRadius::same(10);
            v.menu_corner_radius = egui::CornerRadius::same(8);
            let r6 = egui::CornerRadius::same(6);
            for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
                w.corner_radius = r6;
            }
            v.widgets.inactive.bg_stroke = Stroke::NONE;
            v.widgets.hovered.bg_stroke = Stroke::new(1.0, acc.gamma_multiply(0.5));
            v.widgets.active.bg_stroke = Stroke::new(1.0, acc);
            v.widgets.active.weak_bg_fill = acc.gamma_multiply(0.35);
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, if dark { rgb(0x2E, 0x30, 0x36) } else { rgb(0xE2, 0xE2, 0xDD) });
        });
    }
}

// ------------------------------------------------------------------ motion

/// 0 → 1 as `on` becomes true (eased), instant when motion is reduced.
pub fn anim(ctx: &egui::Context, id: Id, on: bool, secs: f32) -> f32 {
    if reduce_motion(ctx) {
        return on as u8 as f32;
    }
    ctx.animate_bool_with_time_and_easing(id, on, secs, emath::easing::cubic_out)
}

/// A value that glides to `target`.
pub fn glide(ctx: &egui::Context, id: Id, target: f32, secs: f32) -> f32 {
    if reduce_motion(ctx) {
        return target;
    }
    ctx.animate_value_with_time(id, target, secs)
}

#[derive(Clone, Copy)]
struct Appear {
    key: u64,
    start: f64,
}

/// Eased progress 0 → 1 since `key` last changed (e.g. the open note).
pub fn appear(ctx: &egui::Context, id: Id, key: u64, secs: f32) -> f32 {
    if reduce_motion(ctx) {
        return 1.0;
    }
    let now = ctx.input(|i| i.time);
    let st = ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_insert_with(id, || Appear { key, start: now });
        if e.key != key {
            *e = Appear { key, start: now };
        }
        *e
    });
    let t = (((now - st.start) as f32) / secs).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    emath::easing::cubic_out(t)
}

// ------------------------------------------------------------------ widgets

fn tint(v: &egui::Visuals) -> Color32 {
    v.selection.stroke.color
}

/// A square, frameless icon button with a soft animated hover.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    icon_toggle(ui, icon, false, tip)
}

/// Like [`icon_button`], highlighted while `on`.
pub fn icon_toggle(ui: &mut Ui, icon: &str, on: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let enabled = ui.is_enabled();
    let label = tip.to_string();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &label));
    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx();
        let h = anim(ctx, resp.id.with("h"), resp.hovered() && enabled, 0.12);
        let o = anim(ctx, resp.id.with("o"), on, 0.18);
        let press = anim(ctx, resp.id.with("p"), resp.is_pointer_button_down_on(), 0.06);
        let v = ui.visuals();
        let bg = Color32::TRANSPARENT.lerp_to_gamma(tint(v).gamma_multiply(0.20), o).lerp_to_gamma(v.widgets.hovered.weak_bg_fill, h * 0.85);
        ui.painter().rect_filled(rect.shrink(1.0 + press), 6.0, bg);
        let base = if enabled { v.text_color().gamma_multiply(0.72) } else { v.weak_text_color().gamma_multiply(0.45) };
        let col = base.lerp_to_gamma(v.strong_text_color(), h).lerp_to_gamma(tint(v), o);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(17.0), col);
    }
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// A full-width row for the file tree and lists: animated hover, and an
/// accent bar on the selected row. Text is cut with "…" when too long.
pub fn row(ui: &mut Ui, selected: bool, icon: &str, icon_col: Option<Color32>, text: &str, weak: bool, suffix: &str) -> Response {
    let w = ui.available_width().max(40.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click_and_drag());
    let label = text.to_string();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, selected, &label));
    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx();
        let h = anim(ctx, resp.id.with("h"), resp.hovered(), 0.12);
        let s = anim(ctx, resp.id.with("s"), selected, 0.2);
        let v = ui.visuals();
        let acc = tint(v);
        let bg = Color32::TRANSPARENT.lerp_to_gamma(v.widgets.hovered.weak_bg_fill, h * 0.8).lerp_to_gamma(acc.gamma_multiply(0.22), s);
        let p = ui.painter();
        p.rect_filled(rect, 5.0, bg);
        if s > 0.01 {
            let bar = Rect::from_min_size(rect.left_top() + Vec2::new(0.0, 4.0 + (1.0 - s) * 8.0), Vec2::new(3.0, (rect.height() - 8.0) * s.max(0.01)));
            p.rect_filled(bar, 2.0, acc.gamma_multiply(s));
        }
        let fg = if weak { v.weak_text_color() } else { v.text_color() };
        let fg = fg.lerp_to_gamma(v.strong_text_color(), h.max(s) * 0.7);
        let ic_col = icon_col.unwrap_or(fg.gamma_multiply(0.8)).lerp_to_gamma(acc, s);
        p.text(Pos2::new(rect.left() + 16.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(15.0), ic_col);
        let suffix_w = if suffix.is_empty() { 0.0 } else { 22.0 };
        let max_w = (rect.width() - 34.0 - suffix_w).max(10.0);
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(14.0), fg);
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let ty = rect.center().y - galley.size().y / 2.0;
        let truncated = galley.size().x >= max_w - 1.0;
        p.galley(Pos2::new(rect.left() + 30.0, ty), galley, fg);
        if !suffix.is_empty() {
            p.text(Pos2::new(rect.right() - 12.0, rect.center().y), Align2::CENTER_CENTER, suffix, egui::FontId::new(13.0, egui::FontFamily::Name(FILL_FAMILY.into())), acc);
        }
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if truncated {
            return resp.on_hover_text(text);
        }
    }
    resp
}

/// A pill-shaped switch between a few options; the highlight slides.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id_salt: &str, value: &mut T, opts: &[(T, &str, &str, &str)]) -> bool {
    let font = FontId::proportional(13.5);
    let v = ui.visuals().clone();
    let galleys: Vec<_> = opts
        .iter()
        .map(|(_, icon, label, _)| ui.fonts_mut(|f| f.layout_no_wrap(format!("{icon} {label}"), font.clone(), v.text_color())))
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 18.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, 26.0), Sense::hover());
    let id = ui.scope_id().with(id_salt);
    let mut changed = false;
    let mut x = rect.left() + 2.0;
    let mut cells = Vec::new();
    for (i, w) in widths.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, rect.top() + 2.0), Vec2::new(*w, rect.height() - 4.0));
        let resp = ui.interact(r, id.with(i), Sense::click());
        let sel = opts[i].0 == *value;
        let label = opts[i].2.to_string();
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, sel, &label));
        let resp = resp.on_hover_text(opts[i].3);
        if resp.clicked() && !sel {
            *value = opts[i].0;
            changed = true;
        }
        cells.push((r, resp.hovered()));
        x += w;
    }
    let sel = opts.iter().position(|o| o.0 == *value).unwrap_or(0);
    let ctx = ui.ctx();
    let sx = glide(ctx, id.with("x"), cells[sel].0.left(), 0.22);
    let sw = glide(ctx, id.with("w"), cells[sel].0.width(), 0.22);
    let p = ui.painter();
    p.rect_filled(rect, 8.0, v.faint_bg_color);
    let pill = Rect::from_min_size(Pos2::new(sx, rect.top() + 2.0), Vec2::new(sw, rect.height() - 4.0));
    p.rect_filled(pill.translate(Vec2::new(0.0, 1.0)), 6.0, Color32::from_black_alpha(if v.dark_mode { 60 } else { 18 }));
    p.rect_filled(pill, 6.0, v.window_fill);
    for (i, (r, hovered)) in cells.iter().enumerate() {
        let on = i == sel;
        let col = if on { tint(&v) } else if *hovered { v.strong_text_color() } else { v.text_color().gamma_multiply(0.75) };
        p.text(r.center(), Align2::CENTER_CENTER, format!("{} {}", opts[i].1, opts[i].2), font.clone(), col);
    }
    changed
}

/// Comfortable reading width: when `on` and the pane is wide, the content
/// sits in a centred column of at most `READABLE` points.
pub const READABLE: f32 = 820.0;

pub fn readable<R>(ui: &mut Ui, on: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    let full = ui.available_width();
    if !on || full <= READABLE + 40.0 {
        return add(ui);
    }
    let pad = ((full - READABLE) / 2.0).floor();
    ui.horizontal_top(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(READABLE);
            add(ui)
        })
        .inner
    })
    .inner
}

/// Centered icon + title + hint, for empty lists and panes.
pub fn empty_state(ui: &mut Ui, icon: &str, title: &str, hint: &str) {
    let t = appear(ui.ctx(), ui.scope_id().with(("empty", title)), 1, 0.35);
    ui.add_space(18.0 + (1.0 - t) * 8.0);
    ui.vertical_centered(|ui| {
        ui.multiply_opacity(t);
        ui.label(egui::RichText::new(icon).size(34.0).color(ui.visuals().weak_text_color().gamma_multiply(0.8)));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(title).strong());
        if !hint.is_empty() {
            ui.label(egui::RichText::new(hint).small().weak());
        }
    });
    ui.add_space(12.0);
}

/// Small grey heading above a group in a side panel.
pub fn section(ui: &mut Ui, icon: &str, text: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(format!("{icon}  {text}")).small().strong().color(ui.visuals().weak_text_color()));
    ui.add_space(2.0);
}

/// A filled (solid) icon.
pub fn filled(icon: &str, size: f32) -> egui::RichText {
    egui::RichText::new(icon).family(egui::FontFamily::Name(FILL_FAMILY.into())).size(size)
}

// ------------------------------------------------------------------ toasts

pub struct Toast {
    pub text: String,
    pub warn: bool,
    pub born: Instant,
}

impl Toast {
    fn life(&self) -> Duration {
        if self.warn { Duration::from_secs(7) } else { Duration::from_millis(4200) }
    }
}

/// Short messages in the bottom-right corner that slide in and fade out.
/// Click one to dismiss it.
pub fn show_toasts(ctx: &egui::Context, toasts: &mut Vec<Toast>) {
    toasts.retain(|t| t.born.elapsed() < t.life());
    while toasts.len() > 4 {
        toasts.remove(0);
    }
    if toasts.is_empty() {
        return;
    }
    let screen = ctx.content_rect();
    let mut y = screen.bottom() - 36.0;
    let mut dismiss = None;
    let reduce = reduce_motion(ctx);
    for (i, t) in toasts.iter().enumerate().rev() {
        // a fixed slot id per position: egui keeps area state per id forever
        let age = t.born.elapsed().as_secs_f32();
        let left = (t.life().as_secs_f32() - age).max(0.0);
        let tin = if reduce { 1.0 } else { emath::easing::cubic_out((age / 0.22).clamp(0.0, 1.0)) };
        let tout = if reduce { 1.0 } else { (left / 0.35).clamp(0.0, 1.0) };
        let a = tin.min(tout);
        let slide = (1.0 - tin) * 18.0;
        let area = egui::Area::new(Id::unique(("sumi-toast-slot", i)))
            .order(egui::Order::Foreground)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(Pos2::new(screen.right() - 16.0, y + slide))
            .interactable(true);
        let r = area.show(ctx, |ui| {
            ui.multiply_opacity(a);
            let v = ui.visuals().clone();
            egui::Frame::new()
                .fill(v.window_fill)
                .stroke(v.window_stroke)
                .shadow(v.popup_shadow)
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_max_width(380.0);
                    ui.horizontal(|ui| {
                        let (icon, col) = if t.warn { (ic::WARNING_CIRCLE, v.warn_fg_color) } else { (ic::CHECK_CIRCLE, tint(&v)) };
                        ui.label(egui::RichText::new(icon).size(18.0).color(col));
                        ui.add(egui::Label::new(t.text.as_str()).wrap());
                    });
                })
                .response
        });
        if r.response.clicked() {
            dismiss = Some(i);
        }
        y = r.response.rect.top() - 8.0 + slide;
        if !reduce && (tin < 1.0 || tout < 1.0) {
            ctx.request_repaint();
        }
    }
    if let Some(i) = dismiss {
        toasts.remove(i);
    }
    // wake up when the oldest one should start to fade
    if let Some(next) = toasts.iter().map(|t| t.life().saturating_sub(t.born.elapsed()).saturating_sub(Duration::from_millis(350))).min() {
        ctx.request_repaint_after(next);
    }
}
