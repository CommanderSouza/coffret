//! Drawing. ANSI colours only, so the terminal's theme decides the real colours.

use crate::app::{App, Focus, Hit, NoticeKind, Overlay, Screen, Side};
use crate::favicon;
use crate::form::Kind;
use crate::model;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

pub const ACCENT: Color = Color::Blue;
pub const MUTED: Color = Color::Gray;
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn muted() -> Style {
    Style::default().fg(MUTED)
}
pub fn accent() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}
pub fn selected() -> Style {
    Style::default().fg(Color::Black).bg(Color::Cyan)
}

/// Each item type has its own colour, used for its glyph everywhere.
pub fn type_color(t: u8) -> Color {
    match t {
        model::LOGIN => Color::Blue,
        model::NOTE => Color::Yellow,
        model::CARD => Color::Magenta,
        model::IDENTITY => Color::Green,
        model::SSH => Color::Cyan,
        _ => MUTED,
    }
}

fn fg(c: Color) -> Style {
    Style::default().fg(c)
}

pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

pub fn spinner(tick: u64) -> &'static str {
    SPINNER[tick as usize % SPINNER.len()]
}

pub fn block(title: &str, focused: bool) -> Block<'static> {
    let color = if focused { ACCENT } else { MUTED };
    let b = Block::default().borders(Borders::ALL).border_style(Style::default().fg(color));
    if title.is_empty() {
        b
    } else {
        b.title(Span::styled(format!(" {title} "), if focused { accent() } else { muted() }))
    }
}

/// The bottom line: clickable keys. Registers a hit rectangle per item.
pub fn key_bar(app: &mut App, f: &mut Frame, area: Rect, items: &[(&str, &str, KeyCode, KeyModifiers)]) {
    const ESSENTIAL: [&str; 11] = ["?", "q", "Esc", "Enter", "^S", "a", "e", "d", "y", "n", "R"];
    let mut items: Vec<_> = items.to_vec();
    let width = |v: &Vec<(&str, &str, KeyCode, KeyModifiers)>| -> usize {
        v.iter().map(|(k, a, ..)| k.chars().count() + a.chars().count() + 4).sum()
    };
    while width(&items) > area.width as usize {
        match items.iter().rposition(|i| !ESSENTIAL.contains(&i.0)) {
            Some(p) => {
                items.remove(p);
            }
            None => break,
        }
    }
    let total = width(&items);
    let items = &items[..];
    let mut x = area.x + (area.width.saturating_sub(total as u16)) / 2;
    let mut spans = vec![];
    for (key, action, code, mods) in items {
        let w = (key.chars().count() + action.chars().count() + 1) as u16;
        if x + w > area.x + area.width {
            break;
        }
        app.hits.push((Rect::new(x, area.y, w, 1), Hit::Key(*code, *mods)));
        spans.push(Span::styled(key.to_string(), accent()));
        spans.push(Span::styled(format!(" {action}"), muted()));
        spans.push(Span::raw("   "));
        x += w + 3;
    }
    let line = Line::from(spans).alignment(Alignment::Center);
    f.render_widget(Paragraph::new(line), area);
}

