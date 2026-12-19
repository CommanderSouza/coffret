//! The add and edit form. Rows are built from the item's raw JSON and written back onto a
//! clone of it, so fields Coffret does not show survive an edit.

use crate::input::Input;
use crate::model::{self, CARD, Folder, IDENTITY, LOGIN, NOTE, SSH};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Header,
    Text,
    Secret,
    Notes,
    Bool,
    Choice,
    /// Shown, not editable: the key of an SSH key item.
    Fixed,
}

pub struct Row {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub input: Input,
    pub opts: Vec<(String, Value)>,
    pub sel: usize,
    pub revealed: bool,
}

pub struct Form {
    pub title: String,
    pub edit_id: Option<String>,
    pub kind: u8,
    base: Value,
    pub rows: Vec<Row>,
    pub focus: usize,
    pub off: usize,
    pub dirty: bool,
    pub saving: bool,
    /// The field a running password generation will fill.
    pub gen_for: Option<String>,
    next_group: usize,
}

pub enum FormAction {
    None,
    Save,
    Cancel,
    Generate,
}

fn header(label: &str) -> Row {
    Row {
        key: String::new(),
        label: label.into(),
        kind: Kind::Header,
        input: Input::default(),
        opts: vec![],
        sel: 0,
        revealed: false,
    }
}

fn text(key: &str, label: &str, kind: Kind, val: &str) -> Row {
    Row { key: key.into(), label: label.into(), kind, input: Input::new(val), opts: vec![], sel: 0, revealed: false }
}

fn choice(key: &str, label: &str, opts: Vec<(String, Value)>, current: &Value) -> Row {
    let mut opts = opts;
    let sel = match opts.iter().position(|(_, v)| v == current) {
        Some(i) => i,
        None => {
            // An unknown stored value stays selectable, so an edit does not change it.
            opts.push((current.to_string().trim_matches('"').to_string(), current.clone()));
            opts.len() - 1
        }
    };
    Row { key: key.into(), label: label.into(), kind: Kind::Choice, input: Input::default(), opts, sel, revealed: false }
}

fn boolean(key: &str, label: &str, on: bool) -> Row {
    Row {
        key: key.into(),
        label: label.into(),
        kind: Kind::Bool,
        input: Input::default(),
        opts: vec![],
        sel: on as usize,
        revealed: false,
    }
}

fn ssh_rows(base: &Value) -> Vec<Row> {
    let k = &base["sshKey"];
    let public = k["publicKey"].as_str().unwrap_or("");
    let algo = public.split(' ').next().unwrap_or("").trim_start_matches("ssh-");
    vec![
        text("ssh.publicKey", "Public key", Kind::Fixed, public),
        text("ssh.keyFingerprint", "Fingerprint", Kind::Fixed, k["keyFingerprint"].as_str().unwrap_or("")),
        text("ssh.privateKey", "Private key", Kind::Fixed, &format!("•••••••• {algo}, copy it from the details")),
    ]
}

fn str_opts(list: &[&str], none: &str) -> Vec<(String, Value)> {
    let mut v = vec![(none.to_string(), Value::Null)];
    v.extend(list.iter().map(|s| (s.to_string(), json!(s))));
    v
}

fn match_opts() -> Vec<(String, Value)> {
    vec![
        ("Default".into(), Value::Null),
        ("Base domain".into(), json!(0)),
        ("Host".into(), json!(1)),
        ("Starts with".into(), json!(2)),
        ("Exact".into(), json!(3)),
        ("Regular expression".into(), json!(4)),
        ("Never".into(), json!(5)),
    ]
}

fn field_type_opts(with_linked: bool) -> Vec<(String, Value)> {
    let mut v = vec![("Text".into(), json!(0)), ("Hidden".into(), json!(1)), ("Boolean".into(), json!(2))];
    if with_linked {
        v.push(("Linked".into(), json!(3)));
    }
    v
}

/// A hidden custom field's value is masked in the form, like a password.
fn value_kind(field_type: &Value) -> Kind {
    if field_type == &json!(1) { Kind::Secret } else { Kind::Text }
}

