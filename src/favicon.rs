//! Website icons for login items, drawn with the kitty graphics protocol.
//!
//! Icons come from the vault server's icon service, as in the Bitwarden apps: Vaultwarden at
//! `<server>/icons/<host>/icon.png`, Bitwarden's cloud at `icons.bitwarden.net`. Decoded ones are kept
//! in memory and dropped when the vault locks; the files are kept sealed on disk by [`crate::iconcache`].

use base64::Engine;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Icon height in terminal rows.
pub const ROWS: u16 = 3;
/// Decoded icons larger than this are scaled down before they are sent to the terminal.
const MAX_PX: u32 = 96;
/// Icons are decoded only up to this size and memory; anything bigger counts as no icon.
const DECODE_MAX_PX: u32 = 1024;
const DECODE_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// A decoded icon: width, height and RGBA pixels.
pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// Inline images need kitty itself; tmux would need passthrough, so it gets none.
pub fn supported() -> bool {
    std::env::var_os("TMUX").is_none()
        && (std::env::var_os("KITTY_WINDOW_ID").is_some()
            || std::env::var("TERM").is_ok_and(|t| t == "xterm-kitty"))
}

/// The host of a website URI, or None for app URIs and anything without a dotted host.
pub fn host_of(uri: &str) -> Option<String> {
    let u = uri.trim();
    let rest = match u.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => u,
    };
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    let host = auth.split(':').next()?.trim_end_matches('.').to_ascii_lowercase();
    let ok = host.contains('.')
        && !host.starts_with('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then_some(host)
}

/// The icon service URL for `host`, given the vault's server URL (empty for Bitwarden's cloud).
pub fn icon_url(server: &str, host: &str) -> String {
    let s = server.trim().trim_end_matches('/');
    if s.is_empty() || s.ends_with("bitwarden.com") {
        format!("https://icons.bitwarden.net/{host}/icon.png")
    } else if s.ends_with("bitwarden.eu") {
        format!("https://icons.bitwarden.eu/{host}/icon.png")
    } else {
        format!("{s}/icons/{host}/icon.png")
    }
}