pub fn notice_line(app: &App, f: &mut Frame, area: Rect) {
    let mut spans = vec![];
    if let Some(b) = &app.busy {
        spans.push(Span::styled(format!("{} {b}…", spinner(app.tick)), Style::default().fg(Color::Cyan)));
    } else if let Some((t, kind, _)) = &app.notice {
        let (g, c) = match kind {
            NoticeKind::Info => ("ⓘ", ACCENT),
            NoticeKind::Ok => ("✓", Color::Green),
            NoticeKind::Warn => ("⚠", Color::Yellow),
            NoticeKind::Error => ("✗", Color::Red),
        };
        spans.push(Span::styled(format!("{g} {t}"), Style::default().fg(c)));
    } else if let Some(t) = &app.last_sync
        && matches!(app.screen, Screen::Main)
    {
        spans.push(Span::styled(format!("last sync {t}"), muted()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).alignment(Alignment::Center), area);
}

pub fn draw(f: &mut Frame, app: &mut App) {
    app.hits.clear();
    let area = f.area();
    let [body, notice, keys] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(1), Constraint::Length(1)]).areas(area);
    match app.screen {
        Screen::Checking => draw_message(f, body, "Coffret", "Checking the Bitwarden CLI…", false),
        Screen::Fatal(_) => draw_fatal(f, app, body),
        Screen::Lock => draw_lock(f, app, body),
        Screen::Main => draw_main(f, app, body),
    }
    if matches!(app.screen, Screen::Main) {
        draw_overlay(f, app, body);
    }
    notice_line(app, f, notice);
    let items: Vec<(&str, &str, KeyCode, KeyModifiers)> = match app.screen {
        Screen::Lock => vec![
            ("Enter", "unlock", KeyCode::Enter, KeyModifiers::NONE),
            ("Esc", "quit", KeyCode::Esc, KeyModifiers::NONE),
        ],
        Screen::Fatal(_) => vec![
            ("r", "check again", KeyCode::Char('r'), KeyModifiers::NONE),
            ("q", "quit", KeyCode::Char('q'), KeyModifiers::NONE),
        ],
        Screen::Main => {
            let n = KeyModifiers::NONE;
            let c = |ch| KeyCode::Char(ch);
            let mut v: KeyItems = vec![];
            if app.in_trash() {
                v.push(("R", "restore", c('R'), n));
                v.push(("D", "delete forever", c('D'), n));
            } else {
                v.push(("a", "add", c('a'), n));
                v.push(("e", "edit", c('e'), n));
                v.push(("d", "delete", c('d'), n));
                v.push(("f", "favorite", c('f'), n));
                v.push(("m", "move", c('m'), n));
            }
            v.extend([
                ("u", "user", c('u'), n),
                ("p", "pass", c('p'), n),
                ("t", "totp", c('t'), n),
                ("l", "url", c('l'), n),
                ("r", "reveal", c('r'), n),
                ("/", "filter", c('/'), n),
                ("g", "generate", c('g'), n),
                ("s", "sync", c('s'), n),
                ("Tab", "panel", KeyCode::Tab, n),
                ("N", "new folder", c('N'), n),
                ("?", "help", c('?'), n),
                ("q", "quit", c('q'), n),
            ]);
            v
        }
        Screen::Checking => vec![("q", "quit", KeyCode::Char('q'), KeyModifiers::NONE)],
    };
    let ov_items = overlay_keys(app);
    let items = ov_items.unwrap_or(items);
    key_bar(app, f, keys, &items);
}

type KeyItems = Vec<(&'static str, &'static str, KeyCode, KeyModifiers)>;

fn overlay_keys(app: &App) -> Option<KeyItems> {
    let ctrl = KeyModifiers::CONTROL;
    let none = KeyModifiers::NONE;
    Some(match app.overlay.as_ref()? {
        Overlay::Form(f) => {
            let mut v: KeyItems = vec![
                ("^S", "save", KeyCode::Char('s'), ctrl),
                ("Esc", "cancel", KeyCode::Esc, none),
                ("Tab", "next", KeyCode::Tab, none),
                ("^G", "generate", KeyCode::Char('g'), ctrl),
                ("^R", "reveal", KeyCode::Char('r'), ctrl),
            ];
            if f.kind == crate::model::LOGIN {
                v.push(("^N", "add url", KeyCode::Char('n'), ctrl));
            }
            v.push(("^F", "add field", KeyCode::Char('f'), ctrl));
            v.push(("^D", "remove", KeyCode::Char('d'), ctrl));
            v
        }
        Overlay::Confirm(c) if c.word.is_some() => vec![
            ("Enter", "confirm", KeyCode::Enter, none),
            ("Esc", "cancel", KeyCode::Esc, none),
        ],
        Overlay::Confirm(_) => vec![
            ("y", "yes", KeyCode::Char('y'), none),
            ("n", "no", KeyCode::Char('n'), none),
        ],
        Overlay::Chooser(_) => vec![
            ("↑↓", "move", KeyCode::Down, none),
            ("Enter", "choose", KeyCode::Enter, none),
            ("Esc", "cancel", KeyCode::Esc, none),
        ],
        Overlay::Prompt(_) => vec![
            ("Enter", "ok", KeyCode::Enter, none),
            ("Esc", "cancel", KeyCode::Esc, none),
        ],
        Overlay::Reprompt(_) => vec![
            ("Enter", "unlock", KeyCode::Enter, none),
            ("Esc", "cancel", KeyCode::Esc, none),
        ],
        Overlay::Gen(_) => vec![
            ("↑↓", "option", KeyCode::Down, none),
            ("←→", "change", KeyCode::Right, none),
            ("r", "regenerate", KeyCode::Char('r'), none),
            ("c", "copy", KeyCode::Char('c'), none),
            ("Esc", "close", KeyCode::Esc, none),
        ],
        Overlay::Help => vec![("Esc", "close", KeyCode::Esc, none)],
    })
}

/// A window of `text` that keeps the cursor visible, and the cursor column in it.
fn window(text: &str, cur: usize, w: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let start = (cur + 1).saturating_sub(w);
    let shown: String = chars.iter().skip(start).take(w).collect();
    (shown, cur - start)
}

