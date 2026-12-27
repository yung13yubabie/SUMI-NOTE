//! Tests for the 營業稅工作台 round trip. Synthetic data only.

use super::*;
use serde_json::json;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sumi-vat-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("vault")).unwrap();
    d
}

fn now() -> chrono::DateTime<chrono::Local> {
    chrono::Local::now()
}

fn fixture() -> Value {
    json!({
        "backupVersion": 12,
        "appVersion": "2.45.0",
        "exportedAt": "2026-12-20T01:02:03.000Z",
        "kind": "full",
        "data": {
            "settings": [{"id": "main", "dateMode": "gregorian", "receiptStatuses": [
                {"id": "st_no", "name": "未收到", "complete": false, "active": true},
                {"id": "st_part", "name": "部分收到", "complete": false, "active": true},
                {"id": "st_yes", "name": "已收到", "complete": true, "active": true}
            ]}],
            "clients": [
                {"id": "client-a", "code": "0001", "name": "合成測試客戶甲", "address": "測試市測試路1號", "note": "每月提醒\n第二行", "bookkeepingFee": 3000},
                {"id": "client-b", "code": "0002", "name": "合成測試客戶乙", "address": "", "note": "", "bookkeepingFee": ""}
            ],
            "periods": [
                {"id": "2026-1", "year": 2026, "slot": "01", "dueDate": "2026-03-16"},
                {"id": "2026-2", "year": 2026, "slot": 2}
            ],
            "periodClients": [
                {"id": "2026-1::client-a", "periodId": "2026-1", "clientId": "client-a",
                 "snapshot": {"code": "0001", "name": "合成測試客戶甲"},
                 "receiptStatusId": "st_yes", "appointmentDate": "2026-01-17", "salesRevenue214": 120000, "taxAmount": 6000,
                 "fees": [{"id": "fee_book", "name": "記帳費", "amount": 3000, "note": ""}, {"id": "fee_x", "name": "登記規費", "amount": 1000, "note": "代墊"}],
                 "payments": [{"date": "2026-02-01", "amount": 9000, "account": "合成帳戶", "note": ""}],
                 "billingConfirmed": false, "plannedTaxPayDate": "", "dueDateOverride": "", "taxPaid": false, "taxPaidDate": "", "taxPaidAmount": "",
                 "carryInvoiceForward": false, "priorCarryInvoiceHandled": false, "caseClosed": false, "notApplicable": false, "notApplicableReason": "",
                 "receiptNote": "發票放在信封", "notes": "本期補充"},
                {"id": "2026-2::client-a", "periodId": "2026-2", "clientId": "client-a",
                 "snapshot": {"code": "0001", "name": "合成測試客戶甲"},
                 "receiptStatusId": "st_no", "taxAmount": -1200, "fees": [{"id": "fee_book2", "name": "記帳費", "amount": 3000}],
                 "payments": [], "taxPaid": true, "taxPaidDate": "2026-05-15", "taxPaidAmount": 0, "receiptNote": "", "notes": ""},
                {"id": "2026-1::client-b", "periodId": "2026-1", "clientId": "client-b",
                 "snapshot": {"code": "0002", "name": "合成測試客戶乙"},
                 "receiptStatusId": "st_no", "taxAmount": "", "fees": [], "notApplicable": true, "notApplicableReason": "停業中", "notes": ""},
                {"id": "2026-9::client-b", "periodId": "2026-9", "clientId": "client-b", "snapshot": {"code": "0002", "name": "合成測試客戶乙"}}
            ],
            "cases": [{"id": "case_000123", "title": "合成測試案件", "status": "inProgress", "startDate": "2026-01-02", "dueDate": "2026-02-01", "note": "案件說明", "clientId": "client-a", "version": 1, "revision": 1}],
            "calendarNotes": [{"id": "cal_1", "date": "2026-03-05", "time": "09:00", "clientId": "client-b", "content": "打電話給合成測試客戶乙\n確認發票"}],
            "contracts": [{"id": "ct_1", "title": "合成測試租約", "clientId": "client-a", "categoryId": "lease", "startDate": "2026-01-01", "endDate": "2026-12-31", "closed": false, "note": "唯讀備註"}],
            "notifications": [{"id": "n1", "periodClientId": "2026-1::client-a"}]
        }
    })
}

fn write_backup(dir: &Path, name: &str, v: &Value) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
    p
}

fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let d = tmp(name);
    let root = d.join("vault");
    let bk = write_backup(&d, "營業稅備份_2026-12-20.taxbackup", &fixture());
    (d, root, bk)
}