/// Download with curl. The URL goes on stdin, not the command line, which other processes can read.
fn download(url: &str) -> Option<Vec<u8>> {
    let mut child = Command::new("curl")
        .args(["--config", "-", "--silent", "--fail", "--location", "--max-time", "15", "--max-filesize", "2000000"])
        .args(["--proto", "=https,http", "--proto-redir", "=https,http"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let cfg = format!("url = \"{}\"\n", url.replace('\\', "\\\\").replace('"', "\\\""));
    child.stdin.take()?.write_all(cfg.as_bytes()).ok()?;
    let mut out = vec![];
    child.stdout.take()?.read_to_end(&mut out).ok()?;
    let ok = child.wait().ok()?.success();
    (ok && !out.is_empty()).then_some(out)
}

/// The icon for `host`: from the disk cache while fresh, else fetched (and kept), else the stale
/// one when the server is not reached.
pub fn load(server: &str, host: &str, cache: Option<&crate::iconcache::Key>) -> Option<Rgba> {
    let kept = cache.and_then(|c| c.read(host));
    if let Some((icon, true)) = &kept {
        return icon.as_deref().and_then(decode);
    }
    match fetch(server, host) {
        Some(got) => {
            if let Some(c) = cache {
                c.write(host, got.as_deref());
            }
            got.as_deref().and_then(decode)
        }
        None => kept.and_then(|(icon, _)| icon).as_deref().and_then(decode),
    }
}

/// Fetch the icon file for `host`: None when the server is not reached, Some(None) when the site
/// has no icon. Vaultwarden then answers with a generic fallback image, recognised by comparing
/// with its answer for an invalid host.
fn fetch(server: &str, host: &str) -> Option<Option<Vec<u8>>> {
    // The fallback is asked for again until it arrives once: a failed first try (offline at
    // start) would otherwise show the generic image as every site's icon for the whole session.
    static FALLBACK: Mutex<Option<Vec<u8>>> = Mutex::new(None);
    let bytes = download(&icon_url(server, host))?;
    let mut fb = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    if fb.is_none() {
        *fb = download(&icon_url(server, "invalid.invalid"));
    }
    if fb.as_ref() == Some(&bytes) {
        return Some(None);
    }
    Some(Some(bytes))
}

/// Icons come from websites through the icon service: a tiny file can claim a huge size, so
/// the decoder gets tight limits instead of the image crate's default of 512 MiB.
fn read(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(DECODE_MAX_PX);
    limits.max_image_height = Some(DECODE_MAX_PX);
    limits.max_alloc = Some(DECODE_MAX_BYTES);
    reader.limits(limits);
    reader.decode()
}

fn decode(bytes: &[u8]) -> Option<Rgba> {
    let img = read(bytes).ok()?;
    if img.width() < 2 || img.height() < 2 {
        return None;
    }
    let img = if img.width() > MAX_PX || img.height() > MAX_PX {
        img.resize(MAX_PX, MAX_PX, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(Rgba { w: rgba.width(), h: rgba.height(), px: rgba.into_raw() })
}

/// Columns for an icon `ROWS` high to look square, from the terminal's cell size.
pub fn cols() -> u16 {
    crossterm::terminal::window_size()
        .ok()
        .filter(|s| s.width > 0 && s.height > 0 && s.columns > 0 && s.rows > 0)
        .map(|s| {
            let (cw, ch) = (s.width as f32 / s.columns as f32, s.height as f32 / s.rows as f32);
            (ROWS as f32 * ch / cw).round().clamp(1.0, 12.0) as u16
        })
        .unwrap_or(ROWS * 2)
}

/// Escape codes that send an icon and make a virtual placement of `cols` × `ROWS` cells, drawn
/// wherever the placeholder cells from `placeholder` are.
pub fn transmit(id: u32, img: &Rgba, cols: u16) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(&img.px);
    let chunks: Vec<&[u8]> = data.as_bytes().chunks(4096).collect();
    let mut out = String::new();
    for (n, c) in chunks.iter().enumerate() {
        let more = (n + 1 < chunks.len()) as u8;
        let c = std::str::from_utf8(c).unwrap_or("");
        if n == 0 {
            out.push_str(&format!(
                "\x1b_Ga=T,U=1,f=32,s={},v={},i={id},c={cols},r={ROWS},q=2,m={more};{c}\x1b\\",
                img.w, img.h
            ));
        } else {
            out.push_str(&format!("\x1b_Gm={more};{c}\x1b\\"));
        }
    }
    out
}

/// Escape code that frees an icon in the terminal.
pub fn delete(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

/// Row and column marks for placeholder cells, from kitty's rowcolumn-diacritics table.
const DIACRITICS: [char; 16] = [
    '\u{305}', '\u{30D}', '\u{30E}', '\u{310}', '\u{312}', '\u{33D}', '\u{33E}', '\u{33F}',
    '\u{346}', '\u{34A}', '\u{34B}', '\u{34C}', '\u{350}', '\u{351}', '\u{352}', '\u{357}',
];

/// The placeholder for one cell of an icon; the cell's foreground colour carries the image id.
pub fn placeholder(row: u16, col: u16) -> String {
    let d = |n: u16| DIACRITICS[(n as usize).min(DIACRITICS.len() - 1)];
    format!("\u{10EEEE}{}{}", d(row), d(col))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://app.addy.io/login?x=1").as_deref(), Some("app.addy.io"));
        assert_eq!(host_of("user@Bank.Example.com:8443/").as_deref(), Some("bank.example.com"));
        assert_eq!(host_of("example.org").as_deref(), Some("example.org"));
        assert_eq!(host_of("androidapp://host.stjin.anonaddy"), None);
        assert_eq!(host_of("localhost"), None);
        assert_eq!(host_of(""), None);
    }

    #[test]
    fn urls() {
        assert_eq!(icon_url("https://vault.disroot.org/", "a.io"), "https://vault.disroot.org/icons/a.io/icon.png");
        assert_eq!(icon_url("", "a.io"), "https://icons.bitwarden.net/a.io/icon.png");
        assert_eq!(icon_url("https://vault.bitwarden.eu", "a.io"), "https://icons.bitwarden.eu/a.io/icon.png");
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }

    /// A real PNG, then the same file claiming to be 4000 × 4000 pixels (64 MB decoded).
    #[test]
    fn oversized_icons_are_refused() {
        let mut png = vec![];
        image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let ok = decode(&png).unwrap();
        assert_eq!((ok.w, ok.h), (16, 16));
        // IHDR: length at 8, type at 12, width and height at 16..24, CRC at 29..33.
        png[16..20].copy_from_slice(&4000u32.to_be_bytes());
        png[20..24].copy_from_slice(&4000u32.to_be_bytes());
        let crc = crc32(&png[12..29]);
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(matches!(read(&png), Err(image::ImageError::Limits(_))));
        assert!(decode(&png).is_none());
    }

    #[test]
    fn chunks() {
        let img = Rgba { w: 40, h: 40, px: vec![7; 40 * 40 * 4] };
        let t = transmit(5, &img, 6);
        assert!(t.starts_with("\x1b_Ga=T,U=1,f=32,s=40,v=40,i=5,c=6,r=3,q=2,m=1;"));
        assert!(t.ends_with("\x1b\\") && t.contains("\x1b_Gm=0;"));
    }
}
