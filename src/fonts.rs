//! CJK fonts. egui's built-in fonts have no Chinese glyphs, so we load one
//! from the machine at start-up (every Windows install has Microsoft
//! JhengHei). A font placed in a `fonts` folder next to the .exe, or set in
//! the config, wins over the system ones.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn candidates(custom: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = custom {
        out.push(p.to_path_buf());
    }
    if let Some(dir) = crate::config::exe_dir() {
        if let Ok(rd) = std::fs::read_dir(dir.join("fonts")) {
            let mut v: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension().map_or(false, |e| {
                        let e = e.to_string_lossy().to_lowercase();
                        e == "ttf" || e == "otf" || e == "ttc"
                    })
                })
                .collect();
            v.sort();
            out.extend(v);
        }
    }
    if cfg!(windows) {
        let windir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let f = windir.join("Fonts");
        for name in [
            "msjh.ttc",     // Microsoft JhengHei (Traditional Chinese), Vista+
            "msjh.ttf",     // Windows 7 ships it as .ttf
            "msyh.ttc",     // Microsoft YaHei (Simplified)
            "msyh.ttf",
            "mingliu.ttc",  // MingLiU
            "simsun.ttc",   // SimSun
            "YuGothM.ttc",  // Yu Gothic (Japanese)
            "meiryo.ttc",
            "malgun.ttf",   // Korean
        ] {
            out.push(f.join(name));
        }
    } else {
        for p in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/System/Library/Fonts/PingFang.ttc",
        ] {
            out.push(PathBuf::from(p));
        }
    }
    out
}

/// Installs the first CJK font found as a fallback after egui's defaults.
/// Returns the file used, or None if none was found.
pub fn install(ctx: &egui::Context, custom: Option<&Path>) -> Option<PathBuf> {
    let mut fonts = FontDefinitions::default();
    // line icons (Phosphor, MIT) mixed into ordinary text, plus the filled set by name
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    egui_phosphor::add_font_bytes_as_family(&mut fonts, crate::style::FILL_FAMILY, egui_phosphor::Variant::Fill.font_bytes());
    let mut used = None;
    for path in candidates(custom) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if bytes.len() < 1024 {
            continue;
        }
        let mut data = FontData::from_owned(bytes);
        data.index = 0;
        fonts.font_data.insert("cjk".to_owned(), Arc::new(data));
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(fam).or_default().push("cjk".to_owned());
        }
        used = Some(path);
        break;
    }
    ctx.set_fonts(fonts);
    used
}