const PC_A1: &str = "營業稅工作台/2026年01-02月/0001 合成測試客戶甲.md";
const PC_A2: &str = "營業稅工作台/2026年03-04月/0001 合成測試客戶甲.md";
const PC_B1: &str = "營業稅工作台/2026年01-02月/0002 合成測試客戶乙.md";
const PC_B9: &str = "營業稅工作台/未知期別 2026-9/0002 合成測試客戶乙.md";
const CL_A: &str = "營業稅工作台/客戶/0001 合成測試客戶甲.md";
const CL_B: &str = "營業稅工作台/客戶/0002 合成測試客戶乙.md";
const CASE: &str = "營業稅工作台/案件/合成測試案件 (000123).md";
const CAL: &str = "營業稅工作台/日曆/2026-03-05 打電話給合成測試客戶乙.md";
const CONTRACT: &str = "營業稅工作台/合約/合成測試租約.md";

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(abs(root, rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn edit(root: &Path, rel: &str, from: &str, to: &str) {
    let t = read(root, rel);
    assert!(t.contains(from), "{rel} does not contain {from:?}:\n{t}");
    fs::write(abs(root, rel), t.replacen(from, to, 1)).unwrap();
}

fn changes_for<'a>(changes: &'a [Value], id: &str) -> Vec<&'a Value> {
    changes.iter().filter(|c| c["id"] == id).collect()
}

#[test]
fn import_writes_layout_and_content() {
    let (_d, root, bk) = setup("layout");
    let rep = import(&root, &bk, now()).unwrap();
    assert_eq!(rep.created.len(), 9, "{:?}", rep.created);
    assert!(rep.skipped.is_empty() && rep.updated.is_empty() && rep.warnings.is_empty(), "{rep:?}");
    for p in [PC_A1, PC_A2, PC_B1, PC_B9, CL_A, CL_B, CASE, CAL, CONTRACT, LOG_NOTE] {
        assert!(abs(&root, p).is_file(), "missing {p}");
    }
    // byte-exact copy of the backup + manifest
    let raw = fs::read(&bk).unwrap();
    let sha = sha256_hex(&raw);
    assert_eq!(fs::read(abs(&root, &format!(".sumi/vat/{sha}.taxbackup"))).unwrap(), raw);
    let m = load_manifest(&root).unwrap().unwrap();
    assert_eq!(m.base.sha256, sha);
    assert_eq!(m.base.backup_version, 12);
    assert_eq!(m.base.app_version, "2.45.0");
    assert_eq!(m.notes.len(), 9);
    for (p, n) in &m.notes {
        assert_eq!(n.generated_hash, sha256_hex(&fs::read(abs(&root, p)).unwrap()), "{p}");
    }
    let e = &m.notes[PC_A1];
    assert_eq!((e.store.as_str(), e.id.as_str()), ("periodClients", "2026-1::client-a"));
    assert_eq!(e.values["taxAmount"], json!(6000));
    assert_eq!(e.values["bookkeepingFee"], json!(3000));
    assert_eq!(e.values["receiptStatusId"], json!("st_yes"));
    assert_eq!(e.values["fees"], json!([{"id": "fee_x", "name": "登記規費", "amount": 1000, "note": "代墊"}]));

    let t = read(&root, PC_A1);
    for want in [
        "工作台ID: \"2026-1::client-a\"\n",
        "類型: 本期工作\n",
        "客戶: \"[[營業稅工作台/客戶/0001 合成測試客戶甲|0001 合成測試客戶甲]]\"\n",
        "期別: \"2026年01-02月\"\n",
        "收發票狀態: \"已收到\"\n",
        "預約收發票日: 2026-01-17\n",
        "銷售額: 120000\n",
        "稅額: 6000\n",
        "記帳費: 3000\n",
        "款項已確認: false\n",
        "法定繳款日: \"\"\n",
        "繳稅金額: \"\"\n",
        "本期不適用: false\n",
        "## 收發票備註\n發票放在信封\n\n",
        "## 本期補充事項\n本期補充\n\n",
        "| 登記規費 | 1000 | 代墊 | fee_x |\n",
        "| 2026-02-01 | 9000 | 合成帳戶 |  |\n",
        "- 本期應付：10000\n- 已收款：9000\n- 本期尚欠：1000\n",
    ] {
        assert!(t.contains(want), "period note lacks {want:?}:\n{t}");
    }
    assert!(!t.contains("fee_book"), "記帳費 is a property, not a fee row");
    // our generic front matter parser agrees
    let fm = crate::markdown::frontmatter(&t).unwrap();
    assert_eq!(fm.get("稅額").unwrap().display(), "6000");
    assert_eq!(fm.get("收發票狀態").unwrap().display(), "已收到");

    let t2 = read(&root, PC_A2);
    assert!(t2.contains("稅額: -1200\n") && t2.contains("留底 1200") && t2.contains("繳稅金額: 0\n") && t2.contains("已繳稅: true\n"), "{t2}");
    let tb = read(&root, PC_B1);
    assert!(tb.contains("本期不適用: true\n") && tb.contains("不適用原因: \"停業中\"\n") && tb.contains("稅額: \"\"\n"), "{tb}");
    let t9 = read(&root, PC_B9);
    assert!(t9.contains("期別: \"未知期別 2026-9\""), "{t9}");

    let c = read(&root, CL_A);
    assert!(c.contains("類型: 客戶\n代號: \"0001\"\n名稱: \"合成測試客戶甲\"\n地址: \"測試市測試路1號\"\n記帳費: 3000\n"), "{c}");
    assert!(c.contains("## 備註\n每月提醒\n第二行\n\n"), "{c}");
    assert!(c.contains("- [[營業稅工作台/2026年01-02月/0001 合成測試客戶甲|2026年01-02月]]\n- [[營業稅工作台/2026年03-04月/0001 合成測試客戶甲|2026年03-04月]]\n"), "{c}");
    let cs = read(&root, CASE);
    assert!(cs.contains("類型: 案件\n") && cs.contains("狀態: \"進行中\"\n") && cs.contains("到期日: 2026-02-01\n") && cs.contains("## 說明\n案件說明\n"), "{cs}");
    let cal = read(&root, CAL);
    assert!(cal.contains("類型: 日曆記事\n日期: 2026-03-05\n") && cal.ends_with("---\n打電話給合成測試客戶乙\n確認發票\n"), "{cal}");
    let ct = read(&root, CONTRACT);
    assert!(ct.contains("類型: 合約（唯讀）") && ct.contains("到期日: 2026-12-31") && ct.contains("唯讀備註"), "{ct}");
    let log = read(&root, LOG_NOTE);
    assert!(log.starts_with("# 營業稅工作台匯入紀錄\n\n## ") && log.contains("新增 9") && log.contains(&sha), "{log}");

    // the vault sees every note and the links resolve
    let v = crate::vault::Vault::open(&root).unwrap();
    for p in [PC_A1, CL_A, CASE, CAL, LOG_NOTE] {
        assert!(v.contains(p), "{p}");
    }
    assert_eq!(v.resolve_wiki("營業稅工作台/客戶/0001 合成測試客戶甲", Some(PC_A1)).as_deref(), Some(CL_A));
    assert!(rep.summary().contains("新增 9 篇"));
}

