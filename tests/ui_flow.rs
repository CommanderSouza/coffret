//! Drives the whole UI against the fake bw, with a test backend: unlock, browse, click, scroll.

use coffret::app::{App, Focus, Hit, Overlay, Screen};
use coffret::bw::Bw;
use coffret::ui;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use std::time::{Duration, Instant};

fn app() -> (App, Terminal<TestBackend>) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("coffret-ui-{}-{n}", std::process::id()));
    let bw = Bw {
        path: format!("{}/tests/fake-bw", env!("CARGO_MANIFEST_DIR")),
        timeout: Duration::from_secs(20),
        env: vec![("FAKE_BW_DIR".into(), dir.display().to_string())],
    };
    (App::new(bw), Terminal::new(TestBackend::new(120, 30)).unwrap())
}

fn pump(app: &mut App, term: &mut Terminal<TestBackend>, until: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !until(app) {
        assert!(start.elapsed() < Duration::from_secs(15), "timed out");
        while let Ok(m) = app.rx.try_recv() {
            app.on_msg(m);
        }
        term.draw(|f| ui::draw(f, app)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    term.draw(|f| ui::draw(f, app)).unwrap();
}

fn key(app: &mut App, c: KeyCode) {
    app.on_key(KeyEvent::new(c, KeyModifiers::NONE));
}

fn click(app: &mut App, col: u16, row: u16) {
    app.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: KeyModifiers::NONE });
}

fn center(r: ratatui::layout::Rect) -> (u16, u16) {
    (r.x + r.width / 2, r.y)
}

#[test]
fn unlock_click_scroll_and_lock() {
    let (mut app, mut term) = app();
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Lock));
    for c in "demo".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Enter);
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Main) && a.busy.is_none());
    assert_eq!(app.items.len(), 7);
    assert!(app.session.is_some());

    // Click the third list row.
    let (r, _) = app.hits.iter().find(|(_, h)| *h == Hit::Row(2)).cloned().unwrap();
    let (x, y) = center(r);
    click(&mut app, x, y);
    assert_eq!(app.list_sel, 2);
    assert_eq!(app.focus, Focus::List);

    // Click a sidebar entry (Favorites).
    let (r, _) = app.hits.iter().find(|(_, h)| *h == Hit::Side(1)).cloned().unwrap();
    let (x, y) = center(r);
    click(&mut app, x, y);
    assert_eq!(app.side_sel, 1);
    assert_eq!(app.view().len(), 1);

    // Wheel scrolls the sidebar when the pointer is over it.
    let (area, _) = app.scroll_areas.iter().find(|(_, f)| *f == Focus::Side).cloned().unwrap();
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: area.x + 2, row: area.y + 2, modifiers: KeyModifiers::NONE });
    assert_eq!(app.side_sel, 2);

    // A key-bar button replays its key: the add button opens the type chooser.
    term.draw(|f| ui::draw(f, &mut app)).unwrap();
    let (r, _) = app.hits.iter().find(|(_, h)| *h == Hit::Key(KeyCode::Char('a'), KeyModifiers::NONE)).cloned().unwrap();
    let (x, y) = center(r);
    click(&mut app, x, y);
    assert!(matches!(app.overlay, Some(Overlay::Chooser(_))));
    key(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());

    // Filter narrows the list.
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Char('/'));
    for c in "visa".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.view().len(), 1);

    // Locking drops the session and the decrypted items.
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('L'));
    assert!(app.session.is_none() && app.items.is_empty());
    assert!(matches!(app.screen, Screen::Lock));
}

#[test]
fn tiny_terminals_do_not_panic() {
    let (mut app, mut term) = app();
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Lock));
    for c in "demo".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Enter);
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Main) && a.busy.is_none());
    for (w, h) in [(1, 1), (10, 3), (20, 6), (40, 10), (60, 12), (100, 20), (200, 60)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        for open in ['\0', 'a', 'e', 'g', '?', 'd'] {
            if open != '\0' {
                key(&mut app, KeyCode::Char(open));
                if open == 'a' {
                    key(&mut app, KeyCode::Enter);
                }
            }
            for focus in [Focus::Side, Focus::List, Focus::Detail] {
                app.focus = focus;
                t.draw(|f| ui::draw(f, &mut app)).unwrap();
            }
            while app.overlay.is_some() {
                key(&mut app, KeyCode::Esc);
                key(&mut app, KeyCode::Char('y'));
            }
        }
    }
}

