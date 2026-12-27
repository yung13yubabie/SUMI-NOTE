//! Soak test (only built with `--features soak`): the app drives itself through
//! hours' worth of everyday actions and logs memory use, to catch leaks.
//! SUMI_SOAK_SECS = how long to run, SUMI_SOAK_LOG = where to write the log.

use super::*;
use std::io::Write;

pub(super) struct Soak {
    start: Instant,
    last_log: Instant,
    frame: u64,
    rng: u64,
    secs: u64,
    log: std::fs::File,
    actions: u64,
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|p| p.parse::<u64>().ok()))
        .map(|pages| pages * 4)
        .unwrap_or(0)
}

impl Soak {
    pub(super) fn from_env() -> Option<Soak> {
        let secs = std::env::var("SUMI_SOAK_SECS").ok()?.parse().ok()?;
        let path = std::env::var("SUMI_SOAK_LOG").unwrap_or_else(|_| "soak.log".into());
        let log = std::fs::File::create(path).ok()?;
        Some(Soak { start: Instant::now(), last_log: Instant::now(), frame: 0, rng: 0x9E37_79B9_7F4A_7C15, secs, log, actions: 0 })
    }

    fn next(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }
}

impl SumiApp {
    pub(super) fn soak_step(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.soak.take() else { return };
        s.frame += 1;
        ctx.request_repaint();
        let notes: Vec<String> = self.vault.as_ref().map(|v| v.notes.values().map(|n| n.rel.clone()).collect()).unwrap_or_default();
        if !notes.is_empty() && s.frame % 3 == 0 {
            s.actions += 1;
            let pick = notes[(s.next() % notes.len() as u64) as usize].clone();
            match s.next() % 20 {
                0 => self.open_graph(),
                1 => {
                    if self.tabs.len() > 1 {
                        let i = (s.next() % self.tabs.len() as u64) as usize;
                        self.close_tab(i);
                    }
                }
                2 => self.open_in_new_tab(&pick),
                3 => {
                    self.search_q = format!("{}", ["會議", "專案", "tag:#工作", "預算", "/第.章/"][(s.next() % 5) as usize]);
                    self.left_tab = LeftTab::Search;
                }
                4 => self.left_tab = LeftTab::Files,
                5 => {
                    self.cfg.view_mode = [ViewMode::Edit, ViewMode::Split, ViewMode::Preview][(s.next() % 3) as usize];
                }
                6 => {
                    // type something and let autosave pick it up
                    if self.n.cur.is_some() && !self.n.read_only {
                        self.n.buf.push_str("\n測試輸入");
                        self.n.dirty = true;
                        self.n.last_edit = Instant::now() - Duration::from_secs(10);
                    }
                }
                7 => {
                    let canv: Vec<String> = self.vault.as_ref().map(|v| v.canvases.iter().cloned().collect()).unwrap_or_default();
                    if let Some(c) = canv.first() {
                        self.open_canvas(&c.clone());
                    }
                }
                8 => self.cfg.show_right = !self.cfg.show_right,
                9 => {
                    if self.tabs.len() > 1 {
                        let i = (s.next() % self.tabs.len() as u64) as usize;
                        self.switch_tab(i);
                    }
                }
                _ => self.open_note(&pick, true),
            }
            // keep the number of tabs realistic
            while self.tabs.len() > 6 {
                self.close_tab(0);
            }
            self.dialog = None;
        }
        if s.last_log.elapsed() >= Duration::from_secs(2) {
            s.last_log = Instant::now();
            let tex = ctx.tex_manager().read().num_allocated();
            let mem = ctx.memory(|m| m.data.len());
            let kinds = ctx.memory(|m| {
                format!(
                    "te={} sc={} col={} area={} bool={}",
                    m.data.count::<egui::text_edit::TextEditState>(),
                    m.data.count::<egui::scroll_area::State>(),
                    m.data.count::<egui::collapsing_header::CollapsingState>(),
                    m.data.count::<egui::AreaState>(),
                    m.data.count::<bool>()
                )
            });
            let _ = writeln!(
                s.log,
                "{:.0}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                s.start.elapsed().as_secs_f32(),
                s.frame,
                s.actions,
                rss_kb(),
                tex,
                mem,
                self.tabs.len(),
                kinds
            );
        }
        if s.start.elapsed().as_secs() >= s.secs {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.soak = Some(s);
    }
}