#[test]
fn roc_date_mode_folders() {
    let d = tmp("roc");
    let mut b = fixture();
    b["data"]["settings"][0]["dateMode"] = json!("roc");
    let bk = write_backup(&d, "b.taxbackup", &b);
    import(&d.join("vault"), &bk, now()).unwrap();
    assert!(abs(&d.join("vault"), "營業稅工作台/115年01-02月/0001 合成測試客戶甲.md").is_file());
}

#[test]
fn reimport_is_idempotent() {
    let (_d, root, bk) = setup("idem");
    import(&root, &bk, now()).unwrap();
    let before: Vec<(String, Vec<u8>)> = [PC_A1, PC_B9, CL_A, CASE, CAL, CONTRACT].iter().map(|p| (p.to_string(), fs::read(abs(&root, p)).unwrap())).collect();
    let m1 = load_manifest(&root).unwrap().unwrap();
    let rep = import(&root, &bk, now()).unwrap();
    assert!(rep.created.is_empty() && rep.updated.is_empty() && rep.skipped.is_empty() && rep.vanished.is_empty(), "{rep:?}");
    assert_eq!(rep.unchanged, 9);
    for (p, b) in before {
        assert_eq!(fs::read(abs(&root, &p)).unwrap(), b, "{p}");
    }
    let m2 = load_manifest(&root).unwrap().unwrap();
    assert_eq!(m1.notes, m2.notes);
    assert_eq!(m1.base, m2.base);
    // the log keeps both entries, newest first
    assert_eq!(read(&root, LOG_NOTE).matches("\n## ").count(), 2);
}

#[test]
fn edited_note_survives_reimport() {
    let (d, root, bk) = setup("keep");
    import(&root, &bk, now()).unwrap();
    edit(&root, PC_A1, "稅額: 6000\n", "稅額: 6500\n");
    let edited = read(&root, PC_A1);
    // a newer backup changes this record and another one
    let mut b2 = fixture();
    b2["exportedAt"] = json!("2026-12-21T00:00:00.000Z");
    b2["data"]["periodClients"][0]["receiptNote"] = json!("工作台這邊改了");
    b2["data"]["clients"][1]["address"] = json!("測試市新地址9號");
    let bk2 = write_backup(&d, "b2.taxbackup", &b2);
    let rep = import(&root, &bk2, now()).unwrap();
    assert_eq!(rep.skipped, vec![PC_A1.to_string()]);
    assert!(rep.updated.contains(&CL_B.to_string()), "{rep:?}");
    assert_eq!(read(&root, PC_A1), edited, "user edits must never be overwritten");
    assert!(read(&root, CL_B).contains("測試市新地址9號"));
    assert!(rep.summary().contains("略過 1 篇"));
    // the skipped note keeps its old snapshot, so the export still sees the edit
    let m = load_manifest(&root).unwrap().unwrap();
    assert_eq!(m.notes[PC_A1].values["receiptNote"], json!("發票放在信封"));
    assert_eq!(m.base.sha256, sha256_hex(&fs::read(&bk2).unwrap()));
    let rep = export(&root, now()).unwrap();
    let c = changes_for(&rep.changes, "2026-1::client-a");
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0], &json!({"store": "periodClients", "id": "2026-1::client-a", "field": "taxAmount", "old": 6000, "new": 6500, "label": "稅額"}));
    // deleting the edited note and importing again regenerates it
    fs::remove_file(abs(&root, PC_A1)).unwrap();
    let rep = import(&root, &bk2, now()).unwrap();
    assert_eq!(rep.created, vec![PC_A1.to_string()]);
    assert!(read(&root, PC_A1).contains("工作台這邊改了"));
}