#[test]
fn add_an_ssh_key() {
    let (mut app, mut term) = app();
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Lock));
    for c in "demo".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Enter);
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Main) && a.busy.is_none());
    let before = app.items.len();

    key(&mut app, KeyCode::Char('a'));
    for _ in 0..4 {
        key(&mut app, KeyCode::Down);
    }
    key(&mut app, KeyCode::Enter);
    let public = |a: &App| match &a.overlay {
        Some(Overlay::Form(f)) => f.rows.iter().find(|r| r.key == "ssh.publicKey").unwrap().input.text.clone(),
        _ => panic!("no form"),
    };
    let first = public(&app);
    assert!(first.starts_with("ssh-ed25519 "));
    // Ctrl+G makes a different key.
    app.on_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL));
    let second = public(&app);
    assert_ne!(first, second);
    for c in "Server".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    app.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    pump(&mut app, &mut term, |a| a.items.len() == before + 1 && a.busy.is_none());
    let item = app.items.iter().find(|i| i.name() == "Server").unwrap();
    assert_eq!(item.kind(), 5);
    assert_eq!(item.raw["sshKey"]["publicKey"], second.as_str());
    assert!(item.raw["sshKey"]["privateKey"].as_str().unwrap().contains("OPENSSH PRIVATE KEY"));
}

fn unlocked() -> (App, Terminal<TestBackend>) {
    let (mut app, mut term) = app();
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Lock));
    for c in "demo".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Enter);
    pump(&mut app, &mut term, |a| matches!(a.screen, Screen::Main) && a.busy.is_none());
    (app, term)
}

fn notice(app: &App) -> String {
    app.notice.as_ref().map(|n| n.0.clone()).unwrap_or_default()
}

#[test]
fn one_vault_job_at_a_time_and_none_after_a_lock() {
    let (mut app, _term) = unlocked();
    key(&mut app, KeyCode::Char('s'));
    assert_eq!(app.vault_job(), Some("Syncing"));
    // A second sync, or a write, waits for the first.
    key(&mut app, KeyCode::Char('s'));
    assert!(notice(&app).starts_with("Wait until"), "{}", notice(&app));
    key(&mut app, KeyCode::Char('f'));
    assert!(notice(&app).starts_with("Wait until"));
    // Locking forgets the job; its answer must not bring the vault back.
    key(&mut app, KeyCode::Char('L'));
    assert!(app.busy.is_none() && app.vault_job().is_none());
    let m = app.rx.recv_timeout(Duration::from_secs(15)).unwrap();
    app.on_msg(m);
    assert!(app.items.is_empty() && app.session.is_none());
    assert!(matches!(app.screen, Screen::Lock));
}

#[test]
fn generated_password_fills_the_field_that_asked() {
    let (mut app, mut term) = unlocked();
    let bank = app.view().iter().position(|i| i.name() == "Demo Bank").unwrap();
    app.list_sel = bank;
    key(&mut app, KeyCode::Char('e'));
    let row = |a: &App, k: &str| match &a.overlay {
        Some(Overlay::Form(f)) => f.rows.iter().find(|r| r.key == k).unwrap().input.text.clone(),
        _ => panic!("no form"),
    };
    let Some(Overlay::Form(f)) = &mut app.overlay else { panic!("no form") };
    let pw = f.rows.iter().position(|r| r.key == "login.password").unwrap();
    f.set_focus(pw);
    app.on_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL));
    // Move on before the password arrives.
    key(&mut app, KeyCode::Up);
    pump(&mut app, &mut term, |a| a.busy.is_none());
    assert_ne!(row(&app, "login.password"), "correct-horse-1");
    assert_eq!(row(&app, "login.username"), "demo.user@example.com");
    assert!(matches!(app.overlay, Some(Overlay::Form(_))));
}

