//! Local TOTP (RFC 6238) from a stored secret, an `otpauth://` URI or a `steam://` secret.

use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};

pub struct Params {
    pub secret: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algo: String,
    /// Steam Guard: five characters from Steam's own alphabet instead of digits.
    pub steam: bool,
}

/// The characters of a Steam Guard code, as in Bitwarden.
const STEAM_CHARS: &[u8] = b"23456789BCDFGHJKMNPQRTVWXY";

/// Lenient like Bitwarden's own parser: case is ignored and any character outside the
/// base32 alphabet (spaces, dashes, padding, stray punctuation) is skipped.
fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut bits: u32 = 0;
    let mut n = 0;
    let mut out = Vec::new();
    for c in s.chars() {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u32 - 'A' as u32,
            c @ '2'..='7' => c as u32 - '2' as u32 + 26,
            _ => continue,
        };
        bits = (bits << 5) | v;
        n += 5;
        if n >= 8 {
            n -= 8;
            out.push(((bits >> n) & 0xff) as u8);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Percent-decodes a URI query value (`%3D` -> `=`, `+` -> space).
fn percent_decode(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(x) => {
                        out.push(x);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            x => out.push(x),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(q: &str, key: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k.eq_ignore_ascii_case(key)).then(|| percent_decode(v))
    })
}

pub fn parse(stored: &str) -> Result<Params, String> {
    let s = stored.trim();
    if s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("steam://")) {
        let secret = base32_decode(&s[8..]).ok_or("invalid Steam secret")?;
        return Ok(Params { secret, digits: 5, period: 30, algo: "SHA1".into(), steam: true });
    }
    let (secret_str, digits, period, algo) = if s.to_ascii_lowercase().starts_with("otpauth://") {
        let q = s.split_once('?').map(|x| x.1).unwrap_or("");
        let q = q.split('#').next().unwrap_or("");
        let secret = query_param(q, "secret").ok_or("otpauth URI has no secret")?;
        (
            secret,
            query_param(q, "digits").and_then(|d| d.parse().ok()).unwrap_or(6),
            query_param(q, "period").and_then(|d| d.parse().ok()).unwrap_or(30),
            query_param(q, "algorithm")
                .map(|a| a.trim().to_ascii_uppercase().replace('-', ""))
                .unwrap_or_else(|| "SHA1".into()),
        )
    } else {
        (s.to_string(), 6, 30, "SHA1".to_string())
    };
    let secret = base32_decode(&secret_str).ok_or("invalid TOTP secret")?;
    if !(1..=10).contains(&digits) || period == 0 {
        return Err("invalid TOTP parameters".into());
    }
    Ok(Params { secret, digits, period, algo, steam: false })
}

fn hmac_bytes(algo: &str, key: &[u8], msg: &[u8]) -> Result<Vec<u8>, String> {
    macro_rules! mac {
        ($h:ty) => {{
            let mut m = <Hmac<$h> as Mac>::new_from_slice(key).map_err(|e| e.to_string())?;
            m.update(msg);
            Ok(m.finalize().into_bytes().to_vec())
        }};
    }
    match algo {
        "SHA1" => mac!(Sha1),
        "SHA256" => mac!(Sha256),
        "SHA512" => mac!(Sha512),
        _ => Err(format!("unsupported algorithm {algo}")),
    }
}

pub fn code_at(p: &Params, unix: u64) -> Result<String, String> {
    let counter = (unix / p.period).to_be_bytes();
    let h = hmac_bytes(&p.algo, &p.secret, &counter)?;
    let off = (h[h.len() - 1] & 0x0f) as usize;
    let bin = ((h[off] as u32 & 0x7f) << 24)
        | ((h[off + 1] as u32) << 16)
        | ((h[off + 2] as u32) << 8)
        | h[off + 3] as u32;
    if p.steam {
        let mut full = bin & 0x7fff_ffff;
        let mut code = String::new();
        for _ in 0..p.digits {
            code.push(STEAM_CHARS[full as usize % STEAM_CHARS.len()] as char);
            full /= STEAM_CHARS.len() as u32;
        }
        return Ok(code);
    }
    let modulus = 10u64.pow(p.digits);
    Ok(format!("{:0width$}", bin as u64 % modulus, width = p.digits as usize))
}

/// Code and seconds left in the current period.
pub fn current(stored: &str, unix: u64) -> Result<(String, u64), String> {
    let p = parse(stored)?;
    let left = p.period - unix % p.period;
    Ok((code_at(&p, unix)?, left))
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 test secret "12345678901234567890" in base32.
    const SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    #[test]
    fn rfc6238_sha1() {
        let mut p = parse(SECRET).unwrap();
        p.digits = 8;
        assert_eq!(code_at(&p, 59).unwrap(), "94287082");
        assert_eq!(code_at(&p, 1111111109).unwrap(), "07081804");
        assert_eq!(code_at(&p, 20000000000).unwrap(), "65353130");
    }

    #[test]
    fn six_digits_and_countdown() {
        let (code, left) = current(SECRET, 59).unwrap();
        assert_eq!(code, "287082");
        assert_eq!(left, 1);
    }

    #[test]
    fn otpauth_uri_and_spaces() {
        let uri = format!("otpauth://totp/Demo?secret={SECRET}&digits=8&period=30&algorithm=SHA1");
        let p = parse(&uri).unwrap();
        assert_eq!(p.digits, 8);
        assert_eq!(code_at(&p, 59).unwrap(), "94287082");
        assert!(parse("gezd gnbv").is_ok());
        assert!(parse("!!! 0189").is_err());
        assert!(parse("ééééé").is_err());
    }

    /// The cases of Bitwarden's own TOTP tests (sdk-internal, bitwarden-vault/src/totp.rs),
    /// at 2023-01-01T00:00:00Z.
    #[test]
    fn same_codes_as_bitwarden() {
        let t = 1_672_531_200;
        for (key, want) in [
            ("WQIQ25BRKZYCJVYP", "194506"),
            ("wqiq25brkzycjvyp", "194506"),
            ("PIUDISEQYA", "829846"),
            ("PIUDISEQYA======", "829846"),
            ("PIUD1IS!EQYA=", "829846"),
            ("steam://HXDMVJECJJWSRB3HWIZR4IFUGFTMXBOZ", "7W6CJ"),
            ("StEam://HXDMVJECJJWSRB3HWIZR4IFUGFTMXBOZ", "7W6CJ"),
            ("steam://ABCD123", "N26DF"),
            ("ddfdf", "932653"),
            ("HJSGFJHDFDJDJKSDFD", "000034"),
            ("xvdsfasdfasdasdghsgsdfg", "403786"),
            ("KAKFJWOSFJ12NWL", "093430"),
        ] {
            assert_eq!(current(key, t).unwrap().0, want, "{key}");
        }
    }

    #[test]
    fn lenient_like_bitwarden() {
        let want = "94287082";
        let enc = format!("otpauth://totp/A%3AB?issuer=A&secret={SECRET}%3D%3D&algorithm=sha1&digits=8");
        assert_eq!(code_at(&parse(&enc).unwrap(), 59).unwrap(), want);
        let mut p = parse(&format!("{}.\t{}\n", &SECRET[..16], &SECRET[16..])).unwrap();
        p.digits = 8;
        assert_eq!(code_at(&p, 59).unwrap(), want);
    }
}