#[test]
fn vanished_records_are_left_alone() {
    let (d, root, bk) = setup("vanish");
    import(&root, &bk, now()).unwrap();
    let mut b2 = fixture();
    b2["data"]["cases"] = json!([]);
    let bk2 = write_backup(&d, "b2.taxbackup", &b2);
    let rep = import(&root, &bk2, now()).unwrap();
    assert_eq!(rep.vanished, vec![CASE.to_string()]);
    assert!(abs(&root, CASE).is_file());
    assert!(load_manifest(&root).unwrap().unwrap().notes.contains_key(CASE));
}

#[test]
fn export_without_edits_is_empty() {
    let (_d, root, bk) = setup("noedit");
    import(&root, &bk, now()).unwrap();
    let rep = export(&root, now()).unwrap();
    assert!(rep.changes.is_empty(), "{:?}", rep.changes);
    assert!(rep.problems.is_empty() && rep.deleted.is_empty() && rep.warnings.is_empty(), "{rep:?}");
    assert!(rep.summary().contains("沒有變更"));
    assert!(rep.out_rel.starts_with("營業稅工作台/匯出/墨記變更_") && rep.out_rel.ends_with(".sumichanges.json"), "{}", rep.out_rel);
    let doc: Value = serde_json::from_slice(&fs::read(abs(&root, &rep.out_rel)).unwrap()).unwrap();
    assert_eq!(doc["format"], json!("sumi-vat-changes"));
    assert_eq!(doc["version"], json!(1));
    assert_eq!(doc["app"], json!(format!("墨記 SumiNotes {}", env!("CARGO_PKG_VERSION"))));
    assert_eq!(doc["base"], json!({"sha256": sha256_hex(&fs::read(&bk).unwrap()), "exportedAt": "2026-12-20T01:02:03.000Z", "appVersion": "2.45.0", "backupVersion": 12}));
    assert_eq!(doc["changes"], json!([]));
    assert!(doc["createdAt"].as_str().unwrap().len() >= 19);
    // a second export the same second gets its own file
    let rep2 = export(&root, now()).unwrap();
    assert_ne!(rep2.out_rel, "");
}

