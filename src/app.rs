//! Application state, background jobs and input handling.

use crate::bw::{Bw, GenOpts};
use crate::favicon;
use crate::iconcache;
use crate::form::{Form, FormAction, Kind};
use crate::input::Input;
use crate::model::{self, Folder, Item};
use crate::sshgen;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

pub enum Screen {
    /// Asking `bw status` at startup.
    Checking,
    /// Not logged in, or `bw` unusable: the text says what to do.
    Fatal(String),
    Lock,
    Main,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tag {
    Status,
    Unlock,
    Load,
    Sync,
    /// A write; on success the vault is reloaded and the result is the new data.
    Write,
    Gen,
    /// Checks the master password asked by a protected item.
    Verify,
}

pub struct Msg {
    pub tag: Tag,
    /// The job that sent it. A job forgotten by a lock has its answer dropped.
    pub job: u64,
    pub res: Result<String, String>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum NoticeKind {
    Info,
    Ok,
    Warn,
    Error,
}

/// What a mouse click does. Rebuilt on every draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Key(KeyCode, KeyModifiers),
    Side(usize),
    Row(usize),
    Detail(usize),
    Copy(usize),
    Reveal(usize),
    FormRow(usize),
    ChooseRow(usize),
}

pub enum Act {
    /// Return to the form being edited (the user answered no).
    Discard(Box<Form>),
    Trash(String),
    Purge(String),
    DeleteFolder(String),
}

pub struct Confirm {
    pub title: String,
    pub lines: Vec<String>,
    pub act: Act,
    /// When set, the user must type this word to go through.
    pub word: Option<&'static str>,
    pub typed: Input,
}

pub enum ChooseFor {
    NewType,
    /// Move this item to the chosen folder.
    MoveTo(String),
}

pub struct Chooser {
    pub title: String,
    pub opts: Vec<String>,
    pub ids: Vec<Option<String>>,
    pub sel: usize,
    pub purpose: ChooseFor,
}

pub enum PromptFor {
    NewFolder,
    RenameFolder(String),
}

pub struct Prompt {
    pub title: String,
    pub input: Input,
    pub purpose: PromptFor,
}

/// What to do once the master password of a protected item is accepted.
pub enum Then {
    Copy(String),
    Reveal(String),
    Edit,
}

/// The master password asked before a protected item shows its secrets.
pub struct Reprompt {
    pub input: Input,
    pub item_id: String,
    pub then: Then,
    pub error: Option<String>,
}

pub struct GenState {
    pub opts: GenOpts,
    pub result: String,
    pub sel: usize,
}

pub const GEN_ROWS: usize = 8;

pub enum Overlay {
    Gen(Box<GenState>),
    Form(Box<Form>),
    Confirm(Confirm),
    Chooser(Chooser),
    Prompt(Prompt),
    Reprompt(Reprompt),
    Help,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Side,
    List,
    Detail,
}

/// What the item list shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    All,
    Favorites,
    Kind(u8),
    /// Index into `folders`.
    Folder(usize),
    NoFolder,
    Trash,
}

pub struct SideEntry {
    pub side: Side,
    pub label: String,
    pub glyph: &'static str,
    pub count: usize,
}

/// A website icon, by host.
pub enum Icon {
    Loading,
    Missing,
    /// Sent to the terminal under this image id, `cols` cells wide.
    Ready { id: u32, cols: u16 },
}

pub struct App {
    pub bw: Bw,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    pub screen: Screen,
    pub session: Option<Zeroizing<String>>,
    pub password: Input,
    pub lock_error: Option<String>,
    /// Label of the running background job, shown with a spinner.
    pub busy: Option<String>,
    /// Running background jobs: id, kind and label. A lock forgets them all.
    jobs: Vec<(u64, Tag, String)>,
    next_job: u64,
    pub notice: Option<(String, NoticeKind, Instant)>,
    pub items: Vec<Item>,
    pub trash: Vec<Item>,
    pub folders: Vec<Folder>,
    pub last_sync: Option<String>,
    pub last_activity: Instant,
    pub idle_timeout: Duration,
    pub quit: bool,
    pub tick: u64,
    pub hits: Vec<(Rect, Hit)>,
    /// Panels the wheel can scroll, set by the last draw.
    pub scroll_areas: Vec<(Rect, Focus)>,
    pub side_sel: usize,
    pub side_off: usize,
    pub focus: Focus,
    pub list_sel: usize,
    pub list_off: usize,
    pub list_rows: usize,
    pub detail_sel: usize,
    pub detail_off: usize,
    pub detail_rows_h: usize,
    pub filter: Input,
    pub filtering: bool,
    /// Revealed hidden fields, as "item id:field key".
    pub revealed: HashSet<String>,
    /// The protected item whose master password was entered; it stays open until another item is selected.
    granted: Option<String>,
    pub overlay: Option<Overlay>,
    pub gen_opts: GenOpts,
    write_ok: String,
    /// Draw website icons (kitty graphics); set by `main` when the terminal can.
    pub icons_on: bool,
    /// The vault's server URL from `bw status`, for the icon service.
    server: String,
    icons: HashMap<String, Icon>,
    icon_tx: Sender<(String, Option<favicon::Rgba>)>,
    icon_rx: Receiver<(String, Option<favicon::Rgba>)>,
    /// The key of the icons kept on disk, while the vault is open; made at unlock from the master
    /// password, tagged with the unlock it came from.
    icon_key: Option<Arc<iconcache::Key>>,
    key_tx: Sender<(u64, iconcache::Key)>,
    key_rx: Receiver<(u64, iconcache::Key)>,
    /// A key that came before its unlock finished.
    waiting_key: Option<(u64, iconcache::Key)>,
    unlocks: u64,
    next_icon_id: u32,
    /// Escape codes for the terminal, written by `main` before the next draw.
    gfx: String,
}

fn now_hhmm() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Local time is not available without a time crate; show UTC offset-free wall clock via `date`.
    std::process::Command::new("date")
        .arg("+%H:%M")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{secs}"))
}

