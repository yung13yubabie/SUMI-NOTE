//! Round trip with 營業稅工作台 (the offline VAT workbench).
//!
//! 「匯入營業稅工作台備份」 turns a `.taxbackup` file into notes under
//! `營業稅工作台/`, keeps a byte-exact copy of the backup and a manifest in
//! `.sumi/vat/`. 「匯出變更給營業稅工作台」 reads those notes back, compares
//! them with the manifest snapshot and writes a `.sumichanges.json` file the
//! workbench can preview and apply. Contract: vat-sync-spec.md (v1).

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::vault;

/// Folder (inside the vault) that holds every generated note.
pub const ROOT: &str = "營業稅工作台";
/// Where 墨記 keeps the backup copies and the manifest (hidden from the file tree).
pub const STATE_DIR: &str = ".sumi/vat";
pub const MANIFEST_FILE: &str = ".sumi/vat/manifest.json";
pub const LOG_NOTE: &str = "營業稅工作台/匯入紀錄.md";
pub const EXPORT_DIR: &str = "營業稅工作台/匯出";

/// Largest backup we read (the workbench's full backups are a few MB).
pub const MAX_BACKUP_BYTES: u64 = 50 * 1024 * 1024;
/// Deepest JSON nesting we accept (real backups are < 10 levels).
pub const MAX_DEPTH: usize = 64;
/// Newest backup format this version understands.
pub const MAX_BACKUP_VERSION: i64 = 12;

/// Field names on the workbench side that may still change: keep them here.
pub const CASE_TEXT_FIELD: &str = "note";
pub const CASE_TITLE_FIELD: &str = "title";
pub const CALENDAR_TEXT_FIELD: &str = "content";
pub const CALENDAR_DATE_FIELD: &str = "date";
/// Case status ids and their names in the workbench (cases-ui.js).
pub const CASE_STATUSES: &[(&str, &str)] = &[("pending", "待處理"), ("inProgress", "進行中"), ("done", "已完成"), ("cancelled", "已取消")];
/// The fee name the workbench treats as the bookkeeping fee.
pub const BOOKKEEPING_FEE_NAME: &str = "記帳費";

const STORES_CHECKED: &[&str] = &["clients", "periods", "periodClients", "settings", "cases", "calendarNotes", "contracts", "notifications"];

// ---------------------------------------------------------------- small helpers

pub fn sha256_hex(data: &[u8]) -> String {
    let d = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in d {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// An id from the workbench: a short string with nothing that could break
/// markup or a file name.
pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= 256 && !s.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '\''))
}

/// A safe file name stem (no `\/:*?"<>|#^[]`, no leading/trailing dots or
/// spaces, not a Windows reserved name, at most 80 characters).
pub fn sanitize_name(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']') { ' ' } else { c })
        .collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out = out.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if out.chars().count() > 80 {
        out = out.chars().take(80).collect::<String>().trim_end_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    }
    if out.is_empty() {
        out = "未命名".into();
    }
    if vault::invalid_note_name(&out).is_some() {
        out = format!("{out}_");
        if vault::invalid_note_name(&out).is_some() {
            out = "未命名".into();
        }
    }
    out
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn get<'a>(rec: &'a Value, k: &str) -> Option<&'a Value> {
    rec.as_object().and_then(|o| o.get(k))
}

fn s(rec: &Value, k: &str) -> String {
    text_of(get(rec, k))
}

/// Multi-line text as stored in a note: `\n` line ends, no trailing newlines.
pub fn norm_text(t: &str) -> String {
    t.replace("\r\n", "\n").replace('\r', "\n").trim_end_matches('\n').to_string()
}

const MAX_CENTS: i64 = 99_999_999_999_999; // 999,999,999,999.99

/// Parse an amount typed in a note: "", "1234", "-1,234", "1234.5".
pub fn parse_amount(raw: &str) -> Result<Option<i64>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t),
    };
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    let int_ok = if int.contains(',') {
        let groups: Vec<&str> = int.split(',').collect();
        !groups[0].is_empty()
            && groups[0].len() <= 3
            && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_digit()))
            && groups[1..].iter().all(|g| g.len() == 3)
    } else {
        !int.is_empty() && int.chars().all(|c| c.is_ascii_digit())
    };
    let frac_ok = frac.is_none_or(|f| !f.is_empty() && f.len() <= 2 && f.chars().all(|c| c.is_ascii_digit()));
    if !int_ok || !frac_ok {
        return Err(format!("「{t}」不是有效的金額（例：1234、1,234、1234.5，最多兩位小數）"));
    }
    let digits: String = int.chars().filter(|c| *c != ',').collect();
    let whole: i64 = digits.trim_start_matches('0').parse::<i64>().or_else(|_| if digits.chars().all(|c| c == '0') { Ok(0) } else { Err(()) }).map_err(|_| format!("「{t}」超出金額範圍"))?;
    let f = frac.unwrap_or("");
    let cents_part: i64 = if f.is_empty() { 0 } else if f.len() == 1 { f.parse::<i64>().unwrap() * 10 } else { f.parse::<i64>().unwrap() };
    let cents = whole.checked_mul(100).and_then(|w| w.checked_add(cents_part)).filter(|c| *c <= MAX_CENTS).ok_or_else(|| format!("「{t}」超出金額範圍"))?;
    Ok(Some(if neg { -cents } else { cents }))
}

/// A stored amount (number, numeric string, "" or null) in cents.
fn cents_of(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.checked_mul(100).filter(|c| c.abs() <= MAX_CENTS)
            } else {
                let f = n.as_f64()?;
                let c = (f * 100.0).round();
                if !f.is_finite() || c.abs() > MAX_CENTS as f64 || (f * 100.0 - c).abs() > 1e-6 {
                    None
                } else {
                    Some(c as i64)
                }
            }
        }
        Some(Value::String(s)) => parse_amount(s).ok().flatten(),
        _ => None,
    }
}

fn amount_json(c: Option<i64>) -> Value {
    match c {
        None => json!(""),
        Some(c) if c % 100 == 0 => json!(c / 100),
        Some(c) => json!(c as f64 / 100.0),
    }
}

fn amount_text(c: Option<i64>) -> String {
    match c {
        None => String::new(),
        Some(c) if c % 100 == 0 => (c / 100).to_string(),
        Some(c) => {
            let s = format!("{}{}.{:02}", if c < 0 { "-" } else { "" }, (c.abs()) / 100, c.abs() % 100);
            s.trim_end_matches('0').to_string()
        }
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
        _ => false,
    }
}