#[test]
fn edits_become_exact_changes() {
    let (_d, root, bk) = setup("edits");
    import(&root, &bk, now()).unwrap();
    edit(&root, PC_A1, "收發票狀態: \"已收到\"", "收發票狀態: 部分收到");
    edit(&root, PC_A1, "稅額: 6000", "稅額: 6,500");
    edit(&root, PC_A1, "記帳費: 3000", "記帳費: \"3500\"");
    edit(&root, PC_A1, "款項已確認: false", "款項已確認: true");
    edit(&root, PC_A1, "預計繳稅日: \"\"", "預計繳稅日: 2026-03-10  # 跟客戶說好");
    edit(&root, PC_A1, "繳稅金額: \"\"", "繳稅金額: 1234.5");
    edit(&root, PC_A1, "不適用原因: \"\"", "不適用原因: '它''s 測試'");
    edit(&root, PC_A1, "## 本期補充事項\n本期補充\n", "## 本期補充事項\n新的補充\n## 其他費用 不是標題\n第二行\n");
    edit(&root, PC_A1, "| 登記規費 | 1000 | 代墊 | fee_x |", "| 登記規費 | 1,200 | 代墊 \\| 已收<br>第二行 | fee_x |");
    edit(&root, CL_A, "地址: \"測試市測試路1號\"", "地址: 測試市測試路2號");
    edit(&root, CL_A, "## 備註\n每月提醒\n第二行\n", "## 備註\n改過的備註\n");
    edit(&root, CL_B, "記帳費: \"\"", "記帳費: 2000");
    edit(&root, CASE, "狀態: \"進行中\"", "狀態: 已完成");
    edit(&root, CASE, "到期日: 2026-02-01", "到期日: \"2026-02-15\"");
    edit(&root, CASE, "## 說明\n案件說明\n", "## 說明\n案件說明\n\n補一段\n");
    edit(&root, CAL, "日期: 2026-03-05", "日期: 2026-03-06");
    edit(&root, CAL, "確認發票\n", "確認發票與收據\n");
    // read-only parts: changes there are never exported
    edit(&root, PC_A1, "| 2026-02-01 | 9000 |", "| 2026-02-01 | 1 |");
    edit(&root, PC_A1, "期別: \"2026年01-02月\"", "期別: 亂改");
    edit(&root, CONTRACT, "唯讀備註", "改了也沒用");

    let rep = export(&root, now()).unwrap();
    assert!(rep.problems.is_empty(), "{:?}", rep.problems);
    let pc = changes_for(&rep.changes, "2026-1::client-a");
    let expect_pc = json!([
        {"store": "periodClients", "id": "2026-1::client-a", "field": "receiptStatusId", "old": "st_yes", "new": "st_part", "label": "收發票狀態"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "taxAmount", "old": 6000, "new": 6500, "label": "稅額"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "bookkeepingFee", "old": 3000, "new": 3500, "label": "記帳費"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "billingConfirmed", "old": false, "new": true, "label": "款項已確認"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "plannedTaxPayDate", "old": "", "new": "2026-03-10", "label": "預計繳稅日"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "taxPaidAmount", "old": "", "new": 1234.5, "label": "繳稅金額"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "notApplicableReason", "old": "", "new": "它's 測試", "label": "不適用原因"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "notes", "old": "本期補充", "new": "新的補充\n## 其他費用 不是標題\n第二行", "label": "本期補充事項"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "fee.amount", "feeId": "fee_x", "old": 1000, "new": 1200, "label": "其他費用 登記規費"},
        {"store": "periodClients", "id": "2026-1::client-a", "field": "fee.note", "feeId": "fee_x", "old": "代墊", "new": "代墊 | 已收\n第二行", "label": "其他費用 登記規費 備註"}
    ]);
    assert_eq!(json!(pc), expect_pc);
    assert_eq!(json!(changes_for(&rep.changes, "client-a")), json!([
        {"store": "clients", "id": "client-a", "field": "address", "old": "測試市測試路1號", "new": "測試市測試路2號", "label": "地址"},
        {"store": "clients", "id": "client-a", "field": "note", "old": "每月提醒\n第二行", "new": "改過的備註", "label": "客戶備註"}
    ]));
    assert_eq!(json!(changes_for(&rep.changes, "client-b")), json!([
        {"store": "clients", "id": "client-b", "field": "bookkeepingFee", "old": "", "new": 2000, "label": "記帳費"}
    ]));
    assert_eq!(json!(changes_for(&rep.changes, "case_000123")), json!([
        {"store": "cases", "id": "case_000123", "field": "status", "old": "inProgress", "new": "done", "label": "案件狀態"},
        {"store": "cases", "id": "case_000123", "field": "dueDate", "old": "2026-02-01", "new": "2026-02-15", "label": "到期日"},
        {"store": "cases", "id": "case_000123", "field": CASE_TEXT_FIELD, "old": "案件說明", "new": "案件說明\n\n補一段", "label": "案件說明"}
    ]));
    assert_eq!(json!(changes_for(&rep.changes, "cal_1")), json!([
        {"store": "calendarNotes", "id": "cal_1", "field": "date", "old": "2026-03-05", "new": "2026-03-06", "label": "日期"},
        {"store": "calendarNotes", "id": "cal_1", "field": CALENDAR_TEXT_FIELD, "old": "打電話給合成測試客戶乙\n確認發票", "new": "打電話給合成測試客戶乙\n確認發票與收據", "label": "記事內容"}
    ]));
    assert_eq!(rep.changes.len(), 10 + 2 + 1 + 3 + 2);
    // the file holds exactly these changes
    let doc: Value = serde_json::from_slice(&fs::read(abs(&root, &rep.out_rel)).unwrap()).unwrap();
    assert_eq!(doc["changes"], json!(rep.changes));
    // the user's text that looks like one of our headings survives a re-import round
    assert!(section_of(&read(&root, PC_A1), H_PERIOD_NOTES, PERIOD_HEADINGS).unwrap().contains("不是標題"));
}

#[test]
fn heading_lines_in_text_are_escaped() {
    let d = tmp("escape");
    let mut b = fixture();
    b["data"]["periodClients"][0]["notes"] = json!("第一行\n## 其他費用\n最後");
    let bk = write_backup(&d, "b.taxbackup", &b);
    let root = d.join("vault");
    import(&root, &bk, now()).unwrap();
    assert!(read(&root, PC_A1).contains("\\## 其他費用\n最後"));
    let rep = export(&root, now()).unwrap();
    assert!(rep.changes.is_empty() && rep.problems.is_empty(), "{rep:?}");
}

