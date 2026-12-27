//! The 營業稅工作台 commands through the app (no file dialogs).

use super::*;
use crate::vault::Vault;
use std::fs;

#[test]
fn import_and_export_through_the_app() {
    let d = std::env::temp_dir().join(format!("sumi-vat-app-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("vault")).unwrap();
    fs::write(d.join("vault/a.md"), "hello\n").unwrap();
    let bk = d.join("b.taxbackup");
    fs::write(
        &bk,
        r#"{"backupVersion":12,"appVersion":"2.45.0","exportedAt":"2026-12-20T00:00:00Z","kind":"full","data":{
            "settings":[{"id":"main","receiptStatuses":[{"id":"st1","name":"未收到"},{"id":"st2","name":"已收到"}]}],
            "clients":[{"id":"c1","code":"0001","name":"合成測試客戶甲"}],
            "periods":[{"id":"p1","year":2026,"slot":"01"}],
            "periodClients":[{"id":"p1::c1","periodId":"p1","clientId":"c1","receiptStatusId":"st1","taxAmount":100,"fees":[]}]}}"#,
    )
    .unwrap();
    let mut app = SumiApp::blank(Config::default(), None, "glow".into());
    app.vault = Some(Vault::open(&d.join("vault")).unwrap());
    let rep = app.vat_import_path(&bk).expect("import");
    assert_eq!(rep.created.len(), 2);
    let pc = "營業稅工作台/2026年01-02月/0001 合成測試客戶甲.md";
    assert!(app.vault.as_ref().unwrap().contains(pc), "the vault index sees the new notes");
    assert!(app.vault.as_ref().unwrap().contains(crate::vat::LOG_NOTE));
    assert!(matches!(&app.dialog, Some(Dialog::Message { title, .. }) if title.contains("匯入")));
    // edit the note in the app's editor and export
    app.open_note(pc, true);
    app.n.buf = app.n.buf.replace("收發票狀態: \"未收到\"", "收發票狀態: 已收到");
    app.n.dirty = true;
    let rep = app.vat_export().expect("export");
    assert_eq!(rep.changes.len(), 1, "unsaved edits are saved before exporting");
    assert_eq!(rep.changes[0]["new"], serde_json::json!("st2"));
    // a re-import keeps the edited note and the open buffer
    let buf = app.n.buf.clone();
    let rep = app.vat_import_path(&bk).unwrap();
    assert_eq!(rep.skipped, vec![pc.to_string()]);
    assert_eq!(app.n.buf, buf);
}

#[test]
fn vat_commands_are_in_the_palette() {
    let names: Vec<&str> = COMMANDS.iter().map(|c| c.1).collect();
    assert!(names.contains(&"匯入營業稅工作台備份"));
    assert!(names.contains(&"匯出變更給營業稅工作台"));
    let mut app = SumiApp::blank(Config::default(), None, "glow".into());
    // without a vault the commands only ask for one
    app.run_command(Cmd::VatExport, &egui::Context::default());
    assert!(app.dialog.is_none());
}
