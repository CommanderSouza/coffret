//! Vault items as raw JSON with typed accessors. Keeping the raw value means an edit never
//! drops a field Coffret does not know about.

use serde_json::{Value, json};
use zeroize::Zeroize;

pub const LOGIN: u8 = 1;
pub const NOTE: u8 = 2;
pub const CARD: u8 = 3;
pub const IDENTITY: u8 = 4;
pub const SSH: u8 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub raw: Value,
}

/// Decrypted items are overwritten when they are dropped, copies included, so the vault does not
/// linger in freed memory after a lock.
impl Drop for Item {
    fn drop(&mut self) {
        wipe(&mut self.raw);
    }
}

/// Overwrite every string in a JSON value (keys too) with zeros and empty it.
pub fn wipe(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => {
            a.iter_mut().for_each(wipe);
            a.clear();
        }
        Value::Object(m) => {
            let mut entries: Vec<(String, Value)> = std::mem::take(m).into_iter().collect();
            for (k, val) in entries.iter_mut() {
                k.zeroize();
                wipe(val);
            }
        }
        _ => {}
    }
    *v = Value::Null;
}

/// A JSON value as text, with the value wiped afterwards.
pub fn into_text(mut v: Value) -> String {
    let s = v.to_string();
    wipe(&mut v);
    s
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
}

pub fn type_name(t: u8) -> &'static str {
    match t {
        LOGIN => "Login",
        NOTE => "Secure note",
        CARD => "Card",
        IDENTITY => "Identity",
        SSH => "SSH key",
        _ => "Item",
    }
}

pub fn type_glyph(t: u8) -> &'static str {
    match t {
        LOGIN => "⚿",
        NOTE => "✎",
        CARD => "▭",
        IDENTITY => "☺",
        SSH => "⌁",
        _ => "?",
    }
}

fn s<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().unwrap_or("")
}

impl Item {
    pub fn id(&self) -> &str {
        s(&self.raw, &["id"])
    }
    pub fn name(&self) -> &str {
        s(&self.raw, &["name"])
    }
    pub fn kind(&self) -> u8 {
        self.raw["type"].as_u64().unwrap_or(0) as u8
    }
    pub fn folder_id(&self) -> Option<&str> {
        self.raw["folderId"].as_str()
    }
    pub fn favorite(&self) -> bool {
        self.raw["favorite"].as_bool().unwrap_or(false)
    }
    /// True when the item asks for the master password before showing its secrets.
    pub fn reprompt(&self) -> bool {
        self.raw["reprompt"].as_u64() == Some(1)
    }
    pub fn notes(&self) -> &str {
        s(&self.raw, &["notes"])
    }
    pub fn username(&self) -> &str {
        s(&self.raw, &["login", "username"])
    }
    pub fn password(&self) -> &str {
        s(&self.raw, &["login", "password"])
    }
    pub fn totp(&self) -> &str {
        s(&self.raw, &["login", "totp"])
    }
    pub fn uris(&self) -> Vec<&str> {
        self.raw["login"]["uris"]
            .as_array()
            .map(|a| a.iter().filter_map(|u| u["uri"].as_str()).collect())
            .unwrap_or_default()
    }

    /// One short line shown under the name in the list.
    pub fn summary(&self) -> String {
        match self.kind() {
            LOGIN => self.username().to_string(),
            CARD => {
                let n = s(&self.raw, &["card", "number"]);
                let tail: String = n.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                let brand = s(&self.raw, &["card", "brand"]);
                match (brand.is_empty(), tail.is_empty()) {
                    (_, true) => brand.to_string(),
                    (true, false) => format!("•••• {tail}"),
                    (false, false) => format!("{brand} •••• {tail}"),
                }
            }
            IDENTITY => {
                let i = &self.raw["identity"];
                format!(
                    "{} {}",
                    i["firstName"].as_str().unwrap_or(""),
                    i["lastName"].as_str().unwrap_or("")
                )
                .trim()
                .to_string()
            }
            SSH => s(&self.raw, &["sshKey", "keyFingerprint"]).to_string(),
            _ => String::new(),
        }
    }
}

/// Case-insensitive match on name, username, URIs and notes.
pub fn matches(item: &Item, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = |t: &str| t.to_lowercase().contains(&q);
    hay(item.name())
        || hay(item.username())
        || hay(item.notes())
        || item.uris().iter().any(|u| hay(u))
}

/// Parse JSON text that holds vault data, then wipe the text.
pub fn parse_secret(text: &mut String) -> Value {
    let v = serde_json::from_str(text).unwrap_or(Value::Null);
    text.zeroize();
    v
}

