//! The small readers of the release objects: JSON text and flag, the two tag forms, the crate asset name. Pure functions over values.
//!
//! Pattern: Value object helpers.

use fs_format_cargo_index::valid_name;
use serde_json::Value;

/// The text field `key` of an API object.
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("an API answer has no {key}"))
}

/// The true/false field `key` of an API object.
pub(crate) fn flag(value: &Value, key: &str) -> Result<bool, String> {
    value
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("an API answer has no true/false {key}"))
}

/// Splits a tag: `v<version>` is a lockstep tag (no crate), `<crate>-v<version>` a per-crate tag; `None` for anything else. The version is
/// strict (`x.y.z`, then an optional `-` and `[0-9A-Za-z.-]`), so no character that means something in a path or a shell gets past here.
pub(crate) fn split_tag(tag: &str) -> Option<(Option<&str>, &str)> {
    if let Some(version) = tag.strip_prefix('v').filter(|v| strict_version(v)) {
        return Some((None, version));
    }
    let at = tag.rfind("-v")?;
    let (krate, version) = (&tag[..at], &tag[at + 2..]);
    (valid_name(krate) && strict_version(version)).then_some((Some(krate), version))
}

fn strict_version(version: &str) -> bool {
    let (core, pre) = version
        .split_once('-')
        .map_or((version, None), |(c, p)| (c, Some(p)));
    let numbers: Vec<&str> = core.split('.').collect();
    numbers.len() == 3
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && pre.is_none_or(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        })
}

/// Splits `<crate>-<version>.crate` for the version of the tag; `None` when the name does not have exactly that shape.
pub(crate) fn crate_name(asset: &str, version: &str) -> Option<String> {
    let name = asset
        .strip_suffix(&format!("-{version}.crate"))
        .filter(|n| valid_name(n))?;
    Some(name.to_owned())
}

/// Is this `FreeSynergy-Net/<name>` with exactly one slash and a plain name (letters, digits, `.`, `_`, `-`; never `.` or `..`)?
pub(crate) fn valid_slug(slug: &str) -> bool {
    slug.strip_prefix("FreeSynergy-Net/").is_some_and(|name| {
        !name.is_empty()
            && name != "."
            && name != ".."
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    })
}