#[test]
fn invalid_values_are_reported_not_exported() {
    let (_d, root, bk) = setup("invalid");
    import(&root, &bk, now()).unwrap();
    edit(&root, PC_A1, "稅額: 6000", "稅額: 12.345");
    edit(&root, PC_A1, "銷售額: 120000", "銷售額: 十二萬");
    edit(&root, PC_A1, "\n繳稅日: \"\"", "\n繳稅日: 2026-02-30");
    edit(&root, PC_A1, "已繳稅: false", "已繳稅: 大概");
    edit(&root, PC_A1, "收發票狀態: \"已收到\"", "收發票狀態: 不存在的狀態");
    edit(&root, PC_A1, "款項已確認: false", "款項已確認: true"); // still exported
    edit(&root, PC_A1, "| 登記規費 | 1000 | 代墊 | fee_x |\n", "| 登記規費 | 1000 | 代墊 | fee_x |\n| 郵資 | 80 |  |  |\n");
    edit(&root, PC_A2, "記帳費: 3000", "記帳費: 1,23");
    edit(&root, CASE, "狀態: \"進行中\"", "狀態: 擱置");
    let rep = export(&root, now()).unwrap();
    assert_eq!(json!(rep.changes), json!([
        {"store": "periodClients", "id": "2026-1::client-a", "field": "billingConfirmed", "old": false, "new": true, "label": "款項已確認"}
    ]));
    let got: Vec<(String, String)> = rep.problems.iter().map(|p| (p.note.clone(), p.field.clone())).collect();
    let want: Vec<(String, String)> = [
        (PC_A1, "收發票狀態"),
        (PC_A1, "銷售額"),
        (PC_A1, "稅額"),
        (PC_A1, "已繳稅"),
        (PC_A1, "繳稅日"),
        (PC_A1, "其他費用 郵資"),
        (PC_A2, "記帳費"),
        (CASE, "案件狀態"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    let mut g = got.clone();
    g.sort();
    let mut w = want.clone();
    w.sort();
    assert_eq!(g, w, "{:?}", rep.problems);
    assert!(rep.problems.iter().any(|p| p.reason.contains("沒有編號")));
    assert!(rep.summary().contains("沒有匯出"));
}

#[test]
fn fee_rows_deleted_renamed_or_missing_section() {
    let (_d, root, bk) = setup("fees");
    import(&root, &bk, now()).unwrap();
    edit(&root, PC_A1, "| 登記規費 | 1000 | 代墊 | fee_x |\n", "");
    edit(&root, PC_A2, "## 收發票備註", "## 收發票說明");
    let rep = export(&root, now()).unwrap();
    assert!(rep.changes.is_empty(), "{:?}", rep.changes);
    assert!(rep.problems.iter().any(|p| p.note == PC_A1 && p.reason.contains("被刪掉")), "{:?}", rep.problems);
    assert!(rep.problems.iter().any(|p| p.note == PC_A2 && p.field == "收發票備註" && p.reason.contains("找不到段落")), "{:?}", rep.problems);
    // a renamed fee: the name is read-only, the amount still goes
    let (_d, root, bk) = setup("fees2");
    import(&root, &bk, now()).unwrap();
    edit(&root, PC_A1, "| 登記規費 | 1000 |", "| 規費 | 900 |");
    let rep = export(&root, now()).unwrap();
    assert_eq!(rep.changes.len(), 1);
    assert_eq!(rep.changes[0]["field"], json!("fee.amount"));
    assert_eq!(rep.changes[0]["new"], json!(900));
    assert!(rep.problems.iter().any(|p| p.reason.contains("唯讀")));
}

#[test]
fn missing_backup_copy_still_exports() {
    let (_d, root, bk) = setup("nocopy");
    import(&root, &bk, now()).unwrap();
    let sha = sha256_hex(&fs::read(&bk).unwrap());
    fs::remove_file(abs(&root, &format!(".sumi/vat/{sha}.taxbackup"))).unwrap();
    edit(&root, PC_A1, "收發票狀態: \"已收到\"", "收發票狀態: 未收到");
    let rep = export(&root, now()).unwrap();
    assert!(rep.problems.is_empty(), "{:?}", rep.problems);
    assert_eq!(rep.changes.len(), 1);
    assert_eq!(rep.changes[0]["new"], json!("st_no"));
    assert!(rep.warnings.iter().any(|w| w.contains("找不到基準備份副本")));
}

#[test]
fn deleted_notes_are_reported_not_deleted() {
    let (_d, root, bk) = setup("deleted");
    import(&root, &bk, now()).unwrap();
    fs::remove_file(abs(&root, CAL)).unwrap();
    let rep = export(&root, now()).unwrap();
    assert_eq!(rep.deleted, vec![CAL.to_string()]);
    assert!(rep.changes.is_empty());
    assert!(rep.summary().contains("被刪除"));
}

#[test]
fn unicode_and_crlf_notes() {
    let (_d, root, bk) = setup("crlf");
    import(&root, &bk, now()).unwrap();
    // an untouched note saved with CRLF and a BOM by another editor: no change
    let t = read(&root, CL_B);
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(t.replace('\n', "\r\n").as_bytes());
    fs::write(abs(&root, CL_B), bytes).unwrap();
    // an edited CRLF note with emoji and full-width text
    let t = read(&root, PC_A1).replace("## 本期補充事項\n本期補充\n", "## 本期補充事項\n🧾 發票已到，謝謝！\n第二行（全形）\n\n\n");
    fs::write(abs(&root, PC_A1), t.replace('\n', "\r\n")).unwrap();
    let rep = export(&root, now()).unwrap();
    assert!(rep.problems.is_empty(), "{:?}", rep.problems);
    assert_eq!(json!(rep.changes), json!([
        {"store": "periodClients", "id": "2026-1::client-a", "field": "notes", "old": "本期補充", "new": "🧾 發票已到，謝謝！\n第二行（全形）", "label": "本期補充事項"}
    ]));
    // a CRLF re-save counts as an edit for re-import (bytes differ), so it is kept
    let rep = import(&root, &bk, now()).unwrap();
    assert!(rep.skipped.contains(&CL_B.to_string()));
}

#[test]
fn hostile_backups_are_rejected() {
    let bad = |v: &str| parse_backup(v.as_bytes().to_vec()).err().unwrap_or_else(|| panic!("accepted {v:.80}"));
    // nesting far beyond serde's limit, and beyond ours
    let deep = format!("{{\"backupVersion\":12,\"data\":{{\"x\":{}{}}}}}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(bad(&deep).contains("巢狀"));
    let deep70 = format!("{{\"backupVersion\":12,\"data\":{{\"x\":{}{}}}}}", "[".repeat(70), "]".repeat(70));
    assert!(bad(&deep70).contains("巢狀"));
    assert!(bad(r#"{"backupVersion":13,"data":{}}"#).contains("更新墨記"));
    bad(r#"{"backupVersion":0,"data":{}}"#);
    bad(r#"{"backupVersion":"abc","data":{}}"#);
    bad(r#"{"data":{}}"#);
    bad(r#"{"backupVersion":12}"#);
    bad(r#"{"backupVersion":12,"data":[]}"#);
    bad(r#"[1,2,3]"#);
    bad("not json at all");
    bad("");
    bad(r#"{"backupVersion":12,"data":{"clients":{"id":"x"}}}"#);
    bad(r#"{"backupVersion":12,"data":{"clients":[1]}}"#);
    bad(r#"{"backupVersion":12,"data":{"clients":[{"id":5}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"clients":[{"id":"<script>"}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"clients":[{"id":"a\"b"}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"clients":[{"id":"a\u0000b"}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"clients":[{"id":"a"},{"id":"a"}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"periodClients":[{"id":"a","fees":"x"}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"periodClients":[{"id":"a","fees":[{"id":"'x"}]}]}}"#);
    bad(r#"{"backupVersion":12,"data":{"periodClients":[{"id":"a","periodId":"<p>"}]}}"#);
    // versions 1..=12 are fine, also as a string
    assert!(parse_backup(br#"{"backupVersion":1,"data":{}}"#.to_vec()).is_ok());
    assert!(parse_backup(br#"{"backupVersion":"12","data":{}}"#.to_vec()).is_ok());
    // a UTF-8 BOM is fine, the copy keeps it
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(br#"{"backupVersion":12,"data":{}}"#);
    assert_eq!(parse_backup(with_bom.clone()).unwrap().raw, with_bom);
    // size limit
    let d = tmp("size");
    let p = d.join("big.taxbackup");
    fs::write(&p, br#"{"backupVersion":12,"data":{}}"#).unwrap();
    assert!(load_backup_limited(&p, 10).err().unwrap().contains("太大"));
    assert!(load_backup_limited(&p, 1000).is_ok());
    assert!(load_backup(&d).is_err(), "a folder is not a backup");
}

#[test]
fn proto_keys_and_path_traversal_are_harmless() {
    let d = tmp("proto");
    let mut b = fixture();
    b["__proto__"] = json!({"polluted": true});
    b["data"]["__proto__"] = json!([{"id": "x"}]);
    b["data"]["clients"].as_array_mut().unwrap().push(json!({"id": "__proto__", "code": "../..", "name": "../../evil", "__proto__": {"a": 1}, "constructor": "x"}));
    b["data"]["clients"].as_array_mut().unwrap().push(json!({"id": "c-con", "code": "", "name": "CON"}));
    b["data"]["clients"].as_array_mut().unwrap().push(json!({"id": "c-dup", "code": "0001", "name": "合成測試客戶甲"}));
    b["data"]["calendarNotes"].as_array_mut().unwrap().push(json!({"id": "cal_2", "date": "../../..", "content": "C:\\Windows\\x\n..\\..\\y"}));
    b["data"]["cases"].as_array_mut().unwrap().push(json!({"id": "../../case", "title": "/etc/passwd", "status": "pending"}));
    let bk = write_backup(&d, "b.taxbackup", &b);
    let root = d.join("vault");
    let rep = import(&root, &bk, now()).unwrap();
    assert_eq!(rep.created.len(), 14, "{:?}", rep.created);
    for p in &rep.created {
        assert!(managed_path_ok(p), "{p}");
        let f = abs(&root, p).canonicalize().unwrap();
        assert!(f.starts_with(root.canonicalize().unwrap().join(ROOT)), "{p}");
    }
    assert!(abs(&root, "營業稅工作台/客戶/evil.md").is_file(), "{:?}", rep.created);
    assert!(abs(&root, "營業稅工作台/客戶/CON_.md").is_file(), "{:?}", rep.created);
    assert!(abs(&root, "營業稅工作台/客戶/0001 合成測試客戶甲 (2).md").is_file(), "duplicate names get a suffix");
    // nothing escaped the vault
    assert!(!d.join("evil.md").exists() && !d.join("case").exists());
    assert!(export(&root, now()).unwrap().changes.is_empty());
    // sanitising
    assert_eq!(sanitize_name("../x"), "x");
    assert_eq!(sanitize_name("a/b\\c:d*e?f\"g<h>i|j#k^l[m]n"), "a b c d e f g h i j k l m n");
    assert_eq!(sanitize_name("  ...  "), "未命名");
    assert_eq!(sanitize_name("nul"), "nul_");
    assert_eq!(sanitize_name(&"長".repeat(200)).chars().count(), 80);
}

#[test]
fn hostile_manifest_paths_are_ignored() {
    let (_d, root, bk) = setup("manifest");
    import(&root, &bk, now()).unwrap();
    let mut m: Value = serde_json::from_slice(&fs::read(abs(&root, MANIFEST_FILE)).unwrap()).unwrap();
    let entry = m["notes"][CAL].clone();
    for p in ["../evil.md", "營業稅工作台/../../evil.md", "營業稅工作台/a\\..\\b.md", "營業稅工作台/C:x.md", "other/x.md"] {
        m["notes"][p] = entry.clone();
    }
    m["notes"]["營業稅工作台/x.md"] = json!({"store": "nope", "id": "x", "generatedHash": "0"});
    fs::write(abs(&root, MANIFEST_FILE), serde_json::to_vec(&m).unwrap()).unwrap();
    let loaded = load_manifest(&root).unwrap().unwrap();
    assert_eq!(loaded.notes.len(), 9);
    // a broken manifest stops the import instead of duplicating every note
    fs::write(abs(&root, MANIFEST_FILE), b"{oops").unwrap();
    assert!(import(&root, &bk, now()).unwrap_err().contains("損毀"));
    assert!(export(&root, now()).is_err());
}

#[test]
fn export_needs_an_import_first() {
    let d = tmp("first");
    assert!(export(&d.join("vault"), now()).unwrap_err().contains("還沒有匯入"));
}

#[test]
fn amounts_parse_strictly() {
    assert_eq!(parse_amount(""), Ok(None));
    assert_eq!(parse_amount(" 1234 "), Ok(Some(123400)));
    assert_eq!(parse_amount("1,234"), Ok(Some(123400)));
    assert_eq!(parse_amount("1,234,567.5"), Ok(Some(123456750)));
    assert_eq!(parse_amount("-1,200"), Ok(Some(-120000)));
    assert_eq!(parse_amount("0.05"), Ok(Some(5)));
    assert_eq!(parse_amount("007"), Ok(Some(700)));
    assert_eq!(parse_amount("999999999999.99"), Ok(Some(99_999_999_999_999)));
    for bad in ["1.234", "12,34", "1,2345", ",123", "1.", ".5", "1e3", "１２３", "--1", "+1", "1 000", "abc", "1000000000000", "NaN"] {
        assert!(parse_amount(bad).is_err(), "{bad}");
    }
    assert_eq!(amount_text(Some(123450)), "1234.5");
    assert_eq!(amount_text(Some(-5)), "-0.05");
    assert_eq!(amount_json(Some(123450)), json!(1234.5));
    assert_eq!(cents_of(Some(&json!("1,000"))), Some(100000));
    assert_eq!(cents_of(Some(&json!(0.1))), Some(10));
}

#[test]
fn front_matter_reader() {
    let t = "---\na: \"x\\\"y\" # c\nb: plain # comment\nc: 'it''s'\nd: |\n  l1\n  l2\ne:\nf: \"\"\n---\nbody";
    let (kv, end) = read_front(t).unwrap();
    let get = |k: &str| kv.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.as_str());
    assert_eq!(get("a"), Some("x\"y"));
    assert_eq!(get("b"), Some("plain"));
    assert_eq!(get("c"), Some("it's"));
    assert_eq!(get("d"), Some("l1\nl2"));
    assert_eq!(get("e"), Some(""));
    assert_eq!(get("f"), Some(""));
    assert_eq!(&t[end..], "body");
    assert!(read_front("no front matter").is_none());
    assert!(read_front("---\nunterminated: 1\n").is_none());
}

/// Writes the fixture backup and an edited change file to $SUMI_INTEROP_OUT so the
/// workbench's own validator can check them (run with --ignored).
#[test]
#[ignore]
fn interop_dump_for_workbench() {
    let out = PathBuf::from(std::env::var("SUMI_INTEROP_OUT").expect("SUMI_INTEROP_OUT"));
    fs::create_dir_all(&out).unwrap();
    let (_d, root, bk) = setup("interop");
    import(&root, &bk, now()).unwrap();
    edit(&root, PC_A1, "稅額: 6000\n", "稅額: 6,500\n");
    edit(&root, PC_A1, "銷售額: 120000\n", "銷售額: 130000\n");
    edit(&root, PC_A1, "記帳費: 3000\n", "記帳費: 3500\n");
    edit(&root, PC_A1, "| 登記規費 | 1000 |", "| 登記規費 | 1200 |");
    edit(&root, PC_A1, "收發票狀態: \"已收到\"", "收發票狀態: \"部分收到\"");
    edit(&root, PC_A1, "款項已確認: false", "款項已確認: true");
    edit(&root, PC_A1, "法定繳款日: \"\"", "法定繳款日: 2026-03-31");
    edit(&root, PC_A1, "本期補充\n", "本期補充\n墨記新增的一行\n");
    edit(&root, CL_A, "測試市測試路1號", "測試市測試路2號");
    edit(&root, CASE, "狀態: \"進行中\"", "狀態: \"已完成\"");
    edit(&root, CAL, "確認發票", "確認發票與收據");
    let (file, _rep) = build_changes(&root, now()).unwrap();
    fs::copy(&bk, out.join("base.taxbackup")).unwrap();
    fs::write(out.join("changes.json"), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
}
