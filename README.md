# Coffret

Coffret is a terminal manager for a Bitwarden or Vaultwarden vault, in the Noctalia app family. It drives the official `bw` command line tool, so it can add, edit, move, favorite and delete every kind of item (logins, secure notes, cards, identities, SSH keys), manage folders and the trash, show one-time codes with a countdown (Steam Guard codes too), generate passwords, and make new Ed25519 SSH keys. *Coffret* is French for a small chest for valuables. The browser extension stays your autofill; Coffret is for managing.

![Coffret](docs/screenshot.png)

## Using it

Run `coffret` (or open it from the launcher). If `bw` is not logged in, Coffret says so: run `bw config server <url>` and `bw login` once in a terminal. Then type the master password at Coffret's own prompt. The session key lives only in memory and is dropped on quit and after 10 idle minutes (set `COFFRET_IDLE_MINUTES` or `idle_minutes = N` in `~/.config/coffret/config.toml`). Coffret never runs `bw lock`, so other tools that share the same `bw` data stay unlocked.

The window has a sidebar (All items, Favorites, the item types, your folders, No folder, Trash), the item list and the details. On a narrow terminal one panel fills the view and Tab, the arrows and Esc move between them.

| Key | Action |
|---|---|
| Up, Down, PgUp, PgDn, Home, End | move in the focused panel |
| Tab, Left, Right | switch panel |
| Enter | go deeper; in the details, copy the selected field |
| `/` | filter by name, username, URL and notes (Esc clears) |
| `u` `p` `t` `l` | copy username, password, one-time code, first URL |
| `r` | reveal or hide a hidden field |
| `a` / `e` | add an item (type chooser) / edit the selected item |
| `d` | delete: moves to the trash after a confirmation |
| `f` | toggle favorite |
| `m` | move the item to a folder |
| `N` `E` `X` | new folder, rename or delete the selected folder |
| `R` / `D` | in the Trash: restore / delete forever (type `delete` to confirm) |
| `g` | generator: password or passphrase, copy |
| `s` | sync with the server |
| `L` | lock now |
| `?` or F1 | help |
| `q` | quit (it waits while a change is being saved) |
| Ctrl+C | quit at once |

In a form: Tab or the arrows move, Ctrl+S saves, Esc cancels (it asks if you changed something), Ctrl+G fills a password field with a generated one (in a new SSH key, it makes another key; a saved key stays as it is), Ctrl+N adds a URL, Ctrl+F a custom field, Ctrl+D removes the URL or field under the cursor, Ctrl+R reveals a hidden value. Fields Coffret does not show are kept as they are when you save.

The mouse works everywhere: a click selects a row or presses a button (including the key bar at the bottom and the copy and reveal buttons beside each field), and the wheel scrolls the panel under the pointer. While a window is open (a form, a question, the help), only that window takes clicks. Moving the pointer does not count as activity for the idle lock; clicks, the wheel and keys do.

Items set to "Ask for master password" show a ⚿ in the list. Their password, one-time code, card number and code, hidden fields and notes stay hidden, and copying, revealing or editing them asks for the master password first, like the Bitwarden apps. Coffret checks it by unlocking `bw` with it (the new session key replaces the old one, as bw requires) and wipes it at once. A right password opens that item until you select another one; the vault stays as it was.

Coffret runs one sync or change at a time and says what it is waiting for. Attachments are listed with their size; open them in the Bitwarden apps. Dates and times are shown in UTC, as the vault keeps them. When the vault locks, Coffret forgets any sync or save still running and overwrites the decrypted items it held.

In kitty, a login shows its website's icon above the details, taken from your server's icon service like the Bitwarden apps do (Vaultwarden's `/icons`, or `icons.bitwarden.net` for Bitwarden's cloud). Icons are kept in `~/.cache/coffret/icons` so they need not be fetched at every start, sealed with a key made from your master password (Argon2id, XChaCha20-Poly1305) and named by a keyed hash of the site, so a locked vault shows nothing; they are renewed after 30 days. Items without an icon look as before.

Copying uses `wl-copy --sensitive`. After 30 seconds the clipboard is cleared, but only if it still holds the value Coffret copied.

## Requirements

- [`bitwarden-cli`](https://bitwarden.com/help/cli/) (`bw`), logged in to your server
- `wl-clipboard` (Wayland)
- `curl`, to fetch website icons
- a terminal with Unicode glyphs; the launcher entry uses kitty

## Build

```sh
cargo build --release --locked
cargo test
COFFRET_BW=tests/fake-bw cargo run   # try it on fake demo data, master password "demo"
```

`COFFRET_BW` sets the `bw` to run. `tests/fake-bw` is a fake `bw` with a scratch vault under `$TMPDIR/coffret-fake-bw`; the tests and demos never touch a real vault.

## Arch package

```sh
tar -czf packaging/arch/coffret-0.5.0.tar.gz \
  --transform='s,^,coffret-0.5.0/,' --exclude=target \
  Cargo.toml Cargo.lock src assets LICENSE README.md
PKGDEST="$PWD/dist" makepkg -D packaging/arch -Cf
sudo pacman -U dist/coffret-0.5.0-1-x86_64.pkg.tar.zst
```

## License

Coffret is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License, version 3 or (at your option) any later version. See [LICENSE](LICENSE).

## Credits

Thanks to these open source projects:

- [ratatui](https://github.com/ratatui/ratatui) (MIT): the terminal UI library.
- [crossterm](https://github.com/crossterm-rs/crossterm) (MIT): terminal input and output.
- [image](https://github.com/image-rs/image) (Apache-2.0 or MIT): decodes the website icons.
- [RustCrypto](https://github.com/RustCrypto) `argon2` and `chacha20poly1305` (Apache-2.0 or MIT): seal the kept icons.
- [kitty](https://github.com/kovidgoyal/kitty) (GPL-3.0): its graphics protocol draws the icons.
- [ssh-key](https://github.com/RustCrypto/SSH) (Apache-2.0 or MIT): makes the SSH keys, in memory.
- [RustCrypto hashes and MACs](https://github.com/RustCrypto) (`hmac`, `sha1`, `sha2`; Apache-2.0 or MIT): the one-time codes.
- [zeroize](https://github.com/RustCrypto/utils) (Apache-2.0 or MIT): overwrites secrets in memory.
- [serde_json](https://github.com/serde-rs/json) (Apache-2.0 or MIT): reads and writes bw's JSON.
- [wl-clipboard](https://github.com/bugaevc/wl-clipboard) (GPL-3.0-or-later): the clipboard.
- [curl](https://curl.se) (curl license): fetches the website icons.
- [Bitwarden CLI](https://github.com/bitwarden/clients) (GPL-3.0): the backend that talks to the vault.
- [Rossignol](https://git.disroot.org/souzaricardo/rossignol) (GPL-3.0-or-later, from Yututui under MIT): the look and the interaction patterns.
