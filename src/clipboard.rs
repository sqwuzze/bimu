//! Копирование в буфер обмена терминала через OSC 52.
//!
//! OSC 52 — последовательность «терминал, положи это в буфер обмена»;
//! работает и по SSH (буфер — на стороне клиента). Терминалы без поддержки
//! просто проигнорируют её. Последовательность самозавершающаяся (BEL),
//! поэтому её можно писать в поток вывода в любой момент кадра.

use std::io::{Result, Write};

const ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Отправить текст в буфер обмена (OSC 52, буфер «c» — системный).
pub fn copy<W: Write>(out: &mut W, text: &str) -> Result<()> {
    write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

/// base64 (RFC 4648) без переносов строк.
fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    // Выравнивание: остаток 1 байт -> "==", остаток 2 байта -> "="
    for _ in 0..(3 - data.len() % 3) % 3 {
        out.push('=');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{base64, copy};

    #[test]
    fn base64_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // UTF-8 и переводы строк копируются как есть
        assert_eq!(base64("привет".as_bytes()), "0L/RgNC40LLQtdGC");
        assert_eq!(base64(b"hello\nworld\n"), "aGVsbG8Kd29ybGQK");
    }

    #[test]
    fn copy_writes_osc52() {
        let mut buf = Vec::new();
        copy(&mut buf, "aaa\nbbb\n").unwrap();
        let s = String::from_utf8(buf).unwrap();
        assert_eq!(s, "\x1b]52;c;YWFhCmJiYgo=\x07");
    }
}