fn draw_overlay(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(ov) = app.overlay.take() else { return };
    match &ov {
        Overlay::Form(form) => draw_form(f, app, area, form),
        Overlay::Chooser(c) => {
            let r = centered(area, 36, c.opts.len() as u16 + 2);
            f.render_widget(Clear, r);
            let blk = block(&c.title, true);
            let inner = blk.inner(r);
            f.render_widget(blk, r);
            for (i, o) in c.opts.iter().enumerate().take(inner.height as usize) {
                let rr = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
                let st = if i == c.sel { selected() } else { Style::default() };
                f.render_widget(Paragraph::new(format!("{}{}", if i == c.sel { "▌ " } else { "  " }, o)).style(st), rr);
                app.hits.push((rr, Hit::ChooseRow(i)));
            }
        }
        Overlay::Confirm(c) => {
            let mut lines: Vec<Line> = c.lines.iter().map(|l| Line::raw(l.clone())).collect();
            lines.push(Line::raw(""));
            if let Some(w) = c.word {
                lines.push(Line::from(vec![
                    Span::styled(format!("Type {w} to confirm: "), muted()),
                    Span::raw(format!("{}▏", c.typed.text)),
                ]));
            } else {
                lines.push(Line::from(vec![
                    Span::styled("y", accent()),
                    Span::styled(" yes   ", muted()),
                    Span::styled("n", accent()),
                    Span::styled(" no", muted()),
                ]));
            }
            let w = 64.min(area.width);
            let r = centered(area, w, lines.len() as u16 + 2);
            f.render_widget(Clear, r);
            let color = if c.word.is_some() { Color::Red } else { Color::Yellow };
            let blk = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(color))
                .title(Span::styled(format!(" ⚠ {} ", c.title), Style::default().fg(color).add_modifier(Modifier::BOLD)));
            f.render_widget(Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).block(blk), r);
        }
        Overlay::Prompt(p) => {
            let r = centered(area, 50, 3);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(format!("{}▏", p.input.text)).block(block(&p.title, true)),
                r,
            );
        }
        Overlay::Reprompt(r) => {
            let masked = "•".repeat(r.input.len());
            let cursor = if app.busy.is_some() { "" } else { "▏" };
            let mut lines = vec![
                Line::from("This item asks for the master password"),
                Line::raw(""),
                Line::from(vec![Span::styled("Master password ", muted()), Span::raw(format!("{masked}{cursor}"))]),
            ];
            if let Some(e) = &r.error {
                lines.push(Line::from(Span::styled(format!("✗ {e}"), Style::default().fg(Color::Red))));
            }
            let rect = centered(area, 56.min(area.width), lines.len() as u16 + 2);
            f.render_widget(Clear, rect);
            f.render_widget(Paragraph::new(lines).block(block("⚿ Protected item", true)), rect);
        }
        Overlay::Gen(g) => draw_gen(f, area, g),
        Overlay::Help => draw_help(f, area, app.idle_timeout.as_secs()),
    }
    app.overlay = Some(ov);
}