pub fn valid_date(s: &str) -> bool {
    s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/// A JSON string literal, which is also a valid YAML double-quoted scalar.
fn yq(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

// ---------------------------------------------------------------- backup

pub struct Backup {
    pub raw: Vec<u8>,
    pub sha256: String,
    pub version: i64,
    pub app_version: String,
    pub exported_at: String,
    pub kind: String,
    pub root: Value,
}

impl Backup {
    pub fn store(&self, name: &str) -> &[Value] {
        match self.root.get("data").and_then(|d| d.get(name)) {
            Some(Value::Array(a)) => a,
            _ => &[],
        }
    }
    fn settings(&self) -> Option<&Value> {
        let all = self.store("settings");
        all.iter().find(|x| s(x, "id") == "main").or_else(|| all.iter().find(|x| get(x, "receiptStatuses").is_some())).or(all.first())
    }
    /// (id, name) of every receipt status, in the workbench's order.
    pub fn receipt_statuses(&self) -> Vec<(String, String)> {
        let Some(Value::Array(list)) = self.settings().and_then(|st| get(st, "receiptStatuses")) else { return Vec::new() };
        list.iter().filter_map(|x| {
            let id = s(x, "id");
            valid_id(&id).then(|| (id, s(x, "name").trim().to_string()))
        }).collect()
    }
    fn roc(&self) -> bool {
        self.settings().is_some_and(|st| s(st, "dateMode") == "roc")
    }
}

fn depth_ok(v: &Value, d: usize) -> bool {
    if d > MAX_DEPTH {
        return false;
    }
    match v {
        Value::Array(a) => a.iter().all(|x| depth_ok(x, d + 1)),
        Value::Object(o) => o.values().all(|x| depth_ok(x, d + 1)),
        _ => true,
    }
}

/// Read and check a backup file.
pub fn load_backup(path: &Path) -> Result<Backup, String> {
    load_backup_limited(path, MAX_BACKUP_BYTES)
}

pub fn load_backup_limited(path: &Path, limit: u64) -> Result<Backup, String> {
    let meta = fs::metadata(path).map_err(|e| format!("無法讀取備份檔：{e}"))?;
    if !meta.is_file() {
        return Err("選取的不是檔案".into());
    }
    if meta.len() > limit {
        return Err(format!("備份檔太大（{} MB）；墨記最多讀取 {} MB", meta.len() / 1024 / 1024, limit / 1024 / 1024));
    }
    let raw = fs::read(path).map_err(|e| format!("無法讀取備份檔：{e}"))?;
    if raw.len() as u64 > limit {
        return Err("備份檔太大".into());
    }
    parse_backup(raw)
}

fn id_problem(store: &str, i: usize, what: &str) -> String {
    format!("備份資料有問題：{store} 第 {} 筆的{what}", i + 1)
}

/// Check a backup's bytes. Never panics on hostile input.
pub fn parse_backup(raw: Vec<u8>) -> Result<Backup, String> {
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&raw);
    let root: Value = serde_json::from_slice(body).map_err(|e| {
        if e.to_string().contains("recursion limit") {
            "這不是可辨識的營業稅工作台備份檔（資料巢狀太深）".to_string()
        } else {
            format!("這不是可辨識的營業稅工作台備份檔（JSON 格式錯誤：第 {} 行）", e.line())
        }
    })?;
    if !depth_ok(&root, 0) {
        return Err("這不是可辨識的營業稅工作台備份檔（資料巢狀太深）".into());
    }
    let Some(obj) = root.as_object() else { return Err("這不是可辨識的營業稅工作台備份檔".into()) };
    let version = match obj.get("backupVersion") {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e9).map(|f| f as i64)),
        Some(Value::String(t)) => t.trim().parse::<i64>().ok(),
        _ => None,
    }
    .ok_or("這不是可辨識的營業稅工作台備份檔（沒有 backupVersion）")?;
    if version > MAX_BACKUP_VERSION {
        return Err(format!("這份備份是較新的格式（版本 {version}），這版墨記只認得到版本 {MAX_BACKUP_VERSION}。請更新墨記後再匯入。"));
    }
    if version < 1 {
        return Err(format!("備份版本 {version} 無效"));
    }
    let Some(data) = obj.get("data").and_then(|d| d.as_object()) else { return Err("備份檔沒有 data 資料".into()) };
    for store in STORES_CHECKED {
        let Some(v) = data.get(*store) else { continue };
        let Some(list) = v.as_array() else { return Err(format!("備份資料有問題：{store} 不是清單")) };
        let mut seen = HashSet::new();
        for (i, rec) in list.iter().enumerate() {
            let Some(o) = rec.as_object() else { return Err(id_problem(store, i, "格式不是物件")) };
            let id = match o.get("id") {
                Some(Value::String(id)) => id.clone(),
                Some(Value::Number(n)) if *store == "settings" => n.to_string(),
                None if *store == "settings" => String::new(),
                _ => return Err(id_problem(store, i, "編號（id）不是文字")),
            };
            if *store != "settings" {
                if !valid_id(&id) {
                    return Err(id_problem(store, i, "編號（id）含有不允許的字元"));
                }
                if !seen.insert(id.clone()) {
                    return Err(id_problem(store, i, "編號（id）重複"));
                }
            }
            for k in ["periodId", "clientId"] {
                match o.get(k) {
                    None | Some(Value::Null) => {}
                    Some(Value::String(x)) if x.is_empty() || valid_id(x) => {}
                    _ => return Err(id_problem(store, i, &format!("{k} 無效"))),
                }
            }
            for k in ["fees", "payments", "receiptStatuses"] {
                match o.get(k) {
                    None | Some(Value::Null) => {}
                    Some(Value::Array(a)) => {
                        for x in a {
                            let Some(xo) = x.as_object() else { return Err(id_problem(store, i, &format!("{k} 格式錯誤"))) };
                            match xo.get("id") {
                                None | Some(Value::Null) => {}
                                Some(Value::String(fid)) if fid.is_empty() || valid_id(fid) => {}
                                _ => return Err(id_problem(store, i, &format!("{k} 的編號無效"))),
                            }
                        }
                    }
                    _ => return Err(id_problem(store, i, &format!("{k} 不是清單"))),
                }
            }
        }
    }
    let sha256 = sha256_hex(&raw);
    Ok(Backup {
        sha256,
        version,
        app_version: text_of(obj.get("appVersion")),
        exported_at: text_of(obj.get("exportedAt")),
        kind: text_of(obj.get("kind")),
        root,
        raw,
    })
}

