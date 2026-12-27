// No console window in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod style;
mod canvas;
mod config;
mod export;
mod graph;
mod fonts;
mod highlight;
mod markdown;
mod vault;
mod vat;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn log_path() -> PathBuf {
    config::exe_dir()
        .filter(|d| {
            let p = d.join(".sumi-write-test");
            let ok = std::fs::write(&p, b"x").is_ok();
            let _ = std::fs::remove_file(&p);
            ok
        })
        .unwrap_or_else(std::env::temp_dir)
        .join("sumi-notes-error.log")
}

pub fn log_error(msg: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

fn run(renderer: &str, vault_arg: Option<PathBuf>, via_fallback: bool) -> Result<(), String> {
    let icon = eframe::icon_data::from_png_bytes(ICON_PNG).ok();
    // reopen at the size the window had last time
    let saved = config::Config::load();
    let size = saved.window_size.filter(|[w, h]| *w >= 640.0 && *h >= 400.0 && *w < 10000.0 && *h < 10000.0).unwrap_or([1280.0, 820.0]);
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(config::APP_NAME)
        .with_inner_size(size)
        .with_min_inner_size([640.0, 400.0])
        .with_maximized(saved.window_maximized)
        .with_drag_and_drop(true);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: if renderer == "wgpu" { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow },
        ..Default::default()
    };
    let renderer_name = renderer.to_string();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        eframe::run_native(
            config::APP_NAME,
            options,
            Box::new(move |cc| Ok(Box::new(app::SumiApp::new(cc, vault_arg, renderer_name, via_fallback)))),
        )
    }));
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(p) => Err(panic_text(&*p)),
    }
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic".to_string()
    }
}

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|info| {
        log_error(&format!("panic: {info}"));
    }));

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut vault_arg = None;
    let mut renderer_arg = None;
    for a in &args {
        if let Some(r) = a.strip_prefix("--renderer=") {
            renderer_arg = Some(r.to_string());
        } else if !a.starts_with("--") {
            vault_arg = Some(PathBuf::from(a));
        }
    }
    let via_fallback = std::env::var_os("SUMI_FALLBACK").is_some();
    let cfg = config::Config::load();
    let renderer = renderer_arg
        .or_else(|| std::env::var("SUMI_RENDERER").ok())
        .or(cfg.renderer.clone())
        .unwrap_or_else(|| "glow".to_string());

    match run(&renderer, vault_arg, via_fallback) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log_error(&format!("could not start with renderer {renderer}: {e}"));
            if !via_fallback {
                // A window system can only be started once per process, so try the
                // other renderer in a fresh process (OpenGL <-> Direct3D/Vulkan).
                let other = if renderer == "wgpu" { "glow" } else { "wgpu" };
                if let Ok(exe) = std::env::current_exe() {
                    let child_args: Vec<&String> = args.iter().filter(|a| !a.starts_with("--renderer=")).collect();
                    if let Ok(status) = Command::new(exe).args(child_args).env("SUMI_RENDERER", other).env("SUMI_FALLBACK", "1").status() {
                        return if status.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
                    }
                }
            }
            let _ = rfd::MessageDialog::new()
                .set_title(config::APP_NAME)
                .set_level(rfd::MessageLevel::Error)
                .set_description(format!(
                    "無法啟動畫面（OpenGL 與 Direct3D 都失敗）。\n\n{e}\n\n詳細記錄在：{}",
                    log_path().display()
                ))
                .show();
            ExitCode::FAILURE
        }
    }
}