fn draw_form(f: &mut Frame, app: &mut App, area: Rect, form: &crate::form::Form) {
    let r = centered(area, 82.min(area.width), area.height);
    f.render_widget(Clear, r);
    let blk = block(&format!("✎ {}", form.title), true);
    let inner = blk.inner(r);
    f.render_widget(blk, r);
    let rows_h = inner.height.saturating_sub(2) as usize;
    let off = {
        // Keep the focused row visible without changing the form's own state (draw is read-only).
        follow(form.focus, form.off, rows_h)
    };
    let label_w = 22usize;
    let val_w = (inner.width as usize).saturating_sub(label_w + 3).max(8);
    for (n, row) in form.rows.iter().enumerate().skip(off).take(rows_h) {
        let y = inner.y + (n - off) as u16;
        let rr = Rect::new(inner.x, y, inner.width, 1);
        if row.kind == Kind::Header {
            let t = format!("── {} {}", row.label, "─".repeat((inner.width as usize).saturating_sub(row.label.chars().count() + 4)));
            f.render_widget(Paragraph::new(t).style(muted()), rr);
            continue;
        }
        let focused = n == form.focus;
        let label = pad(&row.label, label_w);
        let value: Vec<Span> = match row.kind {
            Kind::Bool => vec![Span::raw(if row.sel == 1 { "[x]" } else { "[ ]" })],
            Kind::Choice => vec![Span::raw(format!("‹ {} ›", row.opts[row.sel].0))],
            Kind::Fixed => vec![Span::styled(clip_to(&row.input.text, val_w), muted())],
            _ => {
                let t = row.input.text.replace('\n', "⏎");
                let t = if row.kind == Kind::Secret && !row.revealed { "•".repeat(row.input.len()) } else { t };
                if focused {
                    let (w, c) = window(&t, row.input.cur.min(t.chars().count()), val_w - 1);
                    let before: String = w.chars().take(c).collect();
                    let after: String = w.chars().skip(c).collect();
                    vec![Span::raw(before), Span::styled("▏", accent()), Span::raw(after)]
                } else {
                    vec![Span::raw(clip_to(&t, val_w))]
                }
            }
        };
        let mut spans = vec![
            Span::styled(if focused { "▌" } else { " " }, accent()),
            Span::styled(label, if focused { accent() } else { muted() }),
            Span::raw(" "),
        ];
        spans.extend(value);
        f.render_widget(Paragraph::new(Line::from(spans)), rr);
        app.hits.push((rr, Hit::FormRow(n)));
    }
    // Buttons.
    let y = inner.y + inner.height.saturating_sub(1);
    let mut x = inner.x + 1;
    let ctrl = KeyModifiers::CONTROL;
    let buttons: Vec<(&str, KeyCode, KeyModifiers, Color)> = vec![
        ("✓ Save ^S", KeyCode::Char('s'), ctrl, Color::Green),
        ("✗ Cancel Esc", KeyCode::Esc, KeyModifiers::NONE, Color::Red),
        ("+ URL ^N", KeyCode::Char('n'), ctrl, Color::Cyan),
        ("+ Field ^F", KeyCode::Char('f'), ctrl, Color::Cyan),
        ("⚄ Generate ^G", KeyCode::Char('g'), ctrl, Color::Cyan),
    ];
    for (label, code, mods, color) in buttons {
        if label.contains("URL") && form.kind != crate::model::LOGIN {
            continue;
        }
        let w = label.chars().count() as u16 + 2;
        if x + w > inner.x + inner.width {
            break;
        }
        let rr = Rect::new(x, y, w, 1);
        f.render_widget(Paragraph::new(format!(" {label} ")).style(Style::default().fg(color)), rr);
        app.hits.push((rr, Hit::Key(code, mods)));
        x += w + 1;
    }
    if form.saving {
        f.render_widget(Paragraph::new("saving…").style(muted()), Rect::new(inner.x + inner.width.saturating_sub(10), y, 9, 1));
    }
}

fn draw_gen(f: &mut Frame, area: Rect, g: &crate::app::GenState) {
    let r = centered(area, 56.min(area.width), 15.min(area.height));
    f.render_widget(Clear, r);
    let blk = block("⚄ Generator", true);
    let inner = blk.inner(r);
    f.render_widget(blk, r);
    let o = &g.opts;
    let onoff = |b: bool| if b { "[x]" } else { "[ ]" };
    let rows: Vec<(&str, String)> = vec![
        ("Type", format!("‹ {} ›", if o.passphrase { "Passphrase" } else { "Password" })),
        ("Length", format!("‹ {} ›", o.length)),
        ("Uppercase", onoff(o.upper).into()),
        ("Lowercase", onoff(o.lower).into()),
        ("Numbers", onoff(o.number).into()),
        ("Special", onoff(o.special).into()),
        ("Words", format!("‹ {} ›", o.words)),
        ("Separator", format!("{}{}", o.separator, if g.sel == 7 { "▏" } else { "" })),
    ];
    let res = if g.result.is_empty() { "…".to_string() } else { g.result.clone() };
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(clip_to(&res, inner.width as usize), Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)))).alignment(Alignment::Center),
        Rect::new(inner.x, inner.y + 1, inner.width, 1),
    );
    for (i, (label, val)) in rows.iter().enumerate() {
        let dim = (o.passphrase && (1..=5).contains(&i)) || (!o.passphrase && i >= 6);
        let rr = Rect::new(inner.x, inner.y + 3 + i as u16, inner.width, 1);
        let sel = i == g.sel;
        let st = if dim { muted().add_modifier(Modifier::DIM) } else if sel { accent() } else { Style::default() };
        f.render_widget(Paragraph::new(format!("{}{} {}", if sel { "▌" } else { " " }, pad(label, 14), val)).style(st), rr);
    }
}