// ---------------------------------------------------------------- note model

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Amount,
    Bool,
    Date,
    Text,
    /// receiptStatusId, shown by name
    Status,
    /// case status id, shown by name
    CaseStatus,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Front(&'static str),
    Section(&'static str),
    /// everything after the front matter
    Body,
}

#[derive(Clone, Copy, Debug)]
pub struct FieldSpec {
    pub field: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub place: Place,
}

const fn f(field: &'static str, label: &'static str, kind: Kind, place: Place) -> FieldSpec {
    FieldSpec { field, label, kind, place }
}

pub const H_RECEIPT_NOTE: &str = "## 收發票備註";
pub const H_PERIOD_NOTES: &str = "## 本期補充事項";
pub const H_FEES: &str = "## 其他費用";
pub const H_PAYMENTS: &str = "## 收款紀錄（唯讀）";
pub const H_LEDGER: &str = "## 帳款（唯讀，工作台計算）";
pub const H_CLIENT_NOTE: &str = "## 備註";
pub const H_CLIENT_PERIODS: &str = "## 各期紀錄（唯讀）";
pub const H_CASE_TEXT: &str = "## 說明";
pub const H_CONTRACT_NOTE: &str = "## 備註（唯讀）";

pub const PERIOD_FIELDS: &[FieldSpec] = &[
    f("receiptStatusId", "收發票狀態", Kind::Status, Place::Front("收發票狀態")),
    f("appointmentDate", "預約收發票日", Kind::Date, Place::Front("預約收發票日")),
    f("salesRevenue214", "銷售額", Kind::Amount, Place::Front("銷售額")),
    f("taxAmount", "稅額", Kind::Amount, Place::Front("稅額")),
    f("bookkeepingFee", "記帳費", Kind::Amount, Place::Front("記帳費")),
    f("billingConfirmed", "款項已確認", Kind::Bool, Place::Front("款項已確認")),
    f("plannedTaxPayDate", "預計繳稅日", Kind::Date, Place::Front("預計繳稅日")),
    f("dueDateOverride", "法定繳款日", Kind::Date, Place::Front("法定繳款日")),
    f("taxPaid", "已繳稅", Kind::Bool, Place::Front("已繳稅")),
    f("taxPaidDate", "繳稅日", Kind::Date, Place::Front("繳稅日")),
    f("taxPaidAmount", "繳稅金額", Kind::Amount, Place::Front("繳稅金額")),
    f("carryInvoiceForward", "跨期帶發票", Kind::Bool, Place::Front("跨期帶發票")),
    f("priorCarryInvoiceHandled", "前期發票已處理", Kind::Bool, Place::Front("前期發票已處理")),
    f("caseClosed", "本期完成", Kind::Bool, Place::Front("本期完成")),
    f("notApplicable", "本期不適用", Kind::Bool, Place::Front("本期不適用")),
    f("notApplicableReason", "不適用原因", Kind::Text, Place::Front("不適用原因")),
    f("receiptNote", "收發票備註", Kind::Text, Place::Section(H_RECEIPT_NOTE)),
    f("notes", "本期補充事項", Kind::Text, Place::Section(H_PERIOD_NOTES)),
];
const PERIOD_HEADINGS: &[&str] = &[H_RECEIPT_NOTE, H_PERIOD_NOTES, H_FEES, H_PAYMENTS, H_LEDGER];

pub const CLIENT_FIELDS: &[FieldSpec] = &[
    f("address", "地址", Kind::Text, Place::Front("地址")),
    f("bookkeepingFee", "記帳費", Kind::Amount, Place::Front("記帳費")),
    f("note", "客戶備註", Kind::Text, Place::Section(H_CLIENT_NOTE)),
];
const CLIENT_HEADINGS: &[&str] = &[H_CLIENT_NOTE, H_CLIENT_PERIODS];

pub const CASE_FIELDS: &[FieldSpec] = &[
    f("status", "案件狀態", Kind::CaseStatus, Place::Front("狀態")),
    f("dueDate", "到期日", Kind::Date, Place::Front("到期日")),
    f(CASE_TEXT_FIELD, "案件說明", Kind::Text, Place::Section(H_CASE_TEXT)),
];
const CASE_HEADINGS: &[&str] = &[H_CASE_TEXT];

pub const CALENDAR_FIELDS: &[FieldSpec] = &[
    f(CALENDAR_DATE_FIELD, "日期", Kind::Date, Place::Front("日期")),
    f(CALENDAR_TEXT_FIELD, "記事內容", Kind::Text, Place::Body),
];

fn specs_for(store: &str) -> (&'static [FieldSpec], &'static [&'static str]) {
    match store {
        "periodClients" => (PERIOD_FIELDS, PERIOD_HEADINGS),
        "clients" => (CLIENT_FIELDS, CLIENT_HEADINGS),
        "cases" => (CASE_FIELDS, CASE_HEADINGS),
        "calendarNotes" => (CALENDAR_FIELDS, &[]),
        _ => (&[], &[]),
    }
}

/// Status lists used to show / read ids by name.
pub struct Names {
    pub receipt: Vec<(String, String)>,
}

impl Names {
    fn receipt_name(&self, id: &str) -> String {
        self.receipt.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| id.to_string())
    }
}

fn case_status_name(id: &str) -> String {
    CASE_STATUSES.iter().find(|(i, _)| *i == id).map(|(_, n)| n.to_string()).unwrap_or_else(|| id.to_string())
}

/// The snapshot value of a field, normalised (what `old` will be).
fn normalize(kind: Kind, v: Option<&Value>) -> Value {
    match kind {
        Kind::Amount => amount_json(cents_of(v)),
        Kind::Bool => json!(truthy(v)),
        Kind::Date => json!(text_of(v).trim()),
        Kind::Text => json!(norm_text(&text_of(v))),
        Kind::Status | Kind::CaseStatus => json!(text_of(v)),
    }
}

/// How a snapshot value is written in the note (before YAML quoting).
fn display(kind: Kind, v: &Value, names: &Names) -> String {
    match kind {
        Kind::Amount => amount_text(cents_of(Some(v))),
        Kind::Bool => if v.as_bool().unwrap_or(false) { "true".into() } else { "false".into() },
        Kind::Date | Kind::Text => v.as_str().unwrap_or("").to_string(),
        Kind::Status => names.receipt_name(v.as_str().unwrap_or("")),
        Kind::CaseStatus => case_status_name(v.as_str().unwrap_or("")),
    }
}

fn front_line(key: &str, kind: Kind, shown: &str) -> String {
    let val = match kind {
        Kind::Bool => shown.to_string(),
        Kind::Amount if !shown.is_empty() => shown.to_string(),
        Kind::Date if valid_date(shown) => shown.to_string(),
        _ => yq(shown),
    };
    format!("{key}: {val}\n")
}

/// Parse a value typed in the note back into workbench terms.
fn parse_value(kind: Kind, raw: &str, base: &Value, names: &Names) -> Result<Value, String> {
    let t = raw.trim();
    match kind {
        Kind::Amount => parse_amount(t).map(amount_json),
        Kind::Bool => match t.to_lowercase().as_str() {
            "true" | "是" | "yes" => Ok(json!(true)),
            "false" | "否" | "no" | "" => Ok(json!(false)),
            _ => Err(format!("「{t}」不是 true 或 false")),
        },
        Kind::Date => {
            if t.is_empty() || valid_date(t) {
                Ok(json!(t))
            } else {
                Err(format!("「{t}」不是有效的日期（格式 YYYY-MM-DD，或留空 \"\"）"))
            }
        }
        Kind::Text => Ok(json!(norm_text(raw))),
        Kind::Status => {
            if t.is_empty() {
                return Ok(json!(""));
            }
            if let Some((id, _)) = names.receipt.iter().find(|(_, n)| n == t) {
                return Ok(json!(id));
            }
            if base.as_str() == Some(t) || names.receipt.iter().any(|(i, _)| i == t) {
                return Ok(json!(t));
            }
            let all: Vec<&str> = names.receipt.iter().map(|(_, n)| n.as_str()).collect();
            Err(format!("找不到收發票狀態「{t}」（可用：{}）", all.join("、")))
        }
        Kind::CaseStatus => {
            if let Some((id, _)) = CASE_STATUSES.iter().find(|(i, n)| *n == t || *i == t) {
                return Ok(json!(id));
            }
            if base.as_str() == Some(t) {
                return Ok(json!(t));
            }
            let all: Vec<&str> = CASE_STATUSES.iter().map(|(_, n)| *n).collect();
            Err(format!("找不到案件狀態「{t}」（可用：{}）", all.join("、")))
        }
    }
}

// ---------------------------------------------------------------- sections & tables

/// A user line that equals one of our headings gets a backslash so the note
/// still parses; `section_of` removes it again.
fn escape_section(text: &str, headings: &[&str]) -> String {
    text.split('\n').map(|l| if headings.contains(&l.trim_end()) { format!("\\{l}") } else { l.to_string() }).collect::<Vec<_>>().join("\n")
}

fn unescape_line(l: &str, headings: &[&str]) -> String {
    match l.strip_prefix('\\') {
        Some(rest) if headings.contains(&rest.trim_end()) => rest.to_string(),
        _ => l.to_string(),
    }
}

/// The text under `heading` up to the next of our headings; None if missing.
pub fn section_of(body: &str, heading: &str, headings: &[&str]) -> Option<String> {
    let lines: Vec<&str> = body.split('\n').collect();
    let start = lines.iter().position(|l| l.trim_end() == heading)?;
    let mut out = Vec::new();
    for l in &lines[start + 1..] {
        let t = l.trim_end();
        if headings.contains(&t) {
            break;
        }
        out.push(unescape_line(l, headings));
    }
    Some(norm_text(&out.join("\n")))
}

fn cell(s: &str) -> String {
    let t = s.replace("\r\n", "\n").replace('|', "\\|").replace('\n', "<br>");
    if t.trim().is_empty() { String::new() } else { t }
}

fn uncell(s: &str) -> String {
    s.trim().replace("<br>", "\n").replace("\\|", "|")
}

/// Split a markdown table row into cells (respecting `\|`).
fn row_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            cur.push_str("\\|");
            chars.next();
        } else if c == '|' {
            cells.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        cells.push(cur);
    }
    cells
}

// ---------------------------------------------------------------- front matter (our own reader)

/// The front matter keys and their (unquoted) values, and where the body starts.
pub fn read_front(text: &str) -> Option<(Vec<(String, String)>, usize)> {
    let rest = text.strip_prefix("---\n")?;
    let mut pos = 4;
    let mut lines: Vec<&str> = Vec::new();
    let mut end = None;
    for line in rest.split_inclusive('\n') {
        let t = line.trim_end();
        if t == "---" || t == "..." {
            end = Some(pos + line.len());
            break;
        }
        lines.push(line.trim_end_matches('\n'));
        pos += line.len();
    }
    let end = end?;
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') || line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let key = k.trim().trim_matches('"').trim_matches('\'').to_string();
        let v = v.trim();
        // continuation lines (indented)
        let mut cont = Vec::new();
        while i < lines.len() && (lines[i].starts_with(' ') || lines[i].starts_with('\t') || lines[i].trim().is_empty()) {
            cont.push(lines[i]);
            i += 1;
        }
        while cont.last().is_some_and(|l| l.trim().is_empty()) {
            cont.pop();
        }
        let value = if v.starts_with('"') {
            let full = std::iter::once(v.to_string()).chain(cont.iter().map(|l| l.trim().to_string())).collect::<Vec<_>>().join(" ");
            dq(&full).unwrap_or(full)
        } else if v.starts_with('\'') {
            let full = std::iter::once(v.to_string()).chain(cont.iter().map(|l| l.trim().to_string())).collect::<Vec<_>>().join(" ");
            sq(&full).unwrap_or(full)
        } else if v == "|" || v == "|-" || v == "|+" || v == ">" || v == ">-" {
            let indent = cont.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
            let parts: Vec<String> = cont.iter().map(|l| if l.len() >= indent { l[indent..].to_string() } else { String::new() }).collect();
            if v.starts_with('>') { parts.join(" ") } else { parts.join("\n") }
        } else {
            let plain = strip_comment(v);
            std::iter::once(plain.to_string()).chain(cont.iter().map(|l| strip_comment(l.trim()).to_string())).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
        };
        if !out.iter().any(|(k, _)| *k == key) {
            out.push((key, value));
        }
    }
    Some((out, end))
}