fn get_str(v: &Value, path: &str) -> String {
    let mut cur = v;
    for p in path.split('.') {
        cur = &cur[p];
    }
    cur.as_str().unwrap_or("").to_string()
}

fn set_path(v: &mut Value, path: &str, val: Value) {
    let parts: Vec<&str> = path.split('.').collect();
    let mut cur = v;
    for p in &parts[..parts.len() - 1] {
        if !cur[*p].is_object() {
            cur[*p] = Value::Object(Map::new());
        }
        cur = &mut cur[*p];
    }
    cur[parts[parts.len() - 1]] = val;
}

impl Form {
    pub fn new(kind: u8, base: Value, folders: &[Folder], edit_id: Option<String>) -> Form {
        let mut rows = vec![];
        let name = get_str(&base, "name");
        rows.push(text("name", "Name", Kind::Text, &name));
        let mut fopts = vec![("No folder".to_string(), Value::Null)];
        fopts.extend(folders.iter().map(|f| (f.name.clone(), json!(f.id))));
        rows.push(choice("folderId", "Folder", fopts, &base["folderId"]));
        rows.push(boolean("favorite", "Favorite", base["favorite"].as_bool().unwrap_or(false)));
        rows.push(boolean("reprompt", "Ask for master password", base["reprompt"].as_u64().unwrap_or(0) == 1));
        let mut next_group = 0;
        match kind {
            LOGIN => {
                rows.push(header("Login"));
                rows.push(text("login.username", "Username", Kind::Text, &get_str(&base, "login.username")));
                rows.push(text("login.password", "Password", Kind::Secret, &get_str(&base, "login.password")));
                rows.push(text("login.totp", "Authenticator key", Kind::Secret, &get_str(&base, "login.totp")));
                rows.push(header("Websites"));
                let mut uris = base["login"]["uris"].as_array().cloned().unwrap_or_default();
                if uris.is_empty() && edit_id.is_none() {
                    // A new login starts with an empty website row; left empty, it is not saved.
                    uris.push(json!({"uri": "", "match": null}));
                }
                for u in &uris {
                    rows.push(text(&format!("uri.{next_group}.uri"), "URI", Kind::Text, u["uri"].as_str().unwrap_or("")));
                    rows.push(choice(&format!("uri.{next_group}.match"), "Match", match_opts(), &u["match"]));
                    next_group += 1;
                }
            }
            CARD => {
                rows.push(header("Card"));
                rows.push(text("card.cardholderName", "Cardholder", Kind::Text, &get_str(&base, "card.cardholderName")));
                let brands = ["Visa", "Mastercard", "American Express", "Discover", "Diners Club", "JCB", "Maestro", "UnionPay", "RuPay", "Other"];
                rows.push(choice("card.brand", "Brand", str_opts(&brands, "None"), &base["card"]["brand"]));
                rows.push(text("card.number", "Number", Kind::Secret, &get_str(&base, "card.number")));
                let months: Vec<String> = (1..=12).map(|m| m.to_string()).collect();
                let m: Vec<&str> = months.iter().map(String::as_str).collect();
                rows.push(choice("card.expMonth", "Expiry month", str_opts(&m, "None"), &base["card"]["expMonth"]));
                rows.push(text("card.expYear", "Expiry year", Kind::Text, &get_str(&base, "card.expYear")));
                rows.push(text("card.code", "Security code", Kind::Secret, &get_str(&base, "card.code")));
            }
            IDENTITY => {
                rows.push(header("Identity"));
                rows.push(choice("identity.title", "Title", str_opts(&["Mr", "Mrs", "Ms", "Mx", "Dr"], "None"), &base["identity"]["title"]));
                for (k, l, kind) in [
                    ("firstName", "First name", Kind::Text),
                    ("middleName", "Middle name", Kind::Text),
                    ("lastName", "Last name", Kind::Text),
                    ("username", "Username", Kind::Text),
                    ("company", "Company", Kind::Text),
                    ("email", "Email", Kind::Text),
                    ("phone", "Phone", Kind::Text),
                    ("ssn", "Social security no.", Kind::Secret),
                    ("passportNumber", "Passport no.", Kind::Secret),
                    ("licenseNumber", "License no.", Kind::Secret),
                    ("address1", "Address 1", Kind::Text),
                    ("address2", "Address 2", Kind::Text),
                    ("address3", "Address 3", Kind::Text),
                    ("city", "City", Kind::Text),
                    ("state", "State", Kind::Text),
                    ("postalCode", "Postal code", Kind::Text),
                    ("country", "Country", Kind::Text),
                ] {
                    rows.push(text(&format!("identity.{k}"), l, kind, &get_str(&base, &format!("identity.{k}"))));
                }
            }
            SSH => {
                rows.push(header("SSH key"));
                rows.extend(ssh_rows(&base));
            }
            _ => {}
        }
        rows.push(header("Notes"));
        rows.push(text("notes", "Notes", Kind::Notes, &get_str(&base, "notes")));
        rows.push(header("Custom fields"));
        let fields = base["fields"].as_array().cloned().unwrap_or_default();
        for (n, f) in fields.iter().enumerate() {
            Self::push_field(&mut rows, n, f["name"].as_str().unwrap_or(""), &f["type"], f["value"].as_str().unwrap_or(""));
        }
        let title = if edit_id.is_some() { format!("Edit {}", model::type_name(kind).to_lowercase()) } else { format!("New {}", model::type_name(kind).to_lowercase()) };
        Form { title, edit_id, kind, base, rows, focus: 0, off: 0, dirty: false, saving: false, gen_for: None, next_group }
    }