fn draw_help(f: &mut Frame, area: Rect, idle_secs: u64) {
    let idle = match idle_secs {
        s if s < 60 => format!("after {s} idle seconds the session key is dropped"),
        60..=119 => "after 1 idle minute the session key is dropped".to_string(),
        s => format!("after {} idle minutes the session key is dropped", s / 60),
    };
    let rows: [(&str, &str); 27] = [
        ("↑↓ PgUp PgDn", "move in the focused panel"),
        ("Tab / ← →", "switch panel (sidebar, list, details)"),
        ("Enter", "go deeper; in details, copy the field"),
        ("/", "filter by name, user, URL or notes (Esc clears)"),
        ("u p t l", "copy username, password, one-time code, first URL"),
        ("r", "reveal or hide a hidden field"),
        ("⚿", "items marked ⚿ ask for the master password before showing secrets"),
        ("a", "add an item (login, note, card, identity, SSH key)"),
        ("e", "edit the selected item"),
        ("d", "delete (moves to the trash, asks first)"),
        ("f", "toggle favorite"),
        ("m", "move the item to a folder"),
        ("N E X", "new, rename, delete a folder (select it first)"),
        ("R", "restore from the trash"),
        ("D", "delete forever, in the trash (type delete)"),
        ("g", "password and passphrase generator"),
        ("s", "sync with the server"),
        ("L", "lock now"),
        ("? F1", "this help"),
        ("q", "quit (the vault stays unlocked for other tools)"),
        ("Ctrl+C", "quit at once, even while a change is being saved"),
        ("", ""),
        ("In a form", "Tab next, ^S save, Esc cancel, ^G generate (or a new SSH key)"),
        ("", "^N add URL, ^F add field, ^D remove, ^R reveal"),
        ("Mouse", "click selects or presses a button, wheel scrolls"),
        ("Clipboard", "cleared after 30 s if unchanged"),
        ("Lock", &idle),
    ];
    let r = centered(area, 84.min(area.width), (rows.len() as u16 + 2).min(area.height));
    f.render_widget(Clear, r);
    let lines: Vec<Line> = rows
        .iter()
        .map(|(k, d)| Line::from(vec![Span::styled(pad(k, 14), accent()), Span::raw(d.to_string())]))
        .collect();
    f.render_widget(Paragraph::new(lines).block(block("? Help", true)), r);
}

fn draw_message(f: &mut Frame, area: Rect, title: &str, text: &str, _err: bool) {
    let r = centered(area, 60, 5);
    let p = Paragraph::new(text.to_string()).alignment(Alignment::Center).block(block(title, true));
    f.render_widget(Clear, r);
    f.render_widget(p, r);
}

fn draw_fatal(f: &mut Frame, app: &App, area: Rect) {
    let Screen::Fatal(msg) = &app.screen else { return };
    let mut lines = vec![Line::from(Span::styled(format!("✗ {msg}"), Style::default().fg(Color::Red))), Line::raw("")];
    // The advice fits the problem: no bw at all, not logged in, or anything else bw said.
    if msg.starts_with("cannot run") {
        lines.push(Line::from("Install the Bitwarden CLI, then press r:"));
        lines.push(Line::from(Span::styled("  sudo pacman -S bitwarden-cli", accent())));
        lines.push(Line::from(Span::styled("  or set COFFRET_BW to the bw to run", muted())));
    } else if msg.contains("not logged in") {
        lines.push(Line::from("Log in once in a terminal, then press r:"));
        lines.push(Line::from(Span::styled("  bw config server <your server url>", accent())));
        lines.push(Line::from(Span::styled("  bw login", accent())));
    } else {
        lines.push(Line::from("This is what bw answered. Press r to try again."));
    }
    let w = 72.min(area.width);
    let inner_w = w.saturating_sub(2).max(1) as usize;
    let h: usize = lines.iter().map(|l| l.width().div_ceil(inner_w).max(1)).sum();
    let r = centered(area, w, h as u16 + 2);
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .block(block("⚿ Coffret", true)),
        r,
    );
}

fn draw_lock(f: &mut Frame, app: &App, area: Rect) {
    let masked: String = "•".repeat(app.password.len());
    let mut lines = vec![
        Line::from(Span::styled("⚿", accent())).alignment(Alignment::Center),
        Line::from("The vault is locked").alignment(Alignment::Center),
        Line::raw(""),
        Line::from(vec![
            Span::styled("Master password ", muted()),
            Span::raw(format!("{masked}{}", if app.busy.is_some() { "" } else { "▏" })),
        ])
        .alignment(Alignment::Center),
        Line::raw(""),
    ];
    if let Some(e) = &app.lock_error {
        lines.push(Line::from(Span::styled(format!("✗ {e}"), Style::default().fg(Color::Red))).alignment(Alignment::Center));
    }
    let r = centered(area, 56, 9);
    f.render_widget(Clear, r);
    f.render_widget(Paragraph::new(lines).block(block("Coffret", true)), r);
}

/// Keep the selected row inside a window of `h` rows.
pub fn follow(sel: usize, off: usize, h: usize) -> usize {
    if h == 0 {
        0
    } else if sel < off {
        sel
    } else if sel >= off + h {
        sel + 1 - h
    } else {
        off
    }
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w {
        s.chars().take(w).collect()
    } else {
        format!("{s}{}", " ".repeat(w - n))
    }
}

