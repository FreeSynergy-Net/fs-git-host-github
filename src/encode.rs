//! Percent-encoding of what goes into a request path or query: every byte outside `A-Za-z0-9._~-` is `%XX`, so a ref with `#`, `&`, `%`,
//! `+` or a space can never end a path, start a second parameter or be read as another name.
//!
//! Pattern: pure functions (rows without a host).

use std::fmt::Write;

/// One path segment or one query value.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A ref path such as `heads/a#b`: the `/` between its segments stays, every segment is encoded.
pub(crate) fn encode_path(path: &str) -> String {
    path.split('/').map(encode).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::{encode, encode_path};

    #[test]
    fn a_plain_name_is_unchanged_and_every_odd_byte_is_encoded() {
        assert_eq!(encode("main"), "main");
        assert_eq!(
            encode_path("heads/release-1.0/x_y"),
            "heads/release-1.0/x_y"
        );
        assert_eq!(encode("a#b"), "a%23b");
        assert_eq!(encode("a&head_sha=x"), "a%26head_sha%3Dx");
        assert_eq!(encode("100%"), "100%25");
        assert_eq!(encode("a+b c"), "a%2Bb%20c");
        assert_eq!(encode_path("heads/a#b/c?d"), "heads/a%23b/c%3Fd");
        assert_eq!(encode("é"), "%C3%A9");
    }
}
