//! Menu and command-palette glue for the 營業稅工作台 round trip (see crate::vat).

use super::*;
use crate::vat;

impl SumiApp {
    /// 「匯入營業稅工作台備份」: pick a .taxbackup file and import it.
    pub(super) fn vat_import_dialog(&mut self) {
        if self.vault.is_none() {
            self.set_status("請先開啟一個筆記庫");
            return;
        }
        if !self.save_current() {
            return;
        }
        let Some(p) = rfd::FileDialog::new()
            .set_title("選擇營業稅工作台的備份檔（.taxbackup）")
            .add_filter("營業稅工作台備份", &["taxbackup", "json"])
            .pick_file()
        else {
            return;
        };
        self.vat_import_path(&p);
    }

    /// Import without a dialog (also used by tests).
    pub(super) fn vat_import_path(&mut self, p: &Path) -> Option<vat::ImportReport> {
        if !self.save_current() {
            return None;
        }
        let root = self.vault.as_ref()?.root.clone();
        match vat::import(&root, p, chrono::Local::now()) {
            Ok(rep) => {
                let cur = self.n.cur.clone();
                if let Some(v) = self.vault.as_mut() {
                    v.rescan();
                    // same size + same second on some file systems: read again by content
                    for rel in rep.updated.iter().chain(std::iter::once(&rep.log_note)) {
                        v.rescan_note(rel);
                    }
                }
                // the open note was regenerated: show the new text
                if let Some(cur) = cur {
                    if rep.updated.iter().any(|u| vault::key(u) == vault::key(&cur)) {
                        if let Some(n) = self.vault.as_ref().and_then(|v| v.get(&cur)) {
                            self.n.buf = n.content.clone();
                            self.n.dirty = false;
                            self.n.hl_cache = None;
                            self.n.disk = self.vault.as_ref().and_then(|v| v.disk_sig(&cur));
                        }
                    }
                }
                self.set_status(format!("營業稅工作台匯入完成：新增 {}、更新 {}、略過 {}", rep.created.len(), rep.updated.len(), rep.skipped.len()));
                self.message("匯入營業稅工作台備份", rep.summary());
                Some(rep)
            }
            Err(e) => {
                self.message("無法匯入營業稅工作台備份", e);
                None
            }
        }
    }

    /// 「匯出變更給營業稅工作台」.
    pub(super) fn vat_export(&mut self) -> Option<vat::ExportReport> {
        if !self.save_current() {
            return None;
        }
        let root = self.vault.as_ref()?.root.clone();
        match vat::export(&root, chrono::Local::now()) {
            Ok(rep) => {
                if let Some(v) = self.vault.as_mut() {
                    v.rescan();
                }
                let n = rep.changes.len();
                self.set_status(if n == 0 { "沒有變更（已寫出空的變更檔）".to_string() } else { format!("已匯出 {n} 項變更") });
                self.message("匯出變更給營業稅工作台", rep.summary());
                Some(rep)
            }
            Err(e) => {
                self.message("無法匯出變更", e);
                None
            }
        }
    }
}