fn clip_to(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(w.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn draw_main(f: &mut Frame, app: &mut App, area: Rect) {
    let wide = area.width >= 96;
    let (side_r, list_r, det_r) = if wide {
        let [a, b, c] = Layout::horizontal([
            Constraint::Length(24),
            Constraint::Percentage(38),
            Constraint::Min(30),
        ])
        .areas(area);
        (Some(a), Some(b), Some(c))
    } else {
        match app.focus {
            Focus::Side => (Some(area), None, None),
            Focus::List => (None, Some(area), None),
            Focus::Detail => (None, None, Some(area)),
        }
    };
    if let Some(r) = side_r {
        draw_side(f, app, r);
    }
    if let Some(r) = list_r {
        draw_list(f, app, r);
    }
    if let Some(r) = det_r {
        draw_detail(f, app, r);
    }
}

fn draw_side(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Side;
    let title = Line::from(vec![Span::styled(" ⚿ Coffret ", accent())]);
    let blk = block("", focused).title(title);
    let inner = blk.inner(area);
    f.render_widget(blk, area);
    app.scroll_areas.push((area, Focus::Side));
    let entries = app.sides();
    let h = inner.height as usize;
    app.side_off = follow(app.side_sel, app.side_off, h);
    for (n, e) in entries.iter().enumerate().skip(app.side_off).take(h) {
        let y = inner.y + (n - app.side_off) as u16;
        let r = Rect::new(inner.x, y, inner.width, 1);
        let sel = n == app.side_sel;
        let count = e.count.to_string();
        let label_w = (r.width as usize).saturating_sub(count.len() + 4);
        let glyph_c = match e.side {
            Side::All => ACCENT,
            Side::Favorites | Side::Trash => Color::Red,
            Side::Kind(k) => type_color(k),
            Side::Folder(_) => Color::Yellow,
            Side::NoFolder => MUTED,
        };
        let spans = if sel && focused {
            vec![Span::raw(format!("▌{} {} {count}", e.glyph, pad(&clip_to(&e.label, label_w), label_w)))]
        } else {
            let bold = if sel { Modifier::BOLD } else { Modifier::empty() };
            vec![
                Span::styled(if sel { "▌" } else { " " }, fg(ACCENT)),
                Span::styled(e.glyph, fg(glyph_c)),
                Span::raw(" "),
                Span::styled(pad(&clip_to(&e.label, label_w), label_w), Style::default().add_modifier(bold)),
                Span::raw(" "),
                Span::styled(count, if e.count == 0 { muted() } else { fg(ACCENT) }),
            ]
        };
        let st = if sel && focused { selected() } else { Style::default() };
        f.render_widget(Paragraph::new(Line::from(spans)).style(st), r);
        app.hits.push((r, Hit::Side(n)));
    }
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::List;
    let entries = app.sides();
    let name = entries.get(app.side_sel).map(|e| e.label.clone()).unwrap_or_default();
    let count = app.view().len();
    let blk = block("", focused)
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled(format!(" {name} "), selected().add_modifier(Modifier::BOLD)),
            Span::raw(" "),
        ]))
        .title_top(Line::from(Span::styled(format!(" {count} "), muted())).right_aligned());
    let inner = blk.inner(area);
    f.render_widget(blk, area);
    app.scroll_areas.push((area, Focus::List));
    let mut body = inner;
    if app.filtering || !app.filter.text.is_empty() {
        let r = Rect::new(inner.x, inner.y, inner.width, 1);
        let cursor = if app.filtering { "▏" } else { "" };
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("⌕ ", accent()),
                Span::raw(format!("{}{cursor}", app.filter.text)),
            ])),
            r,
        );
        body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height.saturating_sub(1));
    }
    let view: Vec<model::Item> = app.view().into_iter().cloned().collect();
    if view.is_empty() {
        let msg = if app.filter.text.is_empty() { "Nothing here yet" } else { "No match" };
        f.render_widget(Paragraph::new(msg).style(muted()).alignment(Alignment::Center), Rect::new(body.x, body.y + body.height / 2, body.width, 1));
        return;
    }
    let rows = (body.height / 2) as usize;
    app.list_rows = rows.max(1);
    app.list_off = follow(app.list_sel, app.list_off, rows);
    let w = body.width as usize;
    let sel_i = app.list_sel;
    let off = app.list_off;
    for (n, it) in view.iter().enumerate().skip(off).take(rows) {
        let r = Rect::new(body.x, body.y + ((n - off) * 2) as u16, body.width, 2);
        let sel = n == sel_i;
        let name = pad(&clip_to(it.name(), w.saturating_sub(6)), w.saturating_sub(6));
        let fav = if it.favorite() { "♥" } else { " " };
        let lock = if it.reprompt() { "⚿" } else { " " };
        let l2 = pad(&clip_to(&format!("   {}", it.summary()), w), w);
        let marker = if sel { "▌" } else { " " };
        let glyph = model::type_glyph(it.kind());
        let lines = if sel && focused {
            vec![
                Line::from(format!("{marker}{glyph} {name} {fav}{lock}")).style(selected().add_modifier(Modifier::BOLD)),
                Line::from(l2).style(selected()),
            ]
        } else {
            vec![
                Line::from(vec![
                    Span::styled(marker, fg(ACCENT)),
                    Span::styled(glyph, fg(type_color(it.kind()))),
                    Span::raw(" "),
                    Span::styled(name, if sel { accent() } else { Style::default().add_modifier(Modifier::BOLD) }),
                    Span::raw(" "),
                    Span::styled(fav, fg(Color::Red)),
                    Span::styled(lock, fg(Color::Yellow)),
                ]),
                Line::styled(l2, muted()),
            ]
        };
        f.render_widget(Paragraph::new(lines), r);
        app.hits.push((r, Hit::Row(n)));
    }
    if view.len() > rows {
        let thumb = scroll_thumb(inner, view.len(), rows, app.list_off);
        f.render_widget(Paragraph::new("┃").style(Style::default().fg(ACCENT)), thumb);
    }
}

