//! Settings, kept in a JSON file next to the .exe (portable), or in the
//! user's AppData folder when the .exe sits somewhere read-only.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "墨記 SumiNotes";
pub const CONFIG_FILE: &str = "sumi-notes.json";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ViewMode {
    Edit,
    #[default]
    Split,
    Preview,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TreeSort {
    #[default]
    Name,
    NameDesc,
    Modified,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Accent colour used for selection, links and highlights.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Accent {
    #[default]
    Indigo,
    Jade,
    Wisteria,
    Amber,
    Rouge,
    Slate,
}

impl Accent {
    pub const ALL: [Accent; 6] = [Accent::Indigo, Accent::Jade, Accent::Wisteria, Accent::Amber, Accent::Rouge, Accent::Slate];
    pub fn name(self) -> &'static str {
        match self {
            Accent::Indigo => "靛藍",
            Accent::Jade => "青竹",
            Accent::Wisteria => "紫藤",
            Accent::Amber => "琥珀",
            Accent::Rouge => "胭脂",
            Accent::Slate => "石墨",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub last_vault: Option<PathBuf>,
    pub recent_vaults: Vec<PathBuf>,
    /// Last open note per vault (vault path -> rel).
    pub last_notes: Vec<(PathBuf, String)>,
    pub view_mode: ViewMode,
    pub theme: Theme,
    pub zoom: f32,
    pub editor_font_size: f32,
    pub show_left: bool,
    pub show_right: bool,
    /// "glow" or "wgpu"; None = try glow first, then wgpu.
    pub renderer: Option<String>,
    /// Extra font file to use for CJK text (optional).
    pub font_path: Option<PathBuf>,
    /// Folder for new notes, relative to the vault ("" = vault root).
    pub new_note_folder: String,
    pub update_links_on_rename: bool,
    pub tree_sort: TreeSort,
    pub show_all_files: bool,
    pub accent: Accent,
    /// Turn off animations (for slow remote desktops, or by preference).
    pub reduce_motion: bool,
    /// Keep lines of the editor and preview at a comfortable reading width.
    pub readable_width: bool,
    /// Window size at last close (logical points) and whether it was maximized.
    pub window_size: Option<[f32; 2]>,
    pub window_maximized: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            last_vault: None,
            recent_vaults: Vec::new(),
            last_notes: Vec::new(),
            view_mode: ViewMode::Split,
            theme: Theme::System,
            zoom: 1.0,
            editor_font_size: 16.0,
            show_left: true,
            show_right: true,
            renderer: None,
            font_path: None,
            new_note_folder: String::new(),
            update_links_on_rename: true,
            tree_sort: TreeSort::Name,
            show_all_files: false,
            accent: Accent::Indigo,
            reduce_motion: false,
            readable_width: true,
            window_size: None,
            window_maximized: false,
        }
    }
}

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

fn dir_writable(dir: &Path) -> bool {
    let probe = dir.join(".sumi-write-test");
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn user_config_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("SumiNotes"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|p| p.join("sumi-notes"))
    }
}

/// Where the config file lives: next to the .exe if a config is already
/// there or the folder is writable; otherwise the user config folder.
pub fn config_path() -> PathBuf {
    if let Some(dir) = exe_dir() {
        let p = dir.join(CONFIG_FILE);
        if p.exists() || dir_writable(&dir) {
            return p;
        }
    }
    if let Some(dir) = user_config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        return dir.join(CONFIG_FILE);
    }
    PathBuf::from(CONFIG_FILE)
}

impl Config {
    pub fn load() -> Config {
        let p = config_path();
        std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let p = config_path();
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = crate::vault::atomic_write(&p, s.as_bytes());
        }
    }

    pub fn remember_vault(&mut self, path: &Path) {
        self.last_vault = Some(path.to_path_buf());
        self.recent_vaults.retain(|p| p != path);
        self.recent_vaults.insert(0, path.to_path_buf());
        self.recent_vaults.truncate(10);
    }

    pub fn last_note_for(&self, vault: &Path) -> Option<String> {
        self.last_notes.iter().find(|(v, _)| v == vault).map(|(_, n)| n.clone())
    }

    pub fn set_last_note(&mut self, vault: &Path, rel: &str) {
        self.last_notes.retain(|(v, _)| v != vault);
        self.last_notes.insert(0, (vault.to_path_buf(), rel.to_string()));
        self.last_notes.truncate(20);
    }
}