pub fn parse_items(v: &Value) -> Vec<Item> {
    let mut out: Vec<Item> = v
        .as_array()
        .map(|a| a.iter().cloned().map(|raw| Item { raw }).collect())
        .unwrap_or_default();
    out.sort_by_key(|a| a.name().to_lowercase());
    out
}

pub fn parse_folders(v: &Value) -> Vec<Folder> {
    let mut out: Vec<Folder> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    Some(Folder {
                        id: f["id"].as_str()?.to_string(),
                        name: f["name"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// A blank item of the given type, shaped like Bitwarden's templates.
pub fn blank(kind: u8) -> Value {
    let mut v = json!({
        "organizationId": null, "collectionIds": null, "folderId": null,
        "type": kind, "name": "", "notes": null, "favorite": false,
        "fields": [], "reprompt": 0
    });
    match kind {
        LOGIN => v["login"] = json!({"uris": [], "username": null, "password": null, "totp": null}),
        NOTE => v["secureNote"] = json!({"type": 0}),
        CARD => {
            v["card"] = json!({"cardholderName": null, "brand": null, "number": null,
                "expMonth": null, "expYear": null, "code": null})
        }
        IDENTITY => {
            v["identity"] = json!({"title": null, "firstName": null, "middleName": null,
                "lastName": null, "address1": null, "address2": null, "address3": null,
                "city": null, "state": null, "postalCode": null, "country": null,
                "company": null, "email": null, "phone": null, "ssn": null, "username": null,
                "passportNumber": null, "licenseNumber": null})
        }
        _ => {}
    }
    v
}

/// One row in the details pane.
#[derive(Clone, Debug)]
pub struct Detail {
    pub key: String,
    pub label: String,
    pub value: String,
    pub secret: bool,
    pub copy: Option<String>,
}

impl Drop for Detail {
    fn drop(&mut self) {
        self.value.zeroize();
        if let Some(c) = &mut self.copy {
            c.zeroize();
        }
    }
}

fn push(rows: &mut Vec<Detail>, key: &str, label: &str, value: &str, secret: bool) {
    if value.is_empty() {
        return;
    }
    rows.push(Detail {
        key: key.into(),
        label: label.into(),
        value: value.into(),
        secret,
        copy: Some(value.into()),
    });
}

fn match_name(m: &Value) -> &'static str {
    match m.as_u64() {
        Some(0) => "base domain",
        Some(1) => "host",
        Some(2) => "starts with",
        Some(3) => "exact",
        Some(4) => "regex",
        Some(5) => "never",
        _ => "default",
    }
}

/// A date and time from the vault, which keeps them in UTC, as "2026-11-20 10:00 UTC".
pub fn date(v: &Value) -> String {
    v.as_str()
        .filter(|d| d.len() >= 16)
        .map(|d| format!("{} UTC", d.replace('T', " ").chars().take(16).collect::<String>()))
        .unwrap_or_default()
}

fn day(v: &Value) -> String {
    v.as_str().map(|d| d.chars().take(10).collect()).unwrap_or_default()
}

/// Every field of an item as detail rows. `totp` is the live code and seconds left, if any.
pub fn details(item: &Item, totp: Option<Result<(String, u64), String>>, folder: &str) -> Vec<Detail> {
    let r = &item.raw;
    let mut rows = Vec::new();
    macro_rules! p {
        ($k:expr, $l:expr, $v:expr, $sec:expr) => {
            push(&mut rows, $k, $l, $v, $sec)
        };
    }
    p!("type", "Type", type_name(item.kind()), false);
    p!("folder", "Folder", folder, false);
    match item.kind() {
        LOGIN => {
            p!("username", "Username", item.username(), false);
            p!("password", "Password", item.password(), true);
        }
        CARD => {
            let c = &r["card"];
            let g = |k: &str| c[k].as_str().unwrap_or("").to_string();
            p!("holder", "Cardholder", &g("cardholderName"), false);
            p!("brand", "Brand", &g("brand"), false);
            p!("number", "Number", &g("number"), true);
            let exp = match (g("expMonth"), g("expYear")) {
                (m, y) if m.is_empty() && y.is_empty() => String::new(),
                (m, y) => format!("{m}/{y}"),
            };
            p!("expiry", "Expires", &exp, false);
            p!("code", "Security code", &g("code"), true);
        }
        IDENTITY => {
            let i = &r["identity"];
            let g = |k: &str| i[k].as_str().unwrap_or("").to_string();
            let full = [g("title"), g("firstName"), g("middleName"), g("lastName")]
                .iter()
                .filter(|x| !x.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            p!("fullname", "Name", &full, false);
            p!("id.username", "Username", &g("username"), false);
            p!("company", "Company", &g("company"), false);
            p!("email", "Email", &g("email"), false);
            p!("phone", "Phone", &g("phone"), false);
            let addr = [g("address1"), g("address2"), g("address3")]
                .iter()
                .filter(|x| !x.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            p!("address", "Address", &addr, false);
            let city = [g("city"), g("state"), g("postalCode"), g("country")]
                .iter()
                .filter(|x| !x.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            p!("city", "City", &city, false);
            p!("ssn", "Social security", &g("ssn"), true);
            p!("passport", "Passport", &g("passportNumber"), true);
            p!("license", "License", &g("licenseNumber"), true);
        }
        SSH => {
            let k = &r["sshKey"];
            let g = |n: &str| k[n].as_str().unwrap_or("").to_string();
            p!("pub", "Public key", &g("publicKey"), false);
            p!("priv", "Private key", &g("privateKey"), true);
            p!("fp", "Fingerprint", &g("keyFingerprint"), false);
        }
        _ => {}
    }
    if item.kind() == LOGIN {
        if !item.totp().is_empty() {
            match totp {
                Some(Ok((code, left))) => rows.push(Detail {
                    key: "totp".into(),
                    label: "One-time code".into(),
                    // Digits read better in two groups; Steam's letters stay as one word.
                    value: if code.bytes().all(|b| b.is_ascii_digit()) {
                        format!("{} {}  {left:>2}s", &code[..code.len() / 2], &code[code.len() / 2..])
                    } else {
                        format!("{code}  {left:>2}s")
                    },
                    secret: false,
                    copy: Some(code),
                }),
                Some(Err(e)) => rows.push(Detail {
                    key: "totp".into(),
                    label: "One-time code".into(),
                    value: e,
                    secret: false,
                    copy: None,
                }),
                None => {}
            }
        }
        if let Some(uris) = r["login"]["uris"].as_array() {
            for (n, u) in uris.iter().enumerate() {
                let uri = u["uri"].as_str().unwrap_or("");
                if uri.is_empty() {
                    continue;
                }
                // The match rule is shown only when it is not the default, as in the Bitwarden apps.
                let rule = match_name(&u["match"]);
                rows.push(Detail {
                    key: format!("uri.{n}"),
                    label: if n == 0 { "Website".into() } else { format!("Website {}", n + 1) },
                    value: if rule == "default" { uri.into() } else { format!("{uri}  [{rule}]") },
                    secret: false,
                    copy: Some(uri.into()),
                });
            }
        }
    }
    if let Some(fields) = r["fields"].as_array() {
        for (n, f) in fields.iter().enumerate() {
            let name = f["name"].as_str().unwrap_or("");
            let val = f["value"].as_str().unwrap_or("");
            let (label, value, secret, copy) = match f["type"].as_u64().unwrap_or(0) {
                1 => (name.to_string(), val.to_string(), true, Some(val.to_string())),
                2 => (
                    name.to_string(),
                    if val == "true" { "[x] yes".into() } else { "[ ] no".into() },
                    false,
                    None,
                ),
                3 => (name.to_string(), "(linked to another field)".into(), false, None),
                _ => (name.to_string(), val.to_string(), false, Some(val.to_string())),
            };
            rows.push(Detail { key: format!("cf.{n}"), label, value, secret, copy });
        }
    }
    // Files are listed only; the Bitwarden apps open them.
    if let Some(files) = r["attachments"].as_array() {
        for (n, a) in files.iter().enumerate() {
            let name = a["fileName"].as_str().unwrap_or("");
            let size = a["sizeName"].as_str().unwrap_or("");
            rows.push(Detail {
                key: format!("att.{n}"),
                label: if n == 0 { "Attachment".into() } else { format!("Attachment {}", n + 1) },
                value: if size.is_empty() { name.into() } else { format!("{name} ({size})") },
                secret: false,
                copy: None,
            });
        }
    }
    p!("notes", "Notes", item.notes(), false);
    if let Some(h) = r["passwordHistory"].as_array() {
        for (n, e) in h.iter().enumerate() {
            let pw = e["password"].as_str().unwrap_or("");
            rows.push(Detail {
                key: format!("hist.{n}"),
                label: format!("Old pw {}", day(&e["lastUsedDate"])),
                value: pw.into(),
                secret: true,
                copy: Some(pw.into()),
            });
        }
    }
    p!("created", "Created", &date(&r["creationDate"]), false);
    p!("modified", "Modified", &date(&r["revisionDate"]), false);
    p!("deleted", "Deleted", &date(&r["deletedDate"]), false);
    for row in rows.iter_mut() {
        if ["type", "folder", "created", "modified", "deleted", "brand", "expiry"].contains(&row.key.as_str()) {
            row.copy = None;
        }
    }
    rows
}

/// Hides what a "master password required" item protects until it is unlocked: hidden
/// fields, the one-time code and the notes. Their values are emptied and shown as dots.
pub fn lock_rows(rows: &mut [Detail]) {
    for r in rows.iter_mut().filter(|r| r.secret || r.key == "totp" || r.key == "notes") {
        r.secret = true;
        r.value.zeroize();
        if let Some(c) = &mut r.copy {
            c.zeroize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_rows_hides_secrets_totp_and_notes() {
        let mut item = login();
        item.raw["login"]["totp"] = json!("JBSWY3DPEHPK3PXP");
        item.raw["reprompt"] = json!(1);
        assert!(item.reprompt());
        let mut rows = details(&item, Some(Ok(("123456".into(), 20))), "");
        lock_rows(&mut rows);
        for key in ["password", "totp", "notes"] {
            let r = rows.iter().find(|r| r.key == key).unwrap();
            assert!(r.secret && r.value.is_empty() && r.copy.as_deref() != Some("pw") && r.copy.as_deref() != Some("123456"), "{key}");
        }
        let user = rows.iter().find(|r| r.key == "username").unwrap();
        assert_eq!(user.value, "ann@example.com");
    }

    fn login() -> Item {
        Item {
            raw: json!({"id": "1", "type": 1, "name": "Demo Bank", "notes": "remember the cat",
                "login": {"username": "ann@example.com", "password": "pw",
                    "uris": [{"uri": "https://bank.example.com", "match": null}]},
                "x-unknown": {"keep": true}}),
        }
    }

    #[test]
    fn wipe_empties_everything() {
        let mut v = json!({"a": ["secret", {"b": "more"}], "n": 1});
        wipe(&mut v);
        assert!(v.is_null());
        let mut t = String::from(r#"{"items": [{"name": "x"}]}"#);
        let v = parse_secret(&mut t);
        assert!(t.is_empty() && v["items"][0]["name"] == "x");
    }

    #[test]
    fn search_covers_name_user_uri_notes() {
        let i = login();
        for q in ["demo", "ANN@", "bank.example", "the cat", "  "] {
            assert!(matches(&i, q), "{q}");
        }
        assert!(!matches(&i, "zzz"));
    }

    #[test]
    fn summaries_per_type() {
        assert_eq!(login().summary(), "ann@example.com");
        let card = Item { raw: json!({"type": 3, "card": {"brand": "Visa", "number": "4111111111111111"}}) };
        assert_eq!(card.summary(), "Visa •••• 1111");
        let ident = Item { raw: json!({"type": 4, "identity": {"firstName": "Demo", "lastName": "Person"}}) };
        assert_eq!(ident.summary(), "Demo Person");
    }

    #[test]
    fn blank_items_have_their_section() {
        for (t, k) in [(1, "login"), (2, "secureNote"), (3, "card"), (4, "identity")] {
            assert!(blank(t).get(k).is_some());
        }
    }

    #[test]
    fn details_mask_flags_and_totp() {
        let rows = details(&login(), None, "Banking");
        let pw = rows.iter().find(|r| r.key == "password").unwrap();
        assert!(pw.secret);
        assert!(rows.iter().any(|r| r.key == "uri.0" && r.value == "https://bank.example.com"));
        assert!(rows.iter().any(|r| r.key == "folder" && r.value == "Banking"));
    }

    #[test]
    fn attachments_dates_and_steam_codes() {
        let mut i = login();
        i.raw["attachments"] = json!([{"id": "a", "fileName": "scan.pdf", "sizeName": "1.2 MB"}]);
        i.raw["revisionDate"] = json!("2026-11-20T10:00:00.000Z");
        i.raw["passwordHistory"] = json!([{"lastUsedDate": "2026-09-01T00:00:00.000Z", "password": "old"}]);
        i.raw["login"]["totp"] = json!("steam://ABCD123");
        let rows = details(&i, Some(Ok(("N26DF".into(), 7))), "");
        let get = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
        assert_eq!(get("att.0").value, "scan.pdf (1.2 MB)");
        assert!(get("att.0").copy.is_none());
        assert_eq!(get("modified").value, "2026-11-20 10:00 UTC");
        assert_eq!(get("hist.0").label, "Old pw 2026-09-01");
        assert_eq!(get("totp").value, "N26DF   7s");
        assert_eq!(get("totp").copy.as_deref(), Some("N26DF"));
    }
}