pub fn idle_from_env() -> Duration {
    // COFFRET_IDLE_MINUTES, or `idle_minutes = N` in ~/.config/coffret/config.toml, default 10.
    if let Some(m) = std::env::var("COFFRET_IDLE_MINUTES").ok().and_then(|v| v.parse::<f64>().ok()) {
        return Duration::from_secs_f64(m.max(0.05) * 60.0);
    }
    let path = std::env::var("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")
        })
        .join("coffret/config.toml");
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=')
                && k.trim() == "idle_minutes"
                && let Ok(m) = v.trim().parse::<f64>()
            {
                return Duration::from_secs_f64(m.max(0.05) * 60.0);
            }
        }
    }
    Duration::from_secs(600)
}

impl App {
    pub fn new(bw: Bw) -> App {
        let (tx, rx) = channel();
        let (icon_tx, icon_rx) = channel();
        let (key_tx, key_rx) = channel();
        let mut app = App {
            bw,
            tx,
            rx,
            screen: Screen::Checking,
            session: None,
            password: Input::default(),
            lock_error: None,
            busy: None,
            jobs: vec![],
            next_job: 1,
            notice: None,
            items: vec![],
            trash: vec![],
            folders: vec![],
            last_sync: None,
            last_activity: Instant::now(),
            idle_timeout: idle_from_env(),
            quit: false,
            tick: 0,
            hits: vec![],
            scroll_areas: vec![],
            side_sel: 0,
            side_off: 0,
            focus: Focus::List,
            list_sel: 0,
            list_off: 0,
            list_rows: 10,
            detail_sel: 0,
            detail_off: 0,
            detail_rows_h: 10,
            filter: Input::default(),
            filtering: false,
            revealed: HashSet::new(),
            granted: None,
            overlay: None,
            gen_opts: GenOpts::default(),
            write_ok: String::new(),
            icons_on: false,
            server: String::new(),
            icons: HashMap::new(),
            icon_tx,
            icon_rx,
            icon_key: None,
            key_tx,
            key_rx,
            waiting_key: None,
            unlocks: 0,
            next_icon_id: 1,
            gfx: String::new(),
        };
        app.check_status();
        app
    }

    pub fn notify(&mut self, text: impl Into<String>, kind: NoticeKind) {
        self.notice = Some((text.into(), kind, Instant::now()));
    }