/// A one-cell scroll thumb on the right border.
fn scroll_thumb(inner: Rect, total: usize, shown: usize, off: usize) -> Rect {
    let h = inner.height.max(1) as usize;
    let y = if total <= shown { 0 } else { off * (h - 1) / (total - shown).max(1) };
    Rect::new(inner.x + inner.width, inner.y + y.min(h - 1) as u16, 1, 1)
}

fn draw_detail(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Detail;
    let item = app.selected();
    let name_st = if focused { accent() } else { Style::default().add_modifier(Modifier::BOLD) };
    let title = match &item {
        Some(i) => Line::from(vec![
            Span::raw(" "),
            Span::styled(model::type_glyph(i.kind()), fg(type_color(i.kind()))),
            Span::styled(format!(" {} ", clip_to(i.name(), area.width.saturating_sub(10) as usize)), name_st),
        ]),
        None => Line::from(Span::styled(" ⓘ Details ", name_st)),
    };
    let blk = block("", focused).title(title);
    let inner = blk.inner(area);
    f.render_widget(blk, area);
    app.scroll_areas.push((area, Focus::Detail));
    let Some(item) = item else {
        f.render_widget(Paragraph::new("Select an item").style(muted()).alignment(Alignment::Center), Rect::new(inner.x, inner.y + inner.height / 2, inner.width, 1));
        return;
    };
    let rows = app.detail_rows();
    let label_w = 18usize;
    let btn_w = 8usize;
    let val_w = (inner.width as usize).saturating_sub(label_w + btn_w + 2).max(8);
    // Lay every row out as lines first, so the scroll follows the selected row.
    let mut lines: Vec<(usize, Line)> = vec![];
    let mut first_line_of = vec![];
    // The website icon goes above the fields, then a blank line. Its lines belong to no row.
    if let Some((id, cols)) = app.icon_for(&item) {
        let st = Style::default().fg(Color::Rgb((id >> 16) as u8, (id >> 8) as u8, id as u8));
        for r in 0..favicon::ROWS {
            let mut spans = vec![Span::raw(" ")];
            spans.extend((0..cols).map(|c| Span::styled(favicon::placeholder(r, c), st)));
            lines.push((usize::MAX, Line::from(spans)));
        }
        lines.push((usize::MAX, Line::raw("")));
    }
    for (n, r) in rows.iter().enumerate() {
        first_line_of.push(lines.len());
        let shown = if r.secret && !app.is_revealed(item.id(), &r.key) {
            "••••••••••".to_string()
        } else {
            // The terminal would drop a tab; keep the gap it makes in notes.
            r.value.replace('\t', "    ")
        };
        let mut chunks: Vec<String> = vec![];
        for part in shown.split('\n') {
            let cs: Vec<char> = part.chars().collect();
            if cs.is_empty() {
                chunks.push(String::new());
            }
            for c in cs.chunks(val_w) {
                chunks.push(c.iter().collect());
            }
        }
        let sel = n == app.detail_sel;
        let marker = Span::styled(if sel { "▌" } else { " " }, fg(ACCENT));
        let hidden = r.secret && !app.is_revealed(item.id(), &r.key);
        let label_st = if r.key.starts_with("cf.") {
            fg(Color::Magenta)
        } else if r.key.starts_with("hist.") {
            muted()
        } else {
            fg(ACCENT)
        };
        for (k, c) in chunks.iter().enumerate() {
            let label = if k == 0 { pad(&r.label, label_w) } else { " ".repeat(label_w) };
            let mut spans = vec![marker.clone(), Span::styled(label, label_st), Span::raw(" ")];
            let value = value_spans(&r.key, c, hidden, k == 0, item.kind());
            let used: usize = value.iter().map(|s| s.content.chars().count()).sum();
            spans.extend(value);
            spans.push(Span::raw(" ".repeat(val_w.saturating_sub(used))));
            if k == 0 {
                if r.copy.is_some() {
                    spans.push(Span::styled(" ⧉ ", fg(ACCENT)));
                }
                if r.secret {
                    let g = if app.is_revealed(item.id(), &r.key) { " ◎ " } else { " ◉ " };
                    spans.push(Span::styled(g, fg(Color::Yellow)));
                }
            }
            let mut line = Line::from(spans);
            if sel && focused {
                line = line.style(Style::default().add_modifier(Modifier::BOLD));
            }
            lines.push((n, line));
        }
    }
    let h = inner.height as usize;
    app.detail_rows_h = h.max(1);
    if let Some(&start) = first_line_of.get(app.detail_sel) {
        // With the first row selected, show the icon above it too.
        let start = if app.detail_sel == 0 { 0 } else { start };
        let end = lines.iter().rposition(|(n, _)| *n == app.detail_sel).unwrap_or(start);
        if start < app.detail_off {
            app.detail_off = start;
        } else if end >= app.detail_off + h {
            app.detail_off = (end + 1).saturating_sub(h).min(start);
        }
    }
    let off = app.detail_off.min(lines.len().saturating_sub(1));
    for (y, (n, line)) in lines.iter().skip(off).take(h).enumerate() {
        let r = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
        f.render_widget(Paragraph::new(line.clone()), r);
        if *n == usize::MAX {
            continue;
        }
        app.hits.push((r, Hit::Detail(*n)));
        let rw = rows[*n].copy.is_some() as u16;
        let sw = rows[*n].secret as u16;
        if first_line_of[*n] == off + y {
            let bx = r.x + r.width.saturating_sub(btn_w as u16);
            if sw > 0 {
                app.hits.push((Rect::new(bx + 3 * rw, r.y, 3, 1), Hit::Reveal(*n)));
            }
            if rw > 0 {
                app.hits.push((Rect::new(bx, r.y, 3, 1), Hit::Copy(*n)));
            }
        }
    }
}

