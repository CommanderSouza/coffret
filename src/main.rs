use coffret::{app, bw, ui};

use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use crossterm::execute;
use std::io::Write;
use std::time::Duration;

const HELP: &str = "coffret: a terminal manager for a Bitwarden or Vaultwarden vault

Usage: coffret [--help] [--version]

Environment:
  COFFRET_BW              path to the bw CLI (default: bw)
  COFFRET_IDLE_MINUTES    lock after this many idle minutes (default: 10)

Press ? inside Coffret for the keys.";

fn main() {
    if let Some(a) = std::env::args().nth(1) {
        match a.as_str() {
            "--version" | "-V" => {
                println!("coffret {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => {
                println!("{HELP}");
                return;
            }
            other => {
                eprintln!("coffret: unknown argument `{other}`\n\n{HELP}");
                std::process::exit(2);
            }
        }
    }
    let mut terminal = ratatui::init();
    let _ = execute!(std::io::stdout(), EnableMouseCapture);
    // Restore the terminal on panic, and never print the panic payload: it could hold a secret.
    let restore_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
        ratatui::restore();
        let _ = &restore_hook;
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        eprintln!("coffret crashed at {loc} (details hidden to keep secrets out of the output)");
    }));
    let mut app = app::App::new(bw::Bw::from_env());
    app.icons_on = coffret::favicon::supported();
    let res = run(&mut terminal, &mut app);
    // Drop the session key and decrypted items; do not run `bw lock`.
    app.lock();
    write_gfx(&mut app);
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    if let Err(e) = res {
        eprintln!("coffret: {e}");
        std::process::exit(1);
    }
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut app::App) -> std::io::Result<()> {
    while !app.quit {
        app.on_tick();
        write_gfx(app);
        terminal.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(80))? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => app.on_key(k),
                Event::Mouse(m) => app.on_mouse(m),
                _ => {}
            }
        }
        while let Ok(m) = app.rx.try_recv() {
            app.on_msg(m);
        }
    }
    Ok(())
}

/// Send pending kitty graphics (icon uploads and deletes) straight to the terminal.
fn write_gfx(app: &mut app::App) {
    let g = app.take_gfx();
    if !g.is_empty() {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(g.as_bytes());
        let _ = out.flush();
    }
}