fn strip_comment(v: &str) -> &str {
    match v.find(" #") {
        Some(p) => v[..p].trim_end(),
        None if v.starts_with('#') => "",
        None => v,
    }
}

/// A YAML/JSON double-quoted scalar at the start of `v`.
fn dq(v: &str) -> Option<String> {
    let b = v.as_bytes();
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => {
                let lit = &v[..=i];
                return serde_json::from_str::<String>(lit).ok().or_else(|| Some(lit[1..lit.len() - 1].to_string()));
            }
            _ => i += 1,
        }
    }
    None
}

fn sq(v: &str) -> Option<String> {
    let inner = &v[1..];
    let mut out = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.peek() == Some(&'\'') {
                out.push('\'');
                chars.next();
            } else {
                return Some(out);
            }
        } else {
            out.push(c);
        }
    }
    None
}

// ---------------------------------------------------------------- rendering

type BodyFn = Box<dyn Fn(&Ctx, &str) -> String>;

struct Rendered {
    store: &'static str,
    id: String,
    folder: String,
    stem: String,
    values: Map<String, Value>,
    /// period clients: their client and period label (for the client's list)
    client_id: String,
    plabel: String,
    /// filled in once every path is known
    body: BodyFn,
}

struct Ctx {
    names: Names,
    /// record id → note path (clients, period clients)
    client_path: HashMap<String, String>,
    pc_paths: HashMap<String, Vec<(String, String)>>,
}

fn link(path: &str, label: &str) -> String {
    let target = path.trim_end_matches(".md");
    format!("[[{target}|{}]]", label.replace(['|', '[', ']'], " "))
}

fn header(store_label: &str, id: &str) -> String {
    format!("---\n工作台ID: {}\n類型: {store_label}\n", yq(id))
}

fn fields_front(specs: &[FieldSpec], values: &Map<String, Value>, names: &Names) -> String {
    let mut out = String::new();
    for sp in specs {
        if let Place::Front(k) = sp.place {
            let v = values.get(sp.field).cloned().unwrap_or(Value::Null);
            out.push_str(&front_line(k, sp.kind, &display(sp.kind, &v, names)));
        }
    }
    out
}

fn section(heading: &str, text: &str, headings: &[&str]) -> String {
    let t = escape_section(text, headings);
    if t.is_empty() { format!("{heading}\n\n") } else { format!("{heading}\n{t}\n\n") }
}

const NOTE_HINT: &str = "> [!info] 由「匯入營業稅工作台備份」產生\n> 可以修改上方的屬性（工作台ID、類型、客戶、期別除外）和標題沒有寫「唯讀」的段落，再用「匯出變更給營業稅工作台」帶回工作台。標示唯讀的段落每次匯入都會重新產生。\n\n";

fn client_label(code: &str, name: &str, id: &str) -> String {
    let l = format!("{} {}", code.trim(), name.trim()).trim().to_string();
    if l.is_empty() { id.to_string() } else { l }
}

fn period_label(p: Option<&Value>, period_id: &str, roc: bool) -> String {
    if let Some(p) = p {
        let year = cents_of(get(p, "year")).map(|c| c / 100);
        let slot = cents_of(get(p, "slot")).map(|c| c / 100);
        if let (Some(y), Some(sl)) = (year, slot)
            && (1..=6).contains(&sl)
            && (1..=9999).contains(&y)
        {
            let a = (sl - 1) * 2 + 1;
            let y = if roc && y > 1911 { y - 1911 } else { y };
            return format!("{y}年{a:02}-{:02}月", a + 1);
        }
    }
    if period_id.is_empty() { "未知期別".into() } else { format!("未知期別 {}", sanitize_name(period_id)) }
}