    fn push_field(rows: &mut Vec<Row>, n: usize, name: &str, ty: &Value, value: &str) {
        rows.push(text(&format!("cf.{n}.name"), "Field name", Kind::Text, name));
        rows.push(choice(&format!("cf.{n}.type"), "Field type", field_type_opts(ty == &json!(3)), ty));
        rows.push(text(&format!("cf.{n}.value"), "Field value", value_kind(ty), value));
    }

    /// After a custom field's type changed, mask or unmask its value to match.
    fn retype_field(&mut self, type_row: usize) {
        let Some(g) = self.rows[type_row].key.strip_prefix("cf.").and_then(|k| k.strip_suffix(".type")) else { return };
        let kind = value_kind(&self.rows[type_row].opts[self.rows[type_row].sel].1);
        let key = format!("cf.{g}.value");
        if let Some(r) = self.rows.iter_mut().find(|r| r.key == key) {
            r.kind = kind;
            r.revealed = false;
        }
    }

    fn focusable(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(|r| !matches!(r.kind, Kind::Header | Kind::Fixed))
    }

    /// Put a new key into an SSH key form. The key rows are display only; the key is saved
    /// from `base`.
    pub fn set_ssh_key(&mut self, key: Value) {
        self.base["sshKey"] = key;
        let fresh = ssh_rows(&self.base);
        let mut fresh = fresh.into_iter();
        for r in self.rows.iter_mut().filter(|r| r.key.starts_with("ssh.")) {
            if let Some(n) = fresh.next() {
                *r = n;
            }
        }
        self.dirty = true;
    }

    pub fn move_focus(&mut self, delta: isize) {
        let mut i = self.focus as isize;
        loop {
            i += delta;
            if i < 0 || i as usize >= self.rows.len() {
                return;
            }
            if self.focusable(i as usize) {
                self.focus = i as usize;
                return;
            }
        }
    }

    pub fn set_focus(&mut self, i: usize) {
        if self.focusable(i) {
            self.focus = i;
        }
    }

    pub fn add_uri(&mut self) {
        if self.kind != LOGIN {
            return;
        }
        let g = self.rows.iter().filter_map(|r| r.key.strip_prefix("uri.")).filter_map(|k| k.split('.').next()?.parse::<usize>().ok()).max().map_or(0, |m| m + 1).max(self.next_group);
        self.next_group = g + 1;
        let at = self.rows.iter().position(|r| r.kind == Kind::Header && r.label == "Notes").unwrap_or(self.rows.len());
        self.rows.insert(at, choice(&format!("uri.{g}.match"), "Match", match_opts(), &Value::Null));
        self.rows.insert(at, text(&format!("uri.{g}.uri"), "URI", Kind::Text, ""));
        self.focus = at;
        self.dirty = true;
    }