#[test]
fn panels_behind_a_window_take_no_clicks() {
    let (mut app, mut term) = unlocked();
    app.focus = Focus::Detail;
    key(&mut app, KeyCode::Char('?'));
    term.draw(|f| ui::draw(f, &mut app)).unwrap();
    assert!(matches!(app.overlay, Some(Overlay::Help)));
    let sel = app.list_sel;
    app.notice = None;
    for want in [Hit::Copy(1), Hit::Reveal(1), Hit::Row(1)] {
        if let Some((r, _)) = app.hits.iter().find(|(_, h)| *h == want).cloned() {
            click(&mut app, r.x, r.y);
        }
    }
    assert!(app.notice.is_none() && app.revealed.is_empty() && app.list_sel == sel);
    assert!(matches!(app.overlay, Some(Overlay::Help)));
}

#[test]
fn pointer_moves_do_not_count_as_activity() {
    let (mut app, _term) = unlocked();
    let old = Instant::now() - Duration::from_secs(60);
    app.last_activity = old;
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: 3, row: 3, modifiers: KeyModifiers::NONE });
    assert_eq!(app.last_activity, old);
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: 3, row: 3, modifiers: KeyModifiers::NONE });
    assert!(app.last_activity > old);
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        key(app, KeyCode::Char(c));
    }
}

#[test]
fn a_protected_item_asks_for_the_master_password() {
    let (mut app, mut term) = unlocked();
    let mail = app.view().iter().position(|i| i.name() == "Example Mail").unwrap();
    assert!(app.view()[mail].reprompt());
    app.list_sel = mail;
    // Its secrets are hidden until the password is given; the other fields stay visible.
    let rows = app.detail_rows();
    let pw = rows.iter().find(|r| r.key == "password").unwrap();
    assert!(pw.value.is_empty() && pw.secret);
    assert_eq!(rows.iter().find(|r| r.key == "username").unwrap().value, "someone@example.com");
    term.draw(|f| ui::draw(f, &mut app)).unwrap();

    // Copying asks first; a wrong password keeps the item locked.
    key(&mut app, KeyCode::Char('p'));
    assert!(matches!(app.overlay, Some(Overlay::Reprompt(_))));
    type_text(&mut app, "wrong");
    key(&mut app, KeyCode::Enter);
    pump(&mut app, &mut term, |a| a.busy.is_none());
    match &app.overlay {
        Some(Overlay::Reprompt(r)) => assert!(r.error.is_some() && r.input.is_empty()),
        _ => panic!("the window must stay open"),
    }
    assert!(app.is_locked(&app.selected().unwrap()));

    // Escape gives up, and nothing was revealed.
    key(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
    key(&mut app, KeyCode::Char('r'));
    key(&mut app, KeyCode::Esc);
    assert!(!app.is_revealed(app.selected().unwrap().id(), "password"));

    // The right password reveals the field that was asked for, and unlocks this item only.
    key(&mut app, KeyCode::Char('r'));
    type_text(&mut app, "demo");
    key(&mut app, KeyCode::Enter);
    pump(&mut app, &mut term, |a| a.overlay.is_none());
    let item = app.selected().unwrap();
    assert!(!app.is_locked(&item));
    assert!(app.is_revealed(item.id(), "password"));
    let rows = app.detail_rows();
    assert_eq!(rows.iter().find(|r| r.key == "password").unwrap().value, "mail-secret-2");
    // The check made a new session key (the fake bw drops the old one); later calls must still work.
    key(&mut app, KeyCode::Char('s'));
    pump(&mut app, &mut term, |a| a.busy.is_none());
    assert_eq!(notice(&app), "Synced");
    assert!(matches!(app.screen, Screen::Main));
    key(&mut app, KeyCode::Char('e'));
    assert!(matches!(app.overlay, Some(Overlay::Form(_))));
    key(&mut app, KeyCode::Esc);

    // Selecting another item and coming back locks it again.
    app.focus = Focus::List;
    key(&mut app, KeyCode::Up);
    assert_ne!(app.selected().unwrap().name(), "Example Mail");
    key(&mut app, KeyCode::Down);
    assert_eq!(app.selected().unwrap().name(), "Example Mail");
    assert!(app.is_locked(&app.selected().unwrap()));

    // Editing is protected too.
    key(&mut app, KeyCode::Char('e'));
    assert!(matches!(app.overlay, Some(Overlay::Reprompt(_))));
}