fn render_all(b: &Backup) -> (Vec<Rendered>, Ctx) {
    let names = Names { receipt: b.receipt_statuses() };
    let roc = b.roc();
    let mut out: Vec<Rendered> = Vec::new();
    let clients: HashMap<String, &Value> = b.store("clients").iter().map(|c| (s(c, "id"), c)).collect();
    let periods: HashMap<String, &Value> = b.store("periods").iter().map(|p| (s(p, "id"), p)).collect();
    let sorted = |name: &str| {
        let mut v: Vec<Value> = b.store(name).to_vec();
        v.sort_by_key(|a| s(a, "id"));
        v
    };

    // clients
    for c in sorted("clients") {
        let id = s(&c, "id");
        let mut values = Map::new();
        for sp in CLIENT_FIELDS {
            values.insert(sp.field.into(), normalize(sp.kind, get(&c, sp.field)));
        }
        let (code, name) = (s(&c, "code"), s(&c, "name"));
        let label = client_label(&code, &name, &id);
        let cid = id.clone();
        let vals2 = values.clone();
        out.push(Rendered {
            client_id: String::new(),
            plabel: String::new(),
            store: "clients",
            id: id.clone(),
            folder: format!("{ROOT}/客戶"),
            stem: sanitize_name(&label),
            values,
            body: Box::new(move |ctx: &Ctx, _path: &str| {
                let mut t = header("客戶", &cid);
                t.push_str(&format!("代號: {}\n名稱: {}\n", yq(&code), yq(&name)));
                t.push_str(&fields_front(CLIENT_FIELDS, &vals2, &ctx.names));
                t.push_str("---\n");
                t.push_str(&format!("# {label}\n\n"));
                t.push_str(NOTE_HINT);
                t.push_str(&section(H_CLIENT_NOTE, vals2.get("note").and_then(|v| v.as_str()).unwrap_or(""), CLIENT_HEADINGS));
                t.push_str(H_CLIENT_PERIODS);
                t.push('\n');
                match ctx.pc_paths.get(&cid) {
                    Some(list) if !list.is_empty() => {
                        for (path, plabel) in list {
                            t.push_str(&format!("- {}\n", link(path, plabel)));
                        }
                    }
                    _ => t.push_str("（這份備份沒有這位客戶的各期紀錄）\n"),
                }
                t
            }),
        });
    }

    // period clients
    for pc in sorted("periodClients") {
        let id = s(&pc, "id");
        let period_id = s(&pc, "periodId");
        let period = periods.get(&period_id).copied();
        let plabel = period_label(period, &period_id, roc);
        let client_id = s(&pc, "clientId");
        let client = clients.get(&client_id).copied();
        let snap = get(&pc, "snapshot");
        let pick = |k: &str| {
            let v = snap.map(|x| s(x, k)).unwrap_or_default();
            if v.trim().is_empty() { client.map(|c| s(c, k)).unwrap_or_default() } else { v }
        };
        let clabel = client_label(&pick("code"), &pick("name"), &client_id);
        let mut values = Map::new();
        for sp in PERIOD_FIELDS {
            if sp.field == "bookkeepingFee" {
                continue;
            }
            values.insert(sp.field.into(), normalize(sp.kind, get(&pc, sp.field)));
        }
        let fees: Vec<Value> = match get(&pc, "fees") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let book: Vec<&Value> = fees.iter().filter(|x| s(x, "name").trim() == BOOKKEEPING_FEE_NAME).collect();
        let book_total = if book.is_empty() { None } else { Some(book.iter().map(|x| cents_of(get(x, "amount")).unwrap_or(0)).sum::<i64>()) };
        values.insert("bookkeepingFee".into(), amount_json(book_total));
        let others: Vec<Value> = fees
            .iter()
            .filter(|x| s(x, "name").trim() != BOOKKEEPING_FEE_NAME && valid_id(&s(x, "id")))
            .map(|x| json!({"id": s(x, "id"), "name": s(x, "name"), "amount": amount_json(cents_of(get(x, "amount"))), "note": norm_text(&s(x, "note"))}))
            .collect();
        let no_id_fees: Vec<(String, Option<i64>)> = fees
            .iter()
            .filter(|x| s(x, "name").trim() != BOOKKEEPING_FEE_NAME && !valid_id(&s(x, "id")))
            .map(|x| (s(x, "name"), cents_of(get(x, "amount"))))
            .collect();
        values.insert("fees".into(), Value::Array(others.clone()));
        let payments: Vec<Value> = match get(&pc, "payments") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let tax = cents_of(get(&pc, "taxAmount"));
        let pid = id.clone();
        let cid2 = client_id.clone();
        let plabel2 = plabel.clone();
        let clabel2 = clabel.clone();
        let vals2 = values.clone();
        out.push(Rendered {
            client_id: client_id.clone(),
            plabel: plabel.clone(),
            store: "periodClients",
            id: id.clone(),
            folder: format!("{ROOT}/{}", sanitize_name(&plabel)),
            stem: sanitize_name(&clabel),
            values,
            body: Box::new(move |ctx: &Ctx, _path: &str| {
                let mut t = header("本期工作", &pid);
                let client_link = ctx.client_path.get(&cid2).map(|p| link(p, &clabel2)).unwrap_or_else(|| clabel2.clone());
                t.push_str(&format!("客戶: {}\n期別: {}\n", yq(&client_link), yq(&plabel2)));
                t.push_str(&fields_front(PERIOD_FIELDS, &vals2, &ctx.names));
                t.push_str("---\n");
                t.push_str(&format!("# {clabel2} · {plabel2}\n\n"));
                t.push_str(NOTE_HINT);
                for sp in PERIOD_FIELDS {
                    if let Place::Section(h) = sp.place {
                        t.push_str(&section(h, vals2.get(sp.field).and_then(|v| v.as_str()).unwrap_or(""), PERIOD_HEADINGS));
                    }
                }
                t.push_str(H_FEES);
                t.push_str("\n| 項目 | 金額 | 備註 | 編號 |\n|---|---|---|---|\n");
                for fee in &others {
                    t.push_str(&format!(
                        "| {} | {} | {} | {} |\n",
                        cell(&s(fee, "name")),
                        amount_text(cents_of(get(fee, "amount"))),
                        cell(&s(fee, "note")),
                        s(fee, "id")
                    ));
                }
                t.push('\n');
                t.push_str(H_PAYMENTS);
                t.push_str("\n| 日期 | 金額 | 帳戶 | 備註 |\n|---|---|---|---|\n");
                let mut paid = 0i64;
                for p in &payments {
                    let a = cents_of(get(p, "amount"));
                    paid += a.unwrap_or(0);
                    t.push_str(&format!("| {} | {} | {} | {} |\n", cell(&s(p, "date")), amount_text(a), cell(&s(p, "account")), cell(&s(p, "note"))));
                }
                if payments.is_empty() {
                    t.push_str("| — |  |  |  |\n");
                }
                t.push('\n');
                let fee_total: i64 = fees.iter().map(|x| cents_of(get(x, "amount")).unwrap_or(0)).sum();
                let due = tax.unwrap_or(0).max(0) + fee_total;
                t.push_str(H_LEDGER);
                t.push('\n');
                let tax_line = match tax {
                    Some(c) if c < 0 => format!("留底 {}", amount_text(Some(-c))),
                    Some(c) => amount_text(Some(c)),
                    None => "未填".into(),
                };
                t.push_str(&format!("- 營業稅：{tax_line}\n"));
                t.push_str(&format!("- 記帳費：{}\n", amount_text(Some(book_total.unwrap_or(0)))));
                t.push_str(&format!("- 其他費用：{}\n", amount_text(Some(fee_total - book_total.unwrap_or(0)))));
                for (n, a) in &no_id_fees {
                    t.push_str(&format!("  - {}（沒有編號，只能在工作台修改）：{}\n", n.replace('\n', " "), amount_text(*a)));
                }
                t.push_str(&format!("- 本期應付：{}\n- 已收款：{}\n- 本期尚欠：{}\n", amount_text(Some(due)), amount_text(Some(paid)), amount_text(Some(due - paid))));
                t.push_str("- 歷史尚欠：請以營業稅工作台的計算為準（墨記只依這份備份估算本期）\n");
                t
            }),
        });
    }

    // cases
    for c in sorted("cases") {
        let id = s(&c, "id");
        let mut values = Map::new();
        for sp in CASE_FIELDS {
            values.insert(sp.field.into(), normalize(sp.kind, get(&c, sp.field)));
        }
        let title = s(&c, CASE_TITLE_FIELD);
        let suffix: String = {
            let chars: Vec<char> = id.chars().collect();
            chars[chars.len().saturating_sub(6)..].iter().collect()
        };
        let stem = sanitize_name(&format!("{} ({})", if title.trim().is_empty() { "案件" } else { title.trim() }, sanitize_name(&suffix)));
        let cid = s(&c, "clientId");
        let start = s(&c, "startDate");
        let cid_rec = id.clone();
        let vals2 = values.clone();
        out.push(Rendered {
            client_id: String::new(),
            plabel: String::new(),
            store: "cases",
            id,
            folder: format!("{ROOT}/案件"),
            stem,
            values,
            body: Box::new(move |ctx: &Ctx, _| {
                let mut t = header("案件", &cid_rec);
                t.push_str(&format!("案件名稱: {}\n", yq(&title)));
                if let Some(p) = ctx.client_path.get(&cid) {
                    t.push_str(&format!("客戶: {}\n", yq(&link(p, &vault::stem_of(p)))));
                }
                t.push_str(&fields_front(CASE_FIELDS, &vals2, &ctx.names));
                t.push_str(&front_line("開始日", Kind::Date, &start));
                t.push_str("---\n");
                t.push_str(&format!("# {}\n\n", title.replace('\n', " ")));
                t.push_str(NOTE_HINT);
                t.push_str(&section(H_CASE_TEXT, vals2.get(CASE_TEXT_FIELD).and_then(|v| v.as_str()).unwrap_or(""), CASE_HEADINGS));
                t
            }),
        });
    }

    // calendar notes
    for n in sorted("calendarNotes") {
        let id = s(&n, "id");
        let mut values = Map::new();
        for sp in CALENDAR_FIELDS {
            values.insert(sp.field.into(), normalize(sp.kind, get(&n, sp.field)));
        }
        let date = s(&n, CALENDAR_DATE_FIELD);
        let text = norm_text(&s(&n, CALENDAR_TEXT_FIELD));
        let first: String = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("記事").chars().take(30).collect();
        let stem = sanitize_name(&format!("{} {}", date.trim(), first.trim()));
        let time = s(&n, "time");
        let cid = s(&n, "clientId");
        let nid = id.clone();
        let vals2 = values.clone();
        out.push(Rendered {
            client_id: String::new(),
            plabel: String::new(),
            store: "calendarNotes",
            id,
            folder: format!("{ROOT}/日曆"),
            stem,
            values,
            body: Box::new(move |ctx: &Ctx, _| {
                let mut t = header("日曆記事", &nid);
                t.push_str(&fields_front(CALENDAR_FIELDS, &vals2, &ctx.names));
                t.push_str(&format!("時間: {}\n", yq(&time)));
                if let Some(p) = ctx.client_path.get(&cid) {
                    t.push_str(&format!("客戶: {}\n", yq(&link(p, &vault::stem_of(p)))));
                }
                t.push_str("---\n");
                let body = vals2.get(CALENDAR_TEXT_FIELD).and_then(|v| v.as_str()).unwrap_or("");
                t.push_str(body);
                t.push('\n');
                t
            }),
        });
    }

    // contracts (read only)
    for c in sorted("contracts") {
        let id = s(&c, "id");
        let title = s(&c, "title");
        let stem = sanitize_name(if title.trim().is_empty() { "合約" } else { title.trim() });
        let cid = s(&c, "clientId");
        let (start, end, closed, note) = (s(&c, "startDate"), s(&c, "endDate"), truthy(get(&c, "closed")), norm_text(&s(&c, "note")));
        let rid = id.clone();
        out.push(Rendered {
            client_id: String::new(),
            plabel: String::new(),
            store: "contracts",
            id,
            folder: format!("{ROOT}/合約"),
            stem,
            values: Map::new(),
            body: Box::new(move |ctx: &Ctx, _| {
                let mut t = header("合約（唯讀）", &rid);
                t.push_str(&format!("合約名稱: {}\n", yq(&title)));
                if let Some(p) = ctx.client_path.get(&cid) {
                    t.push_str(&format!("客戶: {}\n", yq(&link(p, &vault::stem_of(p)))));
                }
                t.push_str(&front_line("開始日", Kind::Date, &start));
                t.push_str(&front_line("到期日", Kind::Date, &end));
                t.push_str(&format!("已結束: {closed}\n---\n"));
                t.push_str(&format!("# {}\n\n> [!note] 唯讀\n> 合約請在營業稅工作台修改；這篇每次匯入都會重新產生，這裡的修改不會匯出。\n\n", title.replace('\n', " ")));
                t.push_str(&section(H_CONTRACT_NOTE, &note, &[H_CONTRACT_NOTE]));
                t
            }),
        });
    }

    let ctx = Ctx { names, client_path: HashMap::new(), pc_paths: HashMap::new() };
    (out, ctx)
}

