//! Second adversarial audit (UI/UX + memory pass). Each test asserts the
//! CORRECT behaviour; they fail on the code as audited.

use super::*;
use crate::vault::Vault;
use eframe::egui::{Event, ImeEvent, Pos2, RawInput, Rect, ViewportId};
use std::fs;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sumi-audit2-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn app_with(v: Vault) -> SumiApp {
    let mut app = SumiApp::blank(Config::default(), None, "glow".into());
    app.vault = Some(v);
    app
}

/// Run one whole frame of the real app, headless.
fn frame(app: &mut SumiApp, ctx: &egui::Context, t: f64, events: Vec<Event>) -> egui::FullOutput {
    let raw = RawInput {
        time: Some(t),
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
        events,
        ..Default::default()
    };
    let mut f = eframe::Frame::_new_kittest();
    let mut out = ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, &mut f));
    out.textures_delta.clear();
    out
}

fn pad_text_edit_states(ctx: &egui::Context, n: usize) {
    for i in 0..n {
        TextEdit::store_state(ctx, Id::new(("filler-code-block", i)), egui::text_edit::TextEditState::default());
    }
}

/// BUG (High): `housekeeping` drops every TextEditState except the note
/// editors and the title once > 150 exist (easy: read a note with many code
/// blocks). The field the user is typing in right now (search box, find bar,
/// graph filter, canvas card) loses its cursor, undo and IME composition range.
/// With a Chinese IME the half-typed pre-edit text is left behind and doubled:
/// typing 中 (ㄓ → ㄓㄨ → commit 中) produces "ㄓ中".
#[test]
fn audit2_housekeeping_breaks_ime_in_focused_field() {
    let d = dir("ime");
    fs::write(d.join("a.md"), "hello\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    let ctx = egui::Context::default();
    app.left_tab = LeftTab::Search;
    app.focus_search = true;
    let mut t = 100.0;
    for _ in 0..3 {
        frame(&mut app, &ctx, t, vec![]);
        t += 0.1;
    }
    let focused = ctx.memory(|m| m.focused()).expect("search box focused");
    // IME composition starts in the search box
    frame(&mut app, &ctx, t, vec![Event::Ime(ImeEvent::Preedit { text: "ㄓ".into(), active_range_chars: None })]);
    t += 0.1;
    assert_eq!(app.search_q, "ㄓ");
    // meanwhile the preview created lots of code-block states, and 5 s passed
    pad_text_edit_states(&ctx, 200);
    app.ux.last_image_sweep = None; // the 5-second sweep is due
    t += 6.0;
    frame(&mut app, &ctx, t, vec![]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(focused));
    t += 0.1;
    frame(&mut app, &ctx, t, vec![Event::Ime(ImeEvent::Preedit { text: "ㄓㄨ".into(), active_range_chars: None })]);
    t += 0.1;
    frame(&mut app, &ctx, t, vec![Event::Ime(ImeEvent::Commit("中".into()))]);
    assert_eq!(app.search_q, "中", "IME composition corrupted by housekeeping");
    let _ = fs::remove_dir_all(&d);
}

/// BUG (Medium): `image_uris` stops at whitespace and ')', but the preview
/// writes image destinations as `<file:///C:/My Notes/a.png>`. In any vault
/// path with a space or bracket (C:\Users\x\OneDrive - Firm\筆記, "Notes (2025)")
/// the recorded URI is truncated, so `forget_image` never frees those textures:
/// the image-memory fix silently does nothing.
#[test]
fn audit2_image_uris_truncated_on_spaces() {
    let d = std::env::temp_dir().join(format!("sumi audit2 (space) {}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("pic.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(d.join("n.md"), "![[pic.png]]\n![x](pic.png)\n").unwrap();
    let v = Vault::open(&d).unwrap();
    let r = PreviewResolver { vault: &v, from: "n.md" };
    let t = markdown::to_preview("![[pic.png]]\n", &r);
    let uris = image_uris(&t);
    assert_eq!(uris.len(), 1, "{t}");
    assert!(uris[0].ends_with("/pic.png"), "URI cut short: {:?} from {t}", uris);
    let _ = fs::remove_dir_all(&d);
}

/// BUG (Medium): the window size is saved from `inner_rect`, which egui gives
/// in *zoomed* points (physical / (scale × zoom)), but restored with
/// `with_inner_size`, which the window is created with at zoom 1. With the
/// app zoom at 125 % the window shrinks by 20 % on every restart until it
/// falls under 640×400 and snaps back to the default.
#[test]
fn audit2_window_size_saved_in_zoomed_points() {
    let d = dir("win");
    fs::write(d.join("a.md"), "x\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    let ctx = egui::Context::default();
    ctx.set_zoom_factor(1.25);
    frame(&mut app, &ctx, 1.0, vec![]);
    // window is 1500 x 1000 logical pixels; at zoom 1.25 egui reports 1200 x 800 points
    let mut raw = RawInput { time: Some(2.0), ..Default::default() };
    let vp = raw.viewports.entry(ViewportId::ROOT).or_default();
    vp.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 800.0)));
    vp.maximized = Some(false);
    vp.events.push(egui::ViewportEvent::Close);
    let mut f = eframe::Frame::_new_kittest();
    ctx.run_ui(raw, |ui| eframe::App::ui(&mut app, ui, &mut f)).textures_delta.clear();
    let [w, h] = app.cfg.window_size.expect("saved");
    assert!((w - 1500.0).abs() < 1.0 && (h - 1000.0).abs() < 1.0, "saved {w}x{h}: restoring this shrinks the window");
    let _ = fs::remove_dir_all(&d);
}

/// BUG (Low/Medium): every toast gets a brand-new Area id
/// (`Id::unique(("sumi-toast", born))`). egui keeps an AreaState and a layer
/// order entry for every Area id forever, so each toast (and each repeat of
/// the same message, which resets `born`) leaks one entry and makes the
/// per-frame layer sort longer. The soak's `area=` column counts
/// `Memory::data`, where AreaState is not stored, so it cannot see this.
#[test]
fn audit2_toasts_leak_area_state() {
    let ctx = egui::Context::default();
    let mut ids = Vec::new();
    for i in 0..20 {
        let mut toasts = vec![style::Toast { text: format!("已儲存 {i}"), warn: false, born: Instant::now() }];
        ids.push(Id::unique(("sumi-toast", toasts[0].born)));
        ctx.run_ui(RawInput::default(), |ui| style::show_toasts(ui.ctx(), &mut toasts)).textures_delta.clear();
        // toast dismissed / expired
        toasts.clear();
        ctx.run_ui(RawInput::default(), |ui| style::show_toasts(ui.ctx(), &mut toasts)).textures_delta.clear();
    }
    let alive = ids.iter().filter(|id| egui::AreaState::load(&ctx, **id).is_some()).count();
    assert!(alive <= 4, "{alive} toast areas still held by egui after all 20 toasts are gone");
}

/// BUG (Medium): idle repaint. With a note open in split view and the right
/// panel showing, after the window has been left alone the app must stop
/// asking for frames (`repaint_delay` should not be zero forever).
#[test]
fn audit2_idle_app_stops_repainting() {
    let d = dir("idle");
    let mut body = String::from("# 標題\n\n[[b]] [[c]]\n\n```rust\nfn x() {}\n```\n\n- [ ] 任務\n");
    for i in 0..30 {
        body.push_str(&format!("第 {i} 段文字 [[n{i}]]\n\n"));
        fs::write(d.join(format!("n{i}.md")), format!("[[a]] {i}\n")).unwrap();
    }
    fs::write(d.join("a.md"), &body).unwrap();
    fs::write(d.join("b.md"), "b\n").unwrap();
    fs::write(d.join("c.md"), "c\n").unwrap();
    let mut app = app_with(Vault::open(&d).unwrap());
    app.cfg.view_mode = ViewMode::Split;
    app.cfg.show_right = true;
    app.open_note("a.md", true);
    let ctx = egui::Context::default();
    let mut t = 10.0;
    let mut zero_frames = 0;
    for i in 0..400 {
        let out = frame(&mut app, &ctx, t, vec![]);
        let delay = out.viewport_output.get(&ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        if i >= 300 && delay.is_zero() {
            zero_frames += 1;
        }
        t += 1.0 / 60.0;
    }
    assert_eq!(zero_frames, 0, "app keeps requesting immediate repaints while idle");
    let _ = fs::remove_dir_all(&d);
}

/// BUG (Medium, visible in the sample vault): the (local) graph fits the view
/// once at step ~64 and then keeps running the layout to step 400, so the
/// final layout drifts out of the box. In the right panel of the sample vault
/// the 收入認列 node ends below the panel and IFRS 16 租賃 is cut at the edge.
#[test]
fn audit2_local_graph_nodes_end_outside_view() {
    let d = dir("lgraph");
    fs::create_dir_all(d.join("會計準則")).unwrap();
    fs::write(d.join("IFRS 16 租賃.md"), "# IFRS 16 租賃\n參考 [[收入認列#五步驟]]，以及 [首頁](首頁.md)。\n").unwrap();
    fs::write(d.join("首頁.md"), "- [[IFRS 16 租賃]]\n- [[會計準則/收入認列|收入認列]]\n- [[客戶訪談紀錄]]\n").unwrap();
    fs::write(d.join("客戶訪談紀錄.md"), "x\n").unwrap();
    fs::write(d.join("會計準則/收入認列.md"), "# 收入認列\n## 五步驟\n").unwrap();
    let v = Vault::open(&d).unwrap();
    let cur = "IFRS 16 租賃.md";
    let mut g = crate::graph::GraphState::local();
    g.sync(&v, Some(cur), false);
    let ctx = egui::Context::default();
    let size = egui::vec2(250.0, 240.0);
    let mut area = Rect::NOTHING;
    let mut circles = Vec::new();
    for i in 0..400 {
        let raw = RawInput { time: Some(i as f64 / 60.0), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 400.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            area = Rect::from_min_size(ui.available_rect_before_wrap().min, size);
            g.ui(ui, Some(cur), size);
        });
        out.textures_delta.clear();
        circles = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Circle(cs) => Some(cs.center),
                _ => None,
            })
            .collect();
    }
    assert_eq!(circles.len(), 3, "a node of the 3-node local graph is not even drawn (off-screen)");
    for c in &circles {
        assert!(area.shrink(4.0).contains(*c), "node at {c:?} outside the graph box {area:?}");
    }
    let _ = fs::remove_dir_all(&d);
}