    /// Run a bw job off the UI thread; the result arrives as a `Msg`.
    pub fn spawn<F>(&mut self, tag: Tag, label: &str, f: F)
    where
        F: FnOnce(&Bw) -> Result<String, String> + Send + 'static,
    {
        let job = self.next_job;
        self.next_job += 1;
        self.jobs.push((job, tag, label.to_string()));
        self.busy = Some(label.to_string());
        let bw = self.bw.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = f(&bw);
            let _ = tx.send(Msg { tag, job, res });
        });
    }

    /// The label of a running job that reads or writes the vault, if any. Only one runs at a
    /// time, so two `bw` processes never change the same data at once.
    pub fn vault_job(&self) -> Option<&str> {
        self.jobs.iter().find(|(_, t, _)| !matches!(t, Tag::Gen | Tag::Verify)).map(|(_, _, l)| l.as_str())
    }

    /// True (after telling the user) when a vault job is running and a new one must wait.
    fn must_wait(&mut self) -> bool {
        match self.vault_job().map(str::to_string) {
            Some(l) => {
                self.notify(format!("Wait until “{l}” finishes"), NoticeKind::Warn);
                true
            }
            None => false,
        }
    }

    /// Forget a finished job. False when the job is unknown: its answer came after a lock.
    fn finish_job(&mut self, job: u64) -> bool {
        let Some(p) = self.jobs.iter().position(|(j, _, _)| *j == job) else { return false };
        self.jobs.remove(p);
        self.busy = self.jobs.last().map(|(_, _, l)| l.clone());
        true
    }

    pub fn check_status(&mut self) {
        if self.vault_job().is_some() {
            return;
        }
        self.screen = Screen::Checking;
        self.spawn(Tag::Status, "Checking bw", |bw| bw.status().map(|v| v.to_string()));
    }

    pub fn session_str(&self) -> Option<String> {
        self.session.as_ref().map(|s| s.to_string())
    }

    pub fn load(&mut self) {
        let Some(sess) = self.session_str() else { return };
        self.spawn(Tag::Load, "Loading vault", move |bw| bw.load_all(&sess).map(model::into_text));
    }

    pub fn sync(&mut self) {
        if self.must_wait() {
            return;
        }
        let Some(sess) = self.session_str() else { return };
        self.spawn(Tag::Sync, "Syncing", move |bw| {
            bw.sync(&sess)?;
            bw.load_all(&sess).map(model::into_text)
        });
    }

    fn start_unlock(&mut self) {
        if self.password.text.is_empty() || self.busy.is_some() {
            return;
        }
        let pw = Zeroizing::new(self.password.text.clone());
        self.lock_error = None;
        // The key of the kept icons, made beside the unlock: Argon2 takes a moment
        self.unlocks += 1;
        if let Some(dir) = iconcache::default_dir() {
            let (pw, tx, n) = (pw.clone(), self.key_tx.clone(), self.unlocks);
            std::thread::spawn(move || {
                if let Some(key) = iconcache::Key::derive(&dir, &pw) {
                    key.prune();
                    let _ = tx.send((n, key));
                }
            });
        }
        self.spawn(Tag::Unlock, "Unlocking", move |bw| {
            let key = bw.unlock(&pw)?;
            // Load right away so the vault shows up as soon as possible.
            let data = bw.load_all(&key)?;
            Ok(model::into_text(serde_json::json!({"session": key, "data": data})))
        });
    }

    /// Forget the session key and every decrypted item, and go back to the lock screen.
    /// Never runs `bw lock`: other tools share the same bw data.
    pub fn lock(&mut self) {
        // Answers from running jobs are dropped when they arrive; a write still finishes in bw.
        self.jobs.clear();
        self.busy = None;
        self.session = None;
        self.icon_key = None;
        self.waiting_key = None;
        self.unlocks += 1;
        self.items.clear();
        self.trash.clear();
        for f in self.folders.iter_mut() {
            f.name.zeroize();
        }
        self.folders.clear();
        self.last_sync = None;
        self.password = Input::default();
        self.revealed.clear();
        self.granted = None;
        self.overlay = None;
        self.filter = Input::default();
        self.filtering = false;
        self.drop_icons();
        self.screen = Screen::Lock;
    }

    /// The icon of a login item's first website, fetched in the background on first use.
    pub fn icon_for(&mut self, item: &Item) -> Option<(u32, u16)> {
        if !self.icons_on || item.kind() != model::LOGIN {
            return None;
        }
        let host = item.uris().iter().find_map(|u| favicon::host_of(u))?;
        match self.icons.get(&host) {
            Some(Icon::Ready { id, cols }) => Some((*id, *cols)),
            Some(_) => None,
            None => {
                self.icons.insert(host.clone(), Icon::Loading);
                let (server, tx, key) = (self.server.clone(), self.icon_tx.clone(), self.icon_key.clone());
                std::thread::spawn(move || {
                    let img = favicon::load(&server, &host, key.as_deref());
                    let _ = tx.send((host, img));
                });
                None
            }
        }
    }

    fn on_icon(&mut self, host: String, img: Option<favicon::Rgba>) {
        // An answer for a fetch started before a lock is dropped.
        if !matches!(self.icons.get(&host), Some(Icon::Loading)) {
            return;
        }
        let icon = match img {
            Some(img) => {
                let (id, cols) = (self.next_icon_id, favicon::cols());
                // The id rides in a 24-bit foreground colour.
                self.next_icon_id = (id % 0xFF_FFFF) + 1;
                self.gfx.push_str(&favicon::transmit(id, &img, cols));
                Icon::Ready { id, cols }
            }
            None => Icon::Missing,
        };
        self.icons.insert(host, icon);
    }

    /// Free every icon in the terminal and forget them.
    fn drop_icons(&mut self) {
        for icon in self.icons.values() {
            if let Icon::Ready { id, .. } = icon {
                self.gfx.push_str(&favicon::delete(*id));
            }
        }
        self.icons.clear();
    }

    /// Terminal escape codes to write before the next draw.
    pub fn take_gfx(&mut self) -> String {
        std::mem::take(&mut self.gfx)
    }

    /// Take new vault data, then wipe it.
    fn apply_data(&mut self, data: &mut Value) {
        let keep = self.selected().map(|i| i.id().to_string());
        self.items = model::parse_items(&data["items"]);
        self.trash = model::parse_items(&data["trash"]);
        self.folders = model::parse_folders(&data["folders"]);
        model::wipe(data);
        if self.side_sel >= self.sides().len() {
            self.side_sel = 0;
        }
        if let Some(id) = keep
            && let Some(p) = self.view().iter().position(|i| i.id() == id)
        {
            self.list_sel = p;
        }
    }

    pub fn on_msg(&mut self, m: Msg) {
        if !self.finish_job(m.job) {
            // The vault was locked while this job ran.
            if let Ok(mut out) = m.res {
                out.zeroize();
            }
            return;
        }
        match (m.tag, m.res) {
            (Tag::Status, Ok(out)) => {
                let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
                self.server = v["serverUrl"].as_str().unwrap_or_default().to_string();
                match v["status"].as_str() {
                    Some("unauthenticated") => {
                        self.screen = Screen::Fatal(
                            "You are not logged in to Bitwarden.".to_string(),
                        )
                    }
                    _ => self.screen = Screen::Lock,
                }
            }
            (Tag::Status, Err(e)) => self.screen = Screen::Fatal(e),
            (Tag::Unlock, Ok(mut out)) => {
                let mut v = model::parse_secret(&mut out);
                self.session = v["session"].as_str().map(|s| Zeroizing::new(s.to_string()));
                if let Some((n, key)) = self.waiting_key.take()
                    && n == self.unlocks
                {
                    self.icon_key = Some(Arc::new(key));
                }
                self.apply_data(&mut v["data"]);
                model::wipe(&mut v);
                self.password = Input::default();
                self.screen = Screen::Main;
                self.item_changed();
                self.last_activity = Instant::now();
                self.sync();
            }
            (Tag::Unlock, Err(e)) => {
                self.password = Input::default();
                self.lock_error = Some(e);
            }
            (Tag::Load, Ok(mut out)) | (Tag::Sync, Ok(mut out)) => {
                let mut v = model::parse_secret(&mut out);
                self.apply_data(&mut v);
                self.clamp_selection();
                if m.tag == Tag::Sync {
                    self.last_sync = Some(now_hhmm());
                    self.notify("Synced", NoticeKind::Ok);
                }
            }
            (Tag::Write, Ok(mut out)) => {
                let mut v = model::parse_secret(&mut out);
                self.apply_data(&mut v);
                self.clamp_selection();
                self.item_changed();
                // Close the form that was saved; any other window stays open.
                if matches!(&self.overlay, Some(Overlay::Form(f)) if f.saving) {
                    self.overlay = None;
                }
                let ok = std::mem::take(&mut self.write_ok);
                self.notify(ok, NoticeKind::Ok);
            }
            (_, Err(e)) if e.to_lowercase().contains("vault is locked") || e.to_lowercase().contains("not logged in") => {
                self.lock();
                self.lock_error = Some("The session ended, unlock again".into());
            }
            (Tag::Write, Err(e)) => {
                if let Some(Overlay::Form(f)) = &mut self.overlay {
                    f.saving = false;
                }
                self.notify(format!("Failed: {e}"), NoticeKind::Error);
            }
            (Tag::Gen, Ok(mut pw)) => {
                if let Some(Overlay::Gen(g)) = &mut self.overlay {
                    g.result.zeroize();
                    g.result = std::mem::take(&mut pw);
                } else if let Some(Overlay::Form(f)) = &mut self.overlay
                    && let Some(key) = f.gen_for.take()
                {
                    // Fill the field that asked, even if the focus has moved on since.
                    f.set_text(&key, &pw);
                    if let Some(r) = f.rows.iter_mut().find(|r| r.key == key) {
                        r.revealed = true;
                    }
                }
                pw.zeroize();
            }
            (Tag::Verify, Ok(key)) => {
                self.session = Some(Zeroizing::new(key));
                if let Some(Overlay::Reprompt(r)) = self.overlay.take() {
                    self.granted = Some(r.item_id.clone());
                    match r.then {
                        Then::Copy(key) => self.copy_field(&key),
                        Then::Reveal(key) => self.reveal_key(&key),
                        Then::Edit => self.open_edit(),
                    }
                }
            }
            (Tag::Verify, Err(e)) => {
                if let Some(Overlay::Reprompt(r)) = &mut self.overlay {
                    r.input = Input::default();
                    r.error = Some(if e.to_lowercase().contains("invalid master password") {
                        "Wrong master password".into()
                    } else {
                        e
                    });
                }
            }
            (Tag::Gen, Err(e)) => self.notify(format!("Generator failed: {e}"), NoticeKind::Error),
            (Tag::Load, Err(e)) => self.notify(format!("Load failed: {e}"), NoticeKind::Error),
            (Tag::Sync, Err(e)) => self.notify(format!("Sync failed: {e}"), NoticeKind::Error),
        }
    }

    pub fn on_tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        while let Ok((n, key)) = self.key_rx.try_recv() {
            // Only from the unlock that opened the vault: a wrong password's key is dropped
            if n == self.unlocks {
                if self.session.is_some() {
                    self.icon_key = Some(Arc::new(key));
                } else {
                    self.waiting_key = Some((n, key));
                }
            }
        }
        while let Ok((host, img)) = self.icon_rx.try_recv() {
            self.on_icon(host, img);
        }
        if let Some((_, _, t)) = &self.notice
            && t.elapsed() > Duration::from_secs(6)
        {
            self.notice = None;
        }
        if matches!(self.screen, Screen::Main) && self.last_activity.elapsed() > self.idle_timeout {
            self.lock();
            self.lock_error = Some("Locked after being idle".into());
        }
    }

    pub fn on_key(&mut self, k: KeyEvent) {
        self.last_activity = Instant::now();
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        match self.screen {
            Screen::Checking => {
                if k.code == KeyCode::Char('q') || k.code == KeyCode::Esc {
                    self.quit = true;
                }
            }
            Screen::Fatal(_) => match k.code {
                KeyCode::Char('r') | KeyCode::Enter => self.check_status(),
                KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
                _ => {}
            },
            Screen::Lock => match k.code {
                KeyCode::Esc => self.quit = true,
                KeyCode::Enter => self.start_unlock(),
                _ => {
                    if self.busy.is_none() {
                        self.lock_error = None;
                        self.password.key(k);
                    }
                }
            },
            Screen::Main => {
                if self.overlay.is_some() {
                    self.overlay_key(k);
                } else {
                    self.main_key(k);
                }
            }
        }
    }

    /// Run a write against bw, then reload the vault. A saved form closes on success.
    /// False when it could not start (another vault job is running, or the vault is locked).
    pub fn write<F>(&mut self, busy: &str, ok: &str, f: F) -> bool
    where
        F: FnOnce(&Bw, &str) -> Result<(), String> + Send + 'static,
    {
        if self.must_wait() {
            return false;
        }
        let Some(sess) = self.session_str() else { return false };
        self.write_ok = ok.to_string();
        self.spawn(Tag::Write, busy, move |bw| {
            f(bw, &sess)?;
            bw.load_all(&sess).map(model::into_text)
        });
        true
    }

    fn open_add(&mut self) {
        self.overlay = Some(Overlay::Chooser(Chooser {
            title: "New item".into(),
            opts: ["Login", "Secure note", "Card", "Identity", "SSH key"].iter().map(|s| s.to_string()).collect(),
            ids: vec![None; 5],
            sel: 0,
            purpose: ChooseFor::NewType,
        }));
    }

    fn open_edit(&mut self) {
        if self.in_trash() {
            self.notify("Restore the item (R) before editing it", NoticeKind::Warn);
            return;
        }
        let Some(item) = self.selected() else { return };
        if self.is_locked(&item) {
            self.ask_password(&item, Then::Edit);
            return;
        }
        let f = Form::new(item.kind(), item.raw.clone(), &self.folders, Some(item.id().to_string()));
        self.overlay = Some(Overlay::Form(Box::new(f)));
    }

    fn save_form(&mut self, f: &mut Form) {
        let v = f.to_value();
        if v["name"].as_str().unwrap_or("").trim().is_empty() {
            self.notify("The name cannot be empty", NoticeKind::Warn);
            return;
        }
        f.saving = match f.edit_id.clone() {
            Some(id) => self.write("Saving", "Saved", move |bw, s| bw.edit_item(s, &id, &v)),
            None => self.write("Saving", "Added", move |bw, s| bw.create_item(s, &v)),
        };
    }

    fn overlay_key(&mut self, k: KeyEvent) {
        let Some(ov) = self.overlay.take() else { return };
        match ov {
            Overlay::Form(mut f) => {
                if f.saving {
                    self.overlay = Some(Overlay::Form(f));
                    return;
                }
                match f.key(k) {
                    FormAction::None => {}
                    FormAction::Save => self.save_form(&mut f),
                    FormAction::Generate => {
                        if f.kind == model::SSH {
                            if f.edit_id.is_some() {
                                self.notify("A saved SSH key cannot be replaced; add a new item", NoticeKind::Warn);
                            } else {
                                match sshgen::generate() {
                                    Ok(k) => f.set_ssh_key(k),
                                    Err(e) => self.notify(format!("Could not make an SSH key: {e}"), NoticeKind::Error),
                                }
                            }
                        } else if f.rows[f.focus].kind == Kind::Secret {
                            f.gen_for = Some(f.rows[f.focus].key.clone());
                            let o = self.gen_opts.clone();
                            let sess = self.session_str();
                            self.spawn(Tag::Gen, "Generating", move |bw| bw.generate(sess.as_deref(), &o));
                        } else {
                            self.notify("Focus a password field first", NoticeKind::Warn);
                        }
                    }
                    FormAction::Cancel => {
                        if f.dirty {
                            self.overlay = Some(Overlay::Confirm(Confirm {
                                title: "Discard changes?".into(),
                                lines: vec!["You changed this item and have not saved it.".into()],
                                act: Act::Discard(f),
                                word: None,
                                typed: Input::default(),
                            }));
                            return;
                        }
                        return;
                    }
                }
                // The write may have replaced the overlay slot already; only restore if empty.
                if self.overlay.is_none() {
                    self.overlay = Some(Overlay::Form(f));
                }
            }
            Overlay::Confirm(mut c) => {
                let yes = match (&c.word, k.code) {
                    (Some(w), KeyCode::Enter) => c.typed.text.trim().eq_ignore_ascii_case(w),
                    (Some(_), _) => {
                        if k.code == KeyCode::Esc {
                            return;
                        }
                        c.typed.key(k);
                        self.overlay = Some(Overlay::Confirm(c));
                        return;
                    }
                    (None, KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter) => true,
                    _ => false,
                };
                let no = matches!(k.code, KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N'));
                if yes {
                    self.run_act(c.act);
                } else if no || c.word.is_none() {
                    if let Act::Discard(f) = c.act {
                        self.overlay = Some(Overlay::Form(f));
                    }
                } else {
                    self.overlay = Some(Overlay::Confirm(c));
                }
            }
            Overlay::Chooser(mut c) => match k.code {
                KeyCode::Esc => {}
                KeyCode::Up | KeyCode::Char('k') => {
                    c.sel = c.sel.saturating_sub(1);
                    self.overlay = Some(Overlay::Chooser(c));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    c.sel = (c.sel + 1).min(c.opts.len().saturating_sub(1));
                    self.overlay = Some(Overlay::Chooser(c));
                }
                KeyCode::Enter => self.choose(c),
                _ => self.overlay = Some(Overlay::Chooser(c)),
            },
            Overlay::Prompt(mut p) => match k.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.finish_prompt(p),
                _ => {
                    p.input.key(k);
                    self.overlay = Some(Overlay::Prompt(p));
                }
            },
            Overlay::Reprompt(mut r) => match k.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if !r.input.is_empty() && !self.must_wait() {
                        let pw = Zeroizing::new(r.input.text.clone());
                        r.error = None;
                        // bw makes a new session key and the old one may stop working: the result replaces it.
                        self.spawn(Tag::Verify, "Checking password", move |bw| bw.unlock(&pw));
                    }
                    self.overlay = Some(Overlay::Reprompt(r));
                }
                _ => {
                    if !self.jobs.iter().any(|(_, t, _)| *t == Tag::Verify) {
                        r.error = None;
                        r.input.key(k);
                    }
                    self.overlay = Some(Overlay::Reprompt(r));
                }
            },
            Overlay::Gen(g) => self.gen_key(g, k),
            Overlay::Help => {}
        }
    }

    fn choose(&mut self, c: Chooser) {
        match c.purpose {
            ChooseFor::NewType => {
                let kind = [model::LOGIN, model::NOTE, model::CARD, model::IDENTITY, model::SSH][c.sel];
                let mut base = model::blank(kind);
                if kind == model::SSH {
                    match sshgen::generate() {
                        Ok(k) => base["sshKey"] = k,
                        Err(e) => {
                            self.notify(format!("Could not make an SSH key: {e}"), NoticeKind::Error);
                            return;
                        }
                    }
                }
                if let Side::Folder(i) = self.side()
                    && let Some(f) = self.folders.get(i)
                {
                    base["folderId"] = Value::String(f.id.clone());
                }
                self.overlay = Some(Overlay::Form(Box::new(Form::new(kind, base, &self.folders, None))));
            }
            ChooseFor::MoveTo(id) => {
                let Some(item) = self.items.iter().find(|i| i.id() == id).cloned() else { return };
                let mut v = item.raw.clone();
                v["folderId"] = match &c.ids[c.sel] {
                    Some(f) => Value::String(f.clone()),
                    None => Value::Null,
                };
                self.write("Moving", "Moved", move |bw, s| bw.edit_item(s, &id, &v));
            }
        }
    }

    fn finish_prompt(&mut self, p: Prompt) {
        let name = p.input.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        match p.purpose {
            PromptFor::NewFolder => self.write("Creating folder", "Folder created", move |bw, s| bw.create_folder(s, &name)),
            PromptFor::RenameFolder(id) => self.write("Renaming folder", "Folder renamed", move |bw, s| bw.rename_folder(s, &id, &name)),
        };
    }

    fn run_act(&mut self, a: Act) {
        match a {
            Act::Discard(_) => {}
            Act::Trash(id) => {
                self.write("Deleting", "Moved to the trash", move |bw, s| bw.delete_item(s, &id, false));
            }
            Act::Purge(id) => {
                self.write("Deleting forever", "Deleted forever", move |bw, s| bw.delete_item(s, &id, true));
            }
            Act::DeleteFolder(id) => {
                if self.write("Deleting folder", "Folder deleted", move |bw, s| bw.delete_folder(s, &id)) {
                    self.side_sel = 0;
                }
            }
        }
    }

    fn ask_trash(&mut self) {
        let Some(item) = self.selected() else { return };
        let id = item.id().to_string();
        if self.in_trash() {
            self.overlay = Some(Overlay::Confirm(Confirm {
                title: "Delete forever?".into(),
                lines: vec![
                    format!("\"{}\" will be deleted permanently.", item.name()),
                    "This cannot be undone.".into(),
                ],
                act: Act::Purge(id),
                word: Some("delete"),
                typed: Input::default(),
            }));
        } else {
            self.overlay = Some(Overlay::Confirm(Confirm {
                title: "Delete item?".into(),
                lines: vec![format!("\"{}\" moves to the trash.", item.name())],
                act: Act::Trash(id),
                word: None,
                typed: Input::default(),
            }));
        }
    }

    fn toggle_favorite(&mut self) {
        if self.in_trash() {
            return;
        }
        let Some(item) = self.selected() else { return };
        let mut v = item.raw.clone();
        let now = !item.favorite();
        v["favorite"] = Value::Bool(now);
        let id = item.id().to_string();
        self.write("Saving", if now { "Added to favorites" } else { "Removed from favorites" }, move |bw, s| bw.edit_item(s, &id, &v));
    }

    fn open_move(&mut self) {
        let Some(item) = self.selected() else { return };
        if self.in_trash() {
            return;
        }
        let mut opts = vec!["No folder".to_string()];
        let mut ids = vec![None];
        for f in &self.folders {
            opts.push(f.name.clone());
            ids.push(Some(f.id.clone()));
        }
        let sel = ids.iter().position(|i| i.as_deref() == item.folder_id()).unwrap_or(0);
        self.overlay = Some(Overlay::Chooser(Chooser {
            title: "Move to folder".into(),
            opts,
            ids,
            sel,
            purpose: ChooseFor::MoveTo(item.id().to_string()),
        }));
    }

    fn folder_key(&mut self, c: char) {
        let Side::Folder(i) = self.side() else {
            if c == 'N' {
                self.overlay = Some(Overlay::Prompt(Prompt { title: "New folder".into(), input: Input::default(), purpose: PromptFor::NewFolder }));
            } else {
                self.notify("Select a folder in the sidebar first", NoticeKind::Warn);
            }
            return;
        };
        let Some(folder) = self.folders.get(i).cloned() else { return };
        match c {
            'N' => self.overlay = Some(Overlay::Prompt(Prompt { title: "New folder".into(), input: Input::default(), purpose: PromptFor::NewFolder })),
            'E' => {
                self.overlay = Some(Overlay::Prompt(Prompt {
                    title: "Rename folder".into(),
                    input: Input::new(&folder.name),
                    purpose: PromptFor::RenameFolder(folder.id),
                }))
            }
            _ => {
                self.overlay = Some(Overlay::Confirm(Confirm {
                    title: "Delete folder?".into(),
                    lines: vec![format!("Folder \"{}\" is deleted. Its items move to No folder.", folder.name)],
                    act: Act::DeleteFolder(folder.id),
                    word: None,
                    typed: Input::default(),
                }))
            }
        }
    }

    fn restore(&mut self) {
        if !self.in_trash() {
            return;
        }
        if let Some(item) = self.selected() {
            let id = item.id().to_string();
            self.write("Restoring", "Restored", move |bw, s| bw.restore_item(s, &id));
        }
    }

    fn open_gen(&mut self) {
        self.overlay = Some(Overlay::Gen(Box::new(GenState { opts: self.gen_opts.clone(), result: String::new(), sel: 0 })));
        self.regen();
    }

    fn regen(&mut self) {
        let o = match &self.overlay {
            Some(Overlay::Gen(g)) => g.opts.clone(),
            _ => self.gen_opts.clone(),
        };
        self.gen_opts = o.clone();
        let sess = self.session_str();
        self.spawn(Tag::Gen, "Generating", move |bw| bw.generate(sess.as_deref(), &o));
    }

    fn gen_key(&mut self, mut g: Box<GenState>, k: KeyEvent) {
        let mut changed = false;
        let delta: i32 = match k.code {
            KeyCode::Left => -1,
            KeyCode::Right | KeyCode::Char(' ') => 1,
            _ => 0,
        };
        // Row order: mode, length, upper, lower, numbers, special, words, separator.
        match k.code {
            KeyCode::Esc => return,
            KeyCode::Up => g.sel = g.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => g.sel = (g.sel + 1).min(GEN_ROWS - 1),
            KeyCode::Char('c') | KeyCode::Char('y') if g.sel != 7 => {
                let r = g.result.clone();
                self.copy("generated password", &r);
            }
            KeyCode::Enter => changed = true,
            KeyCode::Char('r') if g.sel != 7 => changed = true,
            _ if g.sel == 7 => {
                let mut inp = Input::new(&g.opts.separator);
                if inp.key(k) {
                    g.opts.separator = inp.text.clone();
                    changed = true;
                }
            }
            _ if delta != 0 => {
                let o = &mut g.opts;
                match g.sel {
                    0 => o.passphrase = !o.passphrase,
                    1 => o.length = (o.length as i32 + delta).clamp(5, 128) as u32,
                    2 => o.upper = !o.upper,
                    3 => o.lower = !o.lower,
                    4 => o.number = !o.number,
                    5 => o.special = !o.special,
                    6 => o.words = (o.words as i32 + delta).clamp(3, 20) as u32,
                    _ => {}
                }
                changed = true;
            }
            _ => {}
        }
        self.overlay = Some(Overlay::Gen(g));
        if changed {
            self.regen();
        }
    }

    pub fn sides(&self) -> Vec<SideEntry> {
        let n = |f: &dyn Fn(&Item) -> bool| self.items.iter().filter(|i| f(i)).count();
        let mut v = vec![
            SideEntry { side: Side::All, label: "All items".into(), glyph: "▤", count: self.items.len() },
            SideEntry { side: Side::Favorites, label: "Favorites".into(), glyph: "♥", count: n(&|i| i.favorite()) },
        ];
        for (k, label) in [
            (model::LOGIN, "Logins"),
            (model::NOTE, "Secure notes"),
            (model::CARD, "Cards"),
            (model::IDENTITY, "Identities"),
            (model::SSH, "SSH keys"),
        ] {
            v.push(SideEntry { side: Side::Kind(k), label: label.into(), glyph: model::type_glyph(k), count: n(&|i| i.kind() == k) });
        }
        for (idx, f) in self.folders.iter().enumerate() {
            let id = f.id.clone();
            v.push(SideEntry { side: Side::Folder(idx), label: f.name.clone(), glyph: "▸", count: n(&|i| i.folder_id() == Some(id.as_str())) });
        }
        v.push(SideEntry { side: Side::NoFolder, label: "No folder".into(), glyph: "▸", count: n(&|i| i.folder_id().is_none()) });
        v.push(SideEntry { side: Side::Trash, label: "Trash".into(), glyph: "⌫", count: self.trash.len() });
        v
    }

    pub fn side(&self) -> Side {
        self.sides().get(self.side_sel).map(|e| e.side).unwrap_or(Side::All)
    }

    pub fn in_trash(&self) -> bool {
        self.side() == Side::Trash
    }

    /// Items shown in the list: the selected category, narrowed by the filter.
    pub fn view(&self) -> Vec<&Item> {
        let side = self.side();
        let src = if side == Side::Trash { &self.trash } else { &self.items };
        src.iter()
            .filter(|i| match side {
                Side::All | Side::Trash => true,
                Side::Favorites => i.favorite(),
                Side::Kind(k) => i.kind() == k,
                Side::Folder(idx) => self.folders.get(idx).is_some_and(|f| i.folder_id() == Some(f.id.as_str())),
                Side::NoFolder => i.folder_id().is_none(),
            })
            .filter(|i| model::matches(i, &self.filter.text))
            .collect()
    }

    pub fn selected(&self) -> Option<Item> {
        self.view().get(self.list_sel).map(|i| (*i).clone())
    }

    pub fn folder_name(&self, id: Option<&str>) -> String {
        id.and_then(|id| self.folders.iter().find(|f| f.id == id))
            .map(|f| f.name.clone())
            .unwrap_or_default()
    }

    pub fn detail_rows(&self) -> Vec<model::Detail> {
        let Some(item) = self.selected() else { return vec![] };
        let totp = (item.kind() == model::LOGIN && !item.totp().is_empty()).then(|| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            crate::totp::current(item.totp(), now)
        });
        let mut rows = model::details(&item, totp, &self.folder_name(item.folder_id()));
        if self.is_locked(&item) {
            model::lock_rows(&mut rows);
        }
        rows
    }

    /// True for an item that asks for the master password and has not been unlocked yet.
    pub fn is_locked(&self, item: &Item) -> bool {
        item.reprompt() && self.granted.as_deref() != Some(item.id())
    }

    fn ask_password(&mut self, item: &Item, then: Then) {
        self.overlay = Some(Overlay::Reprompt(Reprompt {
            input: Input::default(),
            item_id: item.id().to_string(),
            then,
            error: None,
        }));
    }

    pub fn is_revealed(&self, item_id: &str, key: &str) -> bool {
        self.revealed.contains(&format!("{item_id}:{key}"))
    }

    fn clamp_selection(&mut self) {
        let n = self.view().len();
        if self.list_sel >= n {
            self.list_sel = n.saturating_sub(1);
        }
        let d = self.detail_rows().len();
        if self.detail_sel >= d {
            self.detail_sel = d.saturating_sub(1);
        }
    }

    fn item_changed(&mut self) {
        if self.selected().is_none_or(|i| self.granted.as_deref() != Some(i.id())) {
            self.granted = None;
        }
        self.detail_sel = self.detail_rows().iter().position(|r| r.copy.is_some()).unwrap_or(0);
        self.detail_off = 0;
        self.revealed.clear();
    }

    pub fn copy(&mut self, what: &str, value: &str) {
        if value.is_empty() {
            self.notify(format!("No {what} to copy"), NoticeKind::Warn);
            return;
        }
        match crate::clip::copy(value) {
            Ok(()) => {
                crate::clip::schedule_clear(value);
                self.notify(
                    format!("Copied {what}, clears in {} s", crate::clip::CLEAR_AFTER_SECS),
                    NoticeKind::Ok,
                );
            }
            Err(e) => self.notify(e, NoticeKind::Error),
        }
    }

    fn copy_field(&mut self, key: &str) {
        let rows = self.detail_rows();
        if let Some(r) = rows.iter().find(|r| r.key == key) {
            if r.secret && self.protected(Then::Copy(key.to_string())) {
                return;
            }
            let (label, v) = (r.label.to_lowercase(), r.copy.clone().unwrap_or_default());
            self.copy(&label, &v);
        } else {
            self.notify(format!("This item has no {key}"), NoticeKind::Warn);
        }
    }

    fn copy_selected_detail(&mut self, idx: usize) {
        let rows = self.detail_rows();
        if let Some(r) = rows.get(idx)
            && r.copy.is_some()
            && let Some(v) = r.copy.clone()
        {
            if r.secret && self.protected(Then::Copy(r.key.clone())) {
                return;
            }
            self.copy(&r.label.to_lowercase(), &v);
        }
    }

    /// Asks for the master password when the selected item is locked and the row is one of its
    /// protected rows. True when it asked (the action then runs once the password is accepted).
    fn protected(&mut self, then: Then) -> bool {
        let Some(item) = self.selected() else { return false };
        if !self.is_locked(&item) {
            return false;
        }
        self.ask_password(&item, then);
        true
    }

    fn reveal(&mut self, idx: usize) {
        let rows = self.detail_rows();
        if let Some(r) = rows.get(idx).filter(|r| r.secret) {
            let key = r.key.clone();
            if !self.protected(Then::Reveal(key.clone())) {
                self.reveal_key(&key);
            }
        }
    }

    fn reveal_key(&mut self, key: &str) {
        let Some(item) = self.selected() else { return };
        let rows = self.detail_rows();
        if let Some(r) = rows.iter().find(|r| r.key == key).filter(|r| r.secret) {
            let k = format!("{}:{}", item.id(), r.key);
            if !self.revealed.remove(&k) {
                self.revealed.insert(k);
            }
        }
    }

    fn move_in(&mut self, focus: Focus, delta: isize) {
        let len = match focus {
            Focus::Side => self.sides().len(),
            Focus::List => self.view().len(),
            Focus::Detail => self.detail_rows().len(),
        };
        let cur = match focus {
            Focus::Side => &mut self.side_sel,
            Focus::List => &mut self.list_sel,
            Focus::Detail => &mut self.detail_sel,
        };
        let new = (*cur as isize + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
        let changed = new != *cur;
        *cur = new;
        match focus {
            Focus::Side if changed => {
                self.list_sel = 0;
                self.list_off = 0;
                self.item_changed();
            }
            Focus::List if changed => self.item_changed(),
            _ => {}
        }
        self.clamp_selection();
    }

    fn page(&self) -> isize {
        let h = match self.focus {
            Focus::Side => 8,
            Focus::List => self.list_rows,
            Focus::Detail => self.detail_rows_h,
        };
        h.saturating_sub(1).max(1) as isize
    }

    fn filter_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Esc => {
                self.filter = Input::default();
                self.filtering = false;
                self.list_sel = 0;
                self.item_changed();
            }
            KeyCode::Enter | KeyCode::Down => self.filtering = false,
            _ => {
                if self.filter.key(k) {
                    self.list_sel = 0;
                    self.list_off = 0;
                    self.item_changed();
                }
            }
        }
    }

    fn main_key(&mut self, k: KeyEvent) {
        if self.filtering {
            self.filter_key(k);
            return;
        }
        let page = self.page();
        match k.code {
            KeyCode::Char('q') => {
                if self.jobs.iter().any(|(_, t, _)| *t == Tag::Write) {
                    self.notify("A change is still being saved; quit when it is done (Ctrl+C quits now)", NoticeKind::Warn);
                } else {
                    self.quit = true;
                }
            }
            KeyCode::Char('/') => {
                self.filtering = true;
                self.focus = Focus::List;
            }
            KeyCode::Tab | KeyCode::Right => {
                self.focus = match self.focus {
                    Focus::Side => Focus::List,
                    _ => Focus::Detail,
                }
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.focus = match self.focus {
                    Focus::Detail => Focus::List,
                    _ => Focus::Side,
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_in(self.focus, -1),
            KeyCode::Down | KeyCode::Char('j') => self.move_in(self.focus, 1),
            KeyCode::PageUp => self.move_in(self.focus, -page),
            KeyCode::PageDown => self.move_in(self.focus, page),
            KeyCode::Home => self.move_in(self.focus, isize::MIN / 2),
            KeyCode::End => self.move_in(self.focus, isize::MAX / 2),
            KeyCode::Enter => match self.focus {
                Focus::Side => self.focus = Focus::List,
                Focus::List => self.focus = Focus::Detail,
                Focus::Detail => {
                    let i = self.detail_sel;
                    self.copy_selected_detail(i)
                }
            },
            KeyCode::Esc => match self.focus {
                Focus::Detail => self.focus = Focus::List,
                Focus::List if !self.filter.text.is_empty() => {
                    self.filter = Input::default();
                    self.list_sel = 0;
                    self.item_changed();
                }
                Focus::List => self.focus = Focus::Side,
                Focus::Side => {}
            },
            KeyCode::Char('u') => {
                let id_user = self.detail_rows().iter().any(|r| r.key == "id.username");
                self.copy_field(if id_user { "id.username" } else { "username" })
            }
            KeyCode::Char('p') => self.copy_field("password"),
            KeyCode::Char('t') => self.copy_field("totp"),
            KeyCode::Char('l') => self.copy_field("uri.0"),
            KeyCode::Char('r') => {
                let rows = self.detail_rows();
                let idx = if self.focus == Focus::Detail {
                    self.detail_sel
                } else {
                    // The first hidden field: the password, a card number, a private key…
                    rows.iter().position(|r| r.secret).unwrap_or(0)
                };
                self.reveal(idx);
            }
            KeyCode::Char('s') => self.sync(),
            KeyCode::Char('L') => {
                self.lock();
                self.lock_error = Some("Locked".into());
            }
            KeyCode::Char('a') => self.open_add(),
            KeyCode::Char('d') => self.ask_trash(),
            KeyCode::Char('D') if self.in_trash() => self.ask_trash(),
            KeyCode::Char('R') => self.restore(),
            KeyCode::Char('f') => self.toggle_favorite(),
            KeyCode::Char('m') => self.open_move(),
            KeyCode::Char('g') => self.open_gen(),
            KeyCode::Char(c @ ('N' | 'E' | 'X')) => self.folder_key(c),
            KeyCode::Char('?') | KeyCode::F(1) => self.overlay = Some(Overlay::Help),
            KeyCode::Char('e') => self.open_edit(),
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, m: MouseEvent) {
        // Only clicks and the wheel count as activity: the terminal also reports every pointer
        // move over the window, which must not keep the vault unlocked.
        if matches!(m.kind, MouseEventKind::Down(_) | MouseEventKind::ScrollUp | MouseEventKind::ScrollDown) {
            self.last_activity = Instant::now();
        }
        if !matches!(self.screen, Screen::Main | Screen::Lock | Screen::Fatal(_)) {
            return;
        }
        let inside = |r: &Rect| m.column >= r.x && m.column < r.x + r.width && m.row >= r.y && m.row < r.y + r.height;
        match m.kind {
            MouseEventKind::Down(crossterm::event::MouseButton::Left) => {
                let hit = self.hits.iter().rev().find(|(r, _)| inside(r)).map(|(_, h)| h.clone());
                // With a window open, the panels behind it do not take clicks: a click there
                // would copy, reveal or select something the user cannot see.
                let hit = hit.filter(|h| {
                    self.overlay.is_none()
                        || !matches!(h, Hit::Side(_) | Hit::Row(_) | Hit::Detail(_) | Hit::Copy(_) | Hit::Reveal(_))
                });
                match hit {
                    Some(Hit::Key(code, mods)) => self.on_key(KeyEvent::new(code, mods)),
                    Some(Hit::Side(i)) => {
                        self.focus = Focus::Side;
                        let d = i as isize - self.side_sel as isize;
                        self.move_in(Focus::Side, d);
                    }
                    Some(Hit::Row(i)) => {
                        self.focus = Focus::List;
                        let d = i as isize - self.list_sel as isize;
                        self.move_in(Focus::List, d);
                    }
                    Some(Hit::Detail(i)) => {
                        self.focus = Focus::Detail;
                        self.detail_sel = i;
                    }
                    Some(Hit::Copy(i)) => {
                        self.focus = Focus::Detail;
                        self.detail_sel = i;
                        self.copy_selected_detail(i);
                    }
                    Some(Hit::FormRow(i)) => {
                        if let Some(Overlay::Form(f)) = &mut self.overlay {
                            f.set_focus(i);
                        }
                    }
                    Some(Hit::ChooseRow(i)) => {
                        if let Some(Overlay::Chooser(c)) = &mut self.overlay {
                            c.sel = i;
                        }
                        self.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                    }
                    Some(Hit::Reveal(i)) => {
                        self.focus = Focus::Detail;
                        self.detail_sel = i;
                        self.reveal(i);
                    }
                    None => {}
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let d = if m.kind == MouseEventKind::ScrollUp { -1 } else { 1 };
                match &mut self.overlay {
                    Some(Overlay::Form(f)) => {
                        f.move_focus(d);
                        return;
                    }
                    Some(_) => return,
                    None => {}
                }
                if let Some((_, f)) = self.scroll_areas.iter().find(|(r, _)| inside(r)).cloned() {
                    self.move_in(f, d);
                }
            }
            _ => {}
        }
    }
}