// ---------------------------------------------------------------- manifest

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BaseInfo {
    pub sha256: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub backup_version: i64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub file: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestNote {
    pub store: String,
    pub id: String,
    pub generated_hash: String,
    #[serde(default)]
    pub values: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u32,
    pub base: BaseInfo,
    #[serde(default)]
    pub imported_at: String,
    #[serde(default)]
    pub notes: BTreeMap<String, ManifestNote>,
    /// (id, name) of the receipt statuses, in case the backup copy goes missing
    #[serde(default)]
    pub receipt_statuses: Vec<(String, String)>,
}

const MANAGED_STORES: &[&str] = &["clients", "periodClients", "cases", "calendarNotes", "contracts"];

/// A note path from the manifest that we may read or write: inside
/// `營業稅工作台/`, a `.md` file, every part a plain name.
pub fn managed_path_ok(p: &str) -> bool {
    p.starts_with(&format!("{ROOT}/"))
        && p.ends_with(".md")
        && !p.contains('\\')
        && p.split('/').all(|part| vault::invalid_name(part).is_none() && part.trim() == part)
}

fn abs(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(':') {
            continue;
        }
        p.push(part);
    }
    p
}

pub fn load_manifest(root: &Path) -> Result<Option<Manifest>, String> {
    let path = abs(root, MANIFEST_FILE);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("無法讀取 {MANIFEST_FILE}：{e}")),
    };
    let mut m: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| format!("{MANIFEST_FILE} 已損毀（{e}）。如果要重新開始，請先把筆記庫裡的 .sumi/vat 資料夾移走。"))?;
    if m.version != 1 {
        return Err(format!("{MANIFEST_FILE} 是不認得的版本 {}，請更新墨記", m.version));
    }
    m.notes.retain(|p, n| managed_path_ok(p) && MANAGED_STORES.contains(&n.store.as_str()) && valid_id(&n.id));
    Ok(Some(m))
}

fn write_manifest(root: &Path, m: &Manifest) -> io::Result<()> {
    let data = serde_json::to_vec_pretty(m).map_err(io::Error::other)?;
    vault::atomic_write(&abs(root, MANIFEST_FILE), &data)
}

// ---------------------------------------------------------------- import

#[derive(Debug, Default)]
pub struct ImportReport {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: usize,
    /// edited by the user since the last import: not overwritten
    pub skipped: Vec<String>,
    /// records no longer in the backup: notes left alone
    pub vanished: Vec<String>,
    pub warnings: Vec<String>,
    pub base: BaseInfo,
    pub log_note: String,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let mut t = format!(
            "新增 {} 篇、更新 {} 篇、沒有變動 {} 篇、略過 {} 篇。",
            self.created.len(),
            self.updated.len(),
            self.unchanged,
            self.skipped.len()
        );
        if !self.skipped.is_empty() {
            t.push_str("\n\n你改過下列筆記，為了不蓋掉你的修改，這次沒有更新：");
            for p in self.skipped.iter().take(12) {
                t.push_str(&format!("\n・{}", p.trim_start_matches(&format!("{ROOT}/"))));
            }
            if self.skipped.len() > 12 {
                t.push_str(&format!("\n…等 {} 篇", self.skipped.len()));
            }
            t.push_str("\n（先「匯出變更給營業稅工作台」帶回去，或刪掉那篇再匯入一次，就會更新。）");
        }
        if !self.vanished.is_empty() {
            t.push_str(&format!("\n\n有 {} 篇筆記對應的資料不在這份備份裡，已保留原樣。", self.vanished.len()));
        }
        for w in &self.warnings {
            t.push_str(&format!("\n\n注意：{w}"));
        }
        t.push_str(&format!("\n\n詳細內容在「{}」。", vault::stem_of(&self.log_note)));
        t
    }
}