    pub fn add_field(&mut self) {
        let n = self.rows.iter().filter_map(|r| r.key.strip_prefix("cf.")).filter_map(|k| k.split('.').next()?.parse::<usize>().ok()).max().map_or(0, |m| m + 1);
        let at = self.rows.len();
        Self::push_field(&mut self.rows, n, "", &json!(0), "");
        self.focus = at;
        self.dirty = true;
    }

    /// Remove the URI or custom field the focus is in.
    pub fn remove_group(&mut self) -> bool {
        let key = self.rows[self.focus].key.clone();
        let mut parts = key.split('.');
        let (Some(kind), Some(g)) = (parts.next(), parts.next()) else { return false };
        if kind != "uri" && kind != "cf" {
            return false;
        }
        let prefix = format!("{kind}.{g}.");
        let first = self.rows.iter().position(|r| r.key.starts_with(&prefix)).unwrap_or(0);
        self.rows.retain(|r| !r.key.starts_with(&prefix));
        self.focus = first.min(self.rows.len().saturating_sub(1));
        if !self.focusable(self.focus) {
            self.move_focus(-1);
        }
        self.dirty = true;
        true
    }

    pub fn set_text(&mut self, key: &str, val: &str) {
        if let Some(r) = self.rows.iter_mut().find(|r| r.key == key) {
            r.input.set(val);
            self.dirty = true;
        }
    }

