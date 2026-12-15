//! TOTP (RFC 6238, SHA-1, 6桁) と RFC 4648 base32。

use hmac::{Hmac, Mac};
use sha1::Sha1;

type HmacSha1 = Hmac<Sha1>;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 8 + 4) / 5);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in data {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for c in s.chars() {
        if c == '=' || c.is_whitespace() {
            continue;
        }
        let v = match c.to_ascii_uppercase() {
            'A'..='Z' => c.to_ascii_uppercase() as u32 - 'A' as u32,
            '2'..='7' => c.to_ascii_uppercase() as u32 - '2' as u32 + 26,
            _ => return None,
        };
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// 動的切り詰め後の値（RFC 4226）。
pub fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mut mac = HmacSha1::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    ((h[off] as u32 & 0x7f) << 24) | ((h[off + 1] as u32) << 16) | ((h[off + 2] as u32) << 8) | h[off + 3] as u32
}

pub fn code6(secret: &[u8], counter: u64) -> String {
    format!("{:06}", hotp(secret, counter) % 1_000_000)
}

pub fn current_step() -> i64 {
    chrono::Utc::now().timestamp().div_euclid(30)
}

/// ±1 ステップの窓で検証し、一致したステップを返す。再利用（last 以前）は拒否する。
pub fn verify(secret: &[u8], code: &str, now_step: i64, last_step: Option<i64>) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    for step in [now_step - 1, now_step, now_step + 1] {
        if step < 0 {
            continue;
        }
        if last_step.map(|l| step <= l).unwrap_or(false) {
            continue;
        }
        if crate::util::ct_eq(&code, &code6(secret, step as u64)) {
            return Some(step);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vector() {
        // T=59 → カウンタ 1、8桁で 94287082、6桁に切り詰めると 287082
        let secret = b"12345678901234567890";
        assert_eq!(hotp(secret, 59 / 30) % 100_000_000, 94287082);
        assert_eq!(code6(secret, 59 / 30), "287082");
    }

    #[test]
    fn base32_round_trip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", b"12345678901234567890", &[0u8; 20], &[0xffu8; 7]] {
            assert_eq!(base32_decode(&base32_encode(data)).unwrap(), data.to_vec());
        }
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("MZXW6YTBOI======").unwrap(), b"foobar".to_vec());
        assert_eq!(base32_decode("mzxw6 ytboi").unwrap(), b"foobar".to_vec());
        assert_eq!(base32_decode("MZXW6!"), None);
    }

    #[test]
    fn verify_window_and_reuse() {
        let secret = b"12345678901234567890";
        let code = code6(secret, 100);
        assert_eq!(verify(secret, &code, 100, None), Some(100));
        assert_eq!(verify(secret, &code, 101, None), Some(100));
        assert_eq!(verify(secret, &code, 100, Some(100)), None); // 同一ステップ再利用
        assert_eq!(verify(secret, "000000", 100, None), None);
    }
}