fn file_label(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Import a backup into the vault at `root`. The caller rescans the vault.
pub fn import(root: &Path, backup_path: &Path, now: chrono::DateTime<chrono::Local>) -> Result<ImportReport, String> {
    let b = load_backup(backup_path)?;
    import_backup(root, &b, &file_label(backup_path), now)
}

pub fn import_backup(root: &Path, b: &Backup, source_name: &str, now: chrono::DateTime<chrono::Local>) -> Result<ImportReport, String> {
    let old = load_manifest(root)?;
    let mut rep = ImportReport::default();
    let base = BaseInfo {
        sha256: b.sha256.clone(),
        exported_at: b.exported_at.clone(),
        app_version: b.app_version.clone(),
        backup_version: b.version,
        kind: b.kind.clone(),
        file: format!("{STATE_DIR}/{}.taxbackup", b.sha256),
    };
    rep.base = base.clone();
    if let Some(o) = &old
        && !o.base.exported_at.is_empty()
        && !b.exported_at.is_empty()
        && b.exported_at < o.base.exported_at
    {
        rep.warnings.push(format!("這份備份（{}）比上次匯入的（{}）還舊。", b.exported_at, o.base.exported_at));
    }
    // keep the exact bytes: the change file refers to them by SHA-256
    let copy = abs(root, &base.file);
    if !copy.exists() {
        vault::atomic_write(&copy, &b.raw).map_err(|e| format!("無法保存備份副本：{e}"))?;
    }

    let (rendered, mut ctx) = render_all(b);
    let old_notes = old.as_ref().map(|m| m.notes.clone()).unwrap_or_default();
    let by_rec: HashMap<(String, String), String> = old_notes.iter().map(|(p, n)| ((n.store.clone(), n.id.clone()), p.clone())).collect();
    let mut taken: HashSet<String> = old_notes.keys().map(|p| p.to_lowercase()).collect();
    taken.insert(LOG_NOTE.to_lowercase());
    let mut paths: Vec<String> = Vec::with_capacity(rendered.len());
    for r in &rendered {
        let path = match by_rec.get(&(r.store.to_string(), r.id.clone())) {
            Some(p) => p.clone(),
            None => {
                let mut n = 1;
                loop {
                    let stem = if n == 1 { r.stem.clone() } else { format!("{} ({n})", r.stem) };
                    let cand = format!("{}/{stem}.md", r.folder);
                    if !taken.contains(&cand.to_lowercase()) && !abs(root, &cand).exists() {
                        break cand;
                    }
                    n += 1;
                }
            }
        };
        taken.insert(path.to_lowercase());
        if !managed_path_ok(&path) {
            // cannot happen with sanitised names; never write outside 營業稅工作台/
            rep.warnings.push(format!("略過無法使用的檔名：{path}"));
        }
        paths.push(path);
    }
    for (r, p) in rendered.iter().zip(&paths) {
        match r.store {
            "clients" => {
                ctx.client_path.insert(r.id.clone(), p.clone());
            }
            "periodClients" if !r.client_id.is_empty() => ctx.pc_paths.entry(r.client_id.clone()).or_default().push((p.clone(), r.plabel.clone())),
            _ => {}
        }
    }
    for list in ctx.pc_paths.values_mut() {
        list.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    }

    let mut notes: BTreeMap<String, ManifestNote> = BTreeMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for (r, path) in rendered.iter().zip(&paths) {
        seen.insert((r.store.to_string(), r.id.clone()));
        if !managed_path_ok(path) {
            continue;
        }
        let text = (r.body)(&ctx, path);
        let bytes = text.as_bytes();
        let hash = sha256_hex(bytes);
        let file = abs(root, path);
        let entry = ManifestNote { store: r.store.into(), id: r.id.clone(), generated_hash: hash, values: r.values.clone() };
        match fs::read(&file) {
            Ok(cur) => {
                let prev = old_notes.get(path).filter(|n| n.store == r.store && n.id == r.id);
                match prev {
                    Some(prev) if sha256_hex(&cur) == prev.generated_hash => {
                        if cur == bytes {
                            rep.unchanged += 1;
                        } else if let Err(e) = vault::atomic_write(&file, bytes) {
                            rep.warnings.push(format!("無法寫入 {path}：{e}"));
                            notes.insert(path.clone(), prev.clone());
                            continue;
                        } else {
                            rep.updated.push(path.clone());
                        }
                        notes.insert(path.clone(), entry);
                    }
                    Some(prev) => {
                        rep.skipped.push(path.clone());
                        notes.insert(path.clone(), prev.clone());
                    }
                    None => {
                        // a file we did not write: never touch it
                        rep.skipped.push(path.clone());
                    }
                }
            }
            Err(_) => match vault::atomic_write(&file, bytes) {
                Ok(()) => {
                    rep.created.push(path.clone());
                    notes.insert(path.clone(), entry);
                }
                Err(e) => rep.warnings.push(format!("無法寫入 {path}：{e}")),
            },
        }
    }
    for (p, n) in &old_notes {
        if !seen.contains(&(n.store.clone(), n.id.clone())) {
            rep.vanished.push(p.clone());
            notes.insert(p.clone(), n.clone());
        }
    }
    let m = Manifest { version: 1, base, imported_at: now.to_rfc3339(), notes, receipt_statuses: ctx.names.receipt.clone() };
    write_manifest(root, &m).map_err(|e| format!("無法寫入 {MANIFEST_FILE}：{e}"))?;
    rep.log_note = LOG_NOTE.into();
    write_log(root, &rep, b, source_name, now);
    Ok(rep)
}

fn write_log(root: &Path, rep: &ImportReport, b: &Backup, source: &str, now: chrono::DateTime<chrono::Local>) {
    let file = abs(root, LOG_NOTE);
    let title = "# 營業稅工作台匯入紀錄\n\n";
    let old = fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
    let rest = old.strip_prefix(title).unwrap_or(&old).to_string();
    let mut e = format!("## {} 匯入「{}」\n", now.format("%Y-%m-%d %H:%M:%S"), source.replace('\n', " "));
    e.push_str(&format!(
        "- 備份：格式版本 {}、工作台 {}、匯出時間 {}、範圍 {}\n- SHA-256：`{}`\n",
        b.version,
        if b.app_version.is_empty() { "—" } else { &b.app_version },
        if b.exported_at.is_empty() { "—" } else { &b.exported_at },
        if b.kind.is_empty() { "—" } else { &b.kind },
        b.sha256
    ));
    e.push_str(&format!(
        "- 客戶 {}、本期工作 {}、案件 {}、日曆記事 {}、合約 {}（通知 {} 筆不轉成筆記）\n",
        b.store("clients").len(),
        b.store("periodClients").len(),
        b.store("cases").len(),
        b.store("calendarNotes").len(),
        b.store("contracts").len(),
        b.store("notifications").len()
    ));
    e.push_str(&format!("- 新增 {}、更新 {}、沒有變動 {}、略過 {}\n", rep.created.len(), rep.updated.len(), rep.unchanged, rep.skipped.len()));
    let list = |e: &mut String, title: &str, v: &[String]| {
        if v.is_empty() {
            return;
        }
        e.push_str(&format!("- {title}：\n"));
        for p in v.iter().take(200) {
            e.push_str(&format!("  - {}\n", link(p, &vault::stem_of(p))));
        }
        if v.len() > 200 {
            e.push_str(&format!("  - …等 {} 篇\n", v.len()));
        }
    };
    list(&mut e, "略過（你改過，沒有覆蓋）", &rep.skipped);
    list(&mut e, "備份裡已經沒有這筆資料（保留原筆記）", &rep.vanished);
    for w in &rep.warnings {
        e.push_str(&format!("- 注意：{w}\n"));
    }
    e.push('\n');
    let _ = vault::atomic_write(&file, format!("{title}{e}{rest}").as_bytes());
}

// ---------------------------------------------------------------- export

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub note: String,
    pub field: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct ExportReport {
    pub changes: Vec<Value>,
    pub problems: Vec<Problem>,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
    pub out_rel: String,
}

impl ExportReport {
    pub fn summary(&self) -> String {
        let mut t = if self.changes.is_empty() { "沒有變更：檔案裡的變更清單是空的。".to_string() } else { format!("共 {} 項變更。", self.changes.len()) };
        t.push_str(&format!("\n\n已寫入：{}\n到營業稅工作台用「從墨記匯入變更」選這個檔案，先預覽再套用。", self.out_rel));
        if !self.problems.is_empty() {
            t.push_str(&format!("\n\n下列 {} 個欄位沒有匯出：", self.problems.len()));
            for p in self.problems.iter().take(15) {
                t.push_str(&format!("\n・{}｜{}：{}", vault::stem_of(&p.note), p.field, p.reason));
            }
            if self.problems.len() > 15 {
                t.push_str("\n…（其餘略）");
            }
        }
        if !self.deleted.is_empty() {
            t.push_str(&format!("\n\n有 {} 篇筆記被刪除，略過（不會當成要刪除工作台的資料）：", self.deleted.len()));
            for p in self.deleted.iter().take(8) {
                t.push_str(&format!("\n・{}", vault::stem_of(p)));
            }
        }
        for w in &self.warnings {
            t.push_str(&format!("\n\n注意：{w}"));
        }
        t
    }
}

fn change(store: &str, id: &str, field: &str, fee: Option<&str>, old: Value, new: Value, label: &str) -> Value {
    let mut m = Map::new();
    m.insert("store".into(), json!(store));
    m.insert("id".into(), json!(id));
    m.insert("field".into(), json!(field));
    if let Some(f) = fee {
        m.insert("feeId".into(), json!(f));
    }
    m.insert("old".into(), old);
    m.insert("new".into(), new);
    m.insert("label".into(), json!(label));
    Value::Object(m)
}

fn same_value(kind: Kind, a: &Value, b: &Value) -> bool {
    match kind {
        Kind::Amount => cents_of(Some(a)) == cents_of(Some(b)),
        _ => a == b,
    }
}

/// Compare one note with its snapshot; push changes and problems.
#[allow(clippy::too_many_arguments)]
pub fn diff_note(store: &str, id: &str, values: &Map<String, Value>, text: &str, names: &Names, path: &str, changes: &mut Vec<Value>, problems: &mut Vec<Problem>) {
    let text = text.replace("\r\n", "\n");
    let mut problem = |field: &str, reason: String| problems.push(Problem { note: path.into(), field: field.into(), reason });
    let Some((front, body_start)) = read_front(&text) else {
        problem("屬性", "找不到檔案開頭的屬性區塊（--- … ---），這篇沒有匯出".into());
        return;
    };
    let body = &text[body_start..];
    let (specs, headings) = specs_for(store);
    for sp in specs {
        let Some(base) = values.get(sp.field) else { continue };
        let raw = match sp.place {
            Place::Front(k) => front.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone()),
            Place::Section(h) => section_of(body, h, headings),
            Place::Body => Some(norm_text(body)),
        };
        let Some(raw) = raw else {
            let what = match sp.place {
                Place::Front(k) => format!("找不到屬性「{k}」，這個欄位沒有匯出"),
                Place::Section(h) => format!("找不到段落「{}」，這個欄位沒有匯出", h.trim_start_matches("## ")),
                Place::Body => "找不到內容".into(),
            };
            problem(sp.label, what);
            continue;
        };
        let shown = display(sp.kind, base, names);
        let unchanged = match sp.kind {
            Kind::Text => norm_text(&raw) == shown,
            _ => raw.trim() == shown.trim(),
        };
        if unchanged {
            continue;
        }
        match parse_value(sp.kind, &raw, base, names) {
            Err(e) => problem(sp.label, e),
            Ok(new) => {
                if !same_value(sp.kind, &new, base) {
                    changes.push(change(store, id, sp.field, None, base.clone(), new, sp.label));
                }
            }
        }
    }
    if store == "periodClients"
        && let Some(Value::Array(fees)) = values.get("fees")
    {
        diff_fees(id, fees, body, path, changes, problems);
    }
}