    fn cycle(&mut self, i: usize, delta: isize) {
        let r = &mut self.rows[i];
        match r.kind {
            Kind::Choice if !r.opts.is_empty() => {
                r.sel = (r.sel as isize + delta).rem_euclid(r.opts.len() as isize) as usize;
                self.dirty = true;
                self.retype_field(i);
            }
            Kind::Bool => {
                r.sel = 1 - r.sel;
                self.dirty = true;
            }
            _ => {}
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> FormAction {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('s') if ctrl => return FormAction::Save,
            KeyCode::Char('g') if ctrl => return FormAction::Generate,
            KeyCode::Char('n') if ctrl => self.add_uri(),
            KeyCode::Char('f') if ctrl => self.add_field(),
            KeyCode::Char('d') if ctrl => {
                self.remove_group();
            }
            KeyCode::Char('r') if ctrl => {
                let r = &mut self.rows[self.focus];
                if r.kind == Kind::Secret {
                    r.revealed = !r.revealed;
                }
            }
            KeyCode::Esc => return FormAction::Cancel,
            KeyCode::Tab | KeyCode::Down => self.move_focus(1),
            KeyCode::BackTab | KeyCode::Up => self.move_focus(-1),
            _ => {
                let kind = self.rows[self.focus].kind;
                match (kind, k.code) {
                    (Kind::Bool | Kind::Choice, KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right) => self.cycle(self.focus, 1),
                    (Kind::Bool | Kind::Choice, KeyCode::Left) => self.cycle(self.focus, -1),
                    (Kind::Notes, KeyCode::Enter) => {
                        self.rows[self.focus].input.insert('\n');
                        self.dirty = true;
                    }
                    (Kind::Text | Kind::Secret, KeyCode::Enter) => self.move_focus(1),
                    (Kind::Text | Kind::Secret | Kind::Notes, _) if self.rows[self.focus].input.key(k) => {
                        self.dirty = true;
                    }
                    _ => {}
                }
            }
        }
        FormAction::None
    }

    /// The item JSON to send to `bw`: the original with the form's values applied.
    pub fn to_value(&self) -> Value {
        let mut v = self.base.clone();
        let mut order_u: Vec<usize> = vec![];
        let mut order_f: Vec<usize> = vec![];
        let mut u_uri = std::collections::HashMap::new();
        let mut u_match = std::collections::HashMap::new();
        let mut f_name = std::collections::HashMap::new();
        let mut f_type = std::collections::HashMap::new();
        let mut f_val = std::collections::HashMap::new();
        for r in &self.rows {
            let t = r.input.text.clone();
            let parts: Vec<&str> = r.key.split('.').collect();
            match (r.kind, parts.as_slice()) {
                (Kind::Header | Kind::Fixed, _) => {}
                (_, ["uri", g, what]) => {
                    let g: usize = g.parse().unwrap_or(0);
                    if !order_u.contains(&g) {
                        order_u.push(g);
                    }
                    if *what == "uri" {
                        u_uri.insert(g, t);
                    } else {
                        u_match.insert(g, r.opts[r.sel].1.clone());
                    }
                }
                (_, ["cf", g, what]) => {
                    let g: usize = g.parse().unwrap_or(0);
                    if !order_f.contains(&g) {
                        order_f.push(g);
                    }
                    match *what {
                        "name" => drop(f_name.insert(g, t)),
                        "type" => drop(f_type.insert(g, r.opts[r.sel].1.clone())),
                        _ => drop(f_val.insert(g, t)),
                    }
                }
                (Kind::Bool, _) => {
                    let on = r.sel == 1;
                    if r.key == "reprompt" {
                        v["reprompt"] = json!(on as u8);
                    } else {
                        v[r.key.as_str()] = json!(on);
                    }
                }
                (Kind::Choice, _) => set_path(&mut v, &r.key, r.opts[r.sel].1.clone()),
                _ => {
                    let val = if t.is_empty() && r.key != "name" { Value::Null } else { json!(t) };
                    set_path(&mut v, &r.key, val);
                }
            }
        }
        if self.kind == LOGIN {
            let orig = self.base["login"]["uris"].as_array().cloned().unwrap_or_default();
            let mut out = vec![];
            for g in order_u {
                let uri = u_uri.remove(&g).unwrap_or_default();
                if uri.is_empty() {
                    continue;
                }
                let mut o = orig.get(g).cloned().unwrap_or_else(|| json!({}));
                o["uri"] = json!(uri);
                o["match"] = u_match.remove(&g).unwrap_or(Value::Null);
                out.push(o);
            }
            set_path(&mut v, "login.uris", Value::Array(out));
        }
        let orig = self.base["fields"].as_array().cloned().unwrap_or_default();
        let mut out = vec![];
        for g in order_f {
            let name = f_name.remove(&g).unwrap_or_default();
            let val = f_val.remove(&g).unwrap_or_default();
            if name.is_empty() && val.is_empty() {
                continue;
            }
            let ty = f_type.remove(&g).unwrap_or(json!(0));
            let mut o = orig.get(g).cloned().unwrap_or_else(|| json!({"linkedId": null}));
            o["name"] = json!(name);
            o["type"] = ty.clone();
            o["value"] = if ty == json!(2) {
                json!(if matches!(val.trim().to_lowercase().as_str(), "true" | "yes" | "1" | "x") { "true" } else { "false" })
            } else if ty == json!(3) {
                Value::Null
            } else {
                json!(val)
            };
            out.push(o);
        }
        v["fields"] = Value::Array(out);
        if self.kind == NOTE && v["secureNote"].is_null() {
            v["secureNote"] = json!({"type": 0});
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> Value {
        json!({"id": "1", "type": 1, "name": "Demo", "notes": null, "favorite": false, "reprompt": 0,
            "folderId": null, "x-unknown": {"keep": true},
            "login": {"username": "a@example.com", "password": "pw", "totp": null, "extra": 7,
                "uris": [{"uri": "https://example.com", "match": null, "uriChecksum": "abc"}]},
            "fields": [{"name": "f", "value": "v", "type": 0, "linkedId": null}]})
    }

    #[test]
    fn untouched_form_round_trips_exactly() {
        let f = Form::new(1, login(), &[], Some("1".into()));
        assert_eq!(f.to_value(), login());
    }

    #[test]
    fn edit_keeps_unknown_fields() {
        let mut f = Form::new(1, login(), &[], Some("1".into()));
        f.set_text("name", "Renamed");
        f.set_text("login.password", "new-pw");
        let v = f.to_value();
        assert_eq!(v["name"], "Renamed");
        assert_eq!(v["login"]["password"], "new-pw");
        assert_eq!(v["x-unknown"], json!({"keep": true}));
        assert_eq!(v["login"]["extra"], 7);
        assert_eq!(v["login"]["uris"][0]["uriChecksum"], "abc");
    }

    #[test]
    fn add_and_remove_uris_and_fields() {
        let mut f = Form::new(1, login(), &[], Some("1".into()));
        f.add_uri();
        f.set_text("uri.1.uri", "https://two.example.com");
        f.add_field();
        f.set_text("cf.1.name", "pin");
        f.set_text("cf.1.value", "1234");
        let v = f.to_value();
        assert_eq!(v["login"]["uris"].as_array().unwrap().len(), 2);
        assert_eq!(v["fields"][1]["name"], "pin");
        // Remove the first URI.
        let i = f.rows.iter().position(|r| r.key == "uri.0.uri").unwrap();
        f.focus = i;
        assert!(f.remove_group());
        let v = f.to_value();
        assert_eq!(v["login"]["uris"].as_array().unwrap().len(), 1);
        assert_eq!(v["login"]["uris"][0]["uri"], "https://two.example.com");
    }

    #[test]
    fn hidden_field_values_are_masked() {
        let mut v = login();
        v["fields"] = json!([{"name": "pin", "value": "1234", "type": 1, "linkedId": null}]);
        let mut f = Form::new(1, v.clone(), &[], Some("1".into()));
        let kind = |f: &Form| f.rows.iter().find(|r| r.key == "cf.0.value").unwrap().kind;
        assert_eq!(kind(&f), Kind::Secret);
        // Text: shown; Hidden again: masked. The saved item is unchanged by the masking.
        f.focus = f.rows.iter().position(|r| r.key == "cf.0.type").unwrap();
        f.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(kind(&f), Kind::Text);
        f.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(kind(&f), Kind::Secret);
        assert_eq!(f.to_value(), v);
    }

    #[test]
    fn new_login_starts_with_a_website_row() {
        let mut f = Form::new(1, model::blank(1), &[], None);
        assert!(f.rows.iter().any(|r| r.key == "uri.0.uri"));
        assert!(!f.dirty);
        f.set_text("name", "Site");
        assert_eq!(f.to_value()["login"]["uris"], json!([]));
        f.set_text("uri.0.uri", "https://example.com");
        assert_eq!(f.to_value()["login"]["uris"][0]["uri"], "https://example.com");
        // Ctrl+N adds the next row after it.
        f.add_uri();
        assert!(f.rows.iter().any(|r| r.key == "uri.1.uri"));
        // Editing a saved login with no websites adds no row.
        let mut saved = login();
        saved["login"]["uris"] = json!([]);
        assert!(!Form::new(1, saved, &[], Some("1".into())).rows.iter().any(|r| r.key.starts_with("uri.")));
    }

    #[test]
    fn new_card_maps_every_section() {
        let mut f = Form::new(3, model::blank(3), &[], None);
        f.set_text("name", "Demo Card");
        f.set_text("card.number", "4111111111111111");
        let v = f.to_value();
        assert_eq!(v["type"], 3);
        assert_eq!(v["card"]["number"], "4111111111111111");
        assert!(v["card"]["code"].is_null());
        assert_eq!(v["reprompt"], 0);
    }

    #[test]
    fn folder_and_flags_are_applied() {
        let folders = vec![Folder { id: "f1".into(), name: "Banking".into() }];
        let mut f = Form::new(2, model::blank(2), &folders, None);
        f.focus = 1;
        f.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        f.focus = 2;
        f.key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        let v = f.to_value();
        assert_eq!(v["folderId"], "f1");
        assert_eq!(v["favorite"], true);
        assert_eq!(v["secureNote"]["type"], 0);
    }
}