/// A detail value, coloured by what it holds.
fn value_spans(key: &str, text: &str, hidden: bool, first: bool, kind: u8) -> Vec<Span<'static>> {
    let t = text.to_string();
    if hidden {
        return vec![Span::styled(t, fg(Color::Yellow))];
    }
    let base = key.split('.').next().unwrap_or(key);
    match base {
        "type" if first => vec![
            Span::styled(format!("{} ", model::type_glyph(kind)), fg(type_color(kind))),
            Span::styled(t, fg(type_color(kind))),
        ],
        "folder" if first => vec![Span::styled("▸ ", fg(Color::Yellow)), Span::raw(t)],
        "totp" => match t.rsplit_once("  ") {
            Some((code, left)) if left.ends_with('s') => {
                let secs: u64 = left.trim().trim_end_matches('s').parse().unwrap_or(30);
                let c = if secs <= 5 { Color::Red } else if secs <= 10 { Color::Yellow } else { MUTED };
                vec![
                    Span::styled(code.to_string(), fg(Color::Green).add_modifier(Modifier::BOLD)),
                    Span::raw("  "),
                    Span::styled(format!("◷ {}", left.trim()), fg(c)),
                ]
            }
            _ => vec![Span::styled(format!("✗ {t}"), fg(Color::Red))],
        },
        "uri" => match t.rsplit_once("  [") {
            Some((url, m)) => vec![
                Span::styled(url.to_string(), fg(Color::Cyan).add_modifier(Modifier::UNDERLINED)),
                Span::styled(format!("  [{m}"), muted()),
            ],
            None => vec![Span::styled(t, fg(Color::Cyan).add_modifier(Modifier::UNDERLINED))],
        },
        "username" | "id" | "fullname" | "holder" => {
            vec![Span::styled(t, Style::default().add_modifier(Modifier::BOLD))]
        }
        "email" | "phone" => vec![Span::styled(t, fg(Color::Cyan))],
        "password" | "number" | "code" | "priv" | "ssn" | "passport" | "license" | "hist" => {
            vec![Span::styled(t, fg(Color::Yellow))]
        }
        "fp" | "created" | "modified" | "deleted" => vec![Span::styled(t, muted())],
        _ => vec![Span::raw(t)],
    }
}