fn is_separator(cells: &[String]) -> bool {
    !cells.is_empty() && cells.iter().all(|c| {
        let t = c.trim().trim_matches(':');
        !t.is_empty() && t.chars().all(|ch| ch == '-')
    })
}

fn diff_fees(id: &str, base: &[Value], body: &str, path: &str, changes: &mut Vec<Value>, problems: &mut Vec<Problem>) {
    let mut problem = |field: String, reason: String| problems.push(Problem { note: path.into(), field, reason });
    let Some(sec) = section_of(body, H_FEES, PERIOD_HEADINGS) else {
        if !base.is_empty() {
            problem("其他費用".into(), "找不到段落「其他費用」，費用沒有匯出".into());
        }
        return;
    };
    let rows: Vec<Vec<String>> = sec.lines().filter(|l| l.trim_start().starts_with('|')).map(row_cells).collect();
    let Some(head) = rows.first() else {
        if !base.is_empty() {
            problem("其他費用".into(), "找不到費用表格，費用沒有匯出".into());
        }
        return;
    };
    let col = |name: &str| head.iter().position(|c| c.trim() == name);
    let (Some(c_amount), Some(c_id)) = (col("金額"), col("編號")) else {
        problem("其他費用".into(), "費用表格的標題列要有「金額」和「編號」欄，費用沒有匯出".into());
        return;
    };
    let (c_name, c_note) = (col("項目"), col("備註"));
    let at = |r: &Vec<String>, c: Option<usize>| c.and_then(|c| r.get(c)).map(|x| x.trim().to_string()).unwrap_or_default();
    let mut seen: HashSet<String> = HashSet::new();
    for r in rows.iter().skip(1) {
        if is_separator(r) || r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let name = uncell(&at(r, c_name));
        let fid = at(r, Some(c_id));
        let label = format!("其他費用 {}", if name.is_empty() { "（未命名）" } else { &name });
        if fid.is_empty() {
            problem(label, "新增的費用列沒有編號，沒有匯出（這版只能修改既有費用的金額與備註）".into());
            continue;
        }
        let Some(bf) = base.iter().find(|x| s(x, "id") == fid) else {
            problem(label, format!("找不到編號「{fid}」的費用；編號是唯讀的，沒有匯出"));
            continue;
        };
        if !seen.insert(fid.clone()) {
            problem(label, format!("編號「{fid}」出現兩次，第二列沒有匯出"));
            continue;
        }
        let bname = s(bf, "name");
        let label = format!("其他費用 {}", bname.trim());
        if c_name.is_some() && name.trim() != bname.trim() {
            problem(label.clone(), "項目名稱是唯讀的，名稱的修改沒有匯出".into());
        }
        let bamount = get(bf, "amount").cloned().unwrap_or(json!(""));
        let raw_amount = at(r, Some(c_amount));
        if raw_amount != amount_text(cents_of(Some(&bamount))) {
            match parse_amount(&raw_amount) {
                Err(e) => problem(label.clone(), e),
                Ok(c) => {
                    if c != cents_of(Some(&bamount)) {
                        changes.push(change("periodClients", id, "fee.amount", Some(&fid), bamount.clone(), amount_json(c), &label));
                    }
                }
            }
        }
        if c_note.is_some() {
            let bnote = s(bf, "note");
            let raw_note = at(r, c_note);
            if raw_note != cell(&bnote).trim() {
                let new = norm_text(&uncell(&raw_note));
                if new != bnote {
                    changes.push(change("periodClients", id, "fee.note", Some(&fid), json!(bnote), json!(new), &format!("{label} 備註")));
                }
            }
        }
    }
    for bf in base {
        if !seen.contains(&s(bf, "id")) {
            problem(format!("其他費用 {}", s(bf, "name").trim()), "這列費用被刪掉了；這版不支援刪除費用，沒有匯出".into());
        }
    }
}

/// Build the change file from the manifest and the notes as they are now.
pub fn build_changes(root: &Path, now: chrono::DateTime<chrono::Local>) -> Result<(Value, ExportReport), String> {
    let Some(m) = load_manifest(root)? else {
        return Err("這個筆記庫還沒有匯入過營業稅工作台備份，請先用「匯入營業稅工作台備份」。".into());
    };
    let mut rep = ExportReport::default();
    let copy = abs(root, &format!("{STATE_DIR}/{}.taxbackup", m.base.sha256));
    let fallback = || Names { receipt: m.receipt_statuses.clone() };
    let names = match fs::read(&copy) {
        Ok(raw) if sha256_hex(&raw) == m.base.sha256 => match parse_backup(raw) {
            Ok(b) => Names { receipt: b.receipt_statuses() },
            Err(e) => {
                rep.warnings.push(format!("基準備份副本無法讀取（{e}）"));
                fallback()
            }
        },
        Ok(_) => {
            rep.warnings.push("基準備份副本的內容和紀錄不符（可能被改過）".into());
            fallback()
        }
        Err(_) => {
            rep.warnings.push(format!("找不到基準備份副本 {}；仍依匯入時的紀錄比對", copy.display()));
            fallback()
        }
    };
    for (path, n) in &m.notes {
        if n.store == "contracts" {
            continue;
        }
        let file = abs(root, path);
        match vault::read_note_file(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => rep.deleted.push(path.clone()),
            Err(e) => rep.problems.push(Problem { note: path.clone(), field: "檔案".into(), reason: format!("無法讀取：{e}") }),
            Ok(r) if r.lossy => rep.problems.push(Problem { note: path.clone(), field: "檔案".into(), reason: "無法辨識檔案編碼，這篇沒有匯出".into() }),
            Ok(r) => diff_note(&n.store, &n.id, &n.values, &r.content, &names, path, &mut rep.changes, &mut rep.problems),
        }
    }
    let doc = json!({
        "format": "sumi-vat-changes",
        "version": 1,
        "createdAt": now.to_rfc3339(),
        "app": format!("墨記 SumiNotes {}", env!("CARGO_PKG_VERSION")),
        "base": {
            "sha256": m.base.sha256,
            "exportedAt": m.base.exported_at,
            "appVersion": m.base.app_version,
            "backupVersion": m.base.backup_version,
        },
        "changes": rep.changes,
    });
    Ok((doc, rep))
}

/// Write `營業稅工作台/匯出/墨記變更_<timestamp>.sumichanges.json`.
pub fn export(root: &Path, now: chrono::DateTime<chrono::Local>) -> Result<ExportReport, String> {
    let (doc, mut rep) = build_changes(root, now)?;
    let stamp = now.format("%Y%m%d-%H%M%S").to_string();
    let mut n = 1;
    let rel = loop {
        let name = if n == 1 { format!("墨記變更_{stamp}.sumichanges.json") } else { format!("墨記變更_{stamp}_{n}.sumichanges.json") };
        let rel = format!("{EXPORT_DIR}/{name}");
        if !abs(root, &rel).exists() {
            break rel;
        }
        n += 1;
    };
    let data = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    vault::atomic_write(&abs(root, &rel), &data).map_err(|e| format!("無法寫入變更檔：{e}"))?;
    rep.out_rel = rel;
    Ok(rep)
}

#[cfg(test)]
#[path = "vat_tests.rs"]
mod tests;
