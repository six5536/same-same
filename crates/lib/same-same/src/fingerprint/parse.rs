//! The parts of the text form.

use super::{FingerprintError, MethodKind, SCHEME, error, unreserved};
use crate::Named;

/// The names of the named things of a text form, in order: those that
/// this release knows in the order of `Named`, then those of a later
/// release, which come after them in its order, each once.
// sokf-implements: CMP-12_AC-16
#[derive(Default)]
pub(super) struct Names<'t> {
    last: Option<Named>,
    unknown: Vec<&'t str>,
}

impl<'t> Names<'t> {
    /// The named thing of the next name, or none for a name that this
    /// release doesn't know.
    pub(super) fn next(&mut self, name: &'t str) -> Result<Option<Named>, FingerprintError> {
        if let Some(named) = Named::from_name(name) {
            if !self.unknown.is_empty() || self.last.is_some_and(|last| last >= named) {
                return Err(error("named things out of order"));
            }
            self.last = Some(named);
            return Ok(Some(named));
        }
        let stable = name.starts_with(|c: char| c.is_ascii_lowercase())
            && !name.ends_with('-')
            && !name.contains("--")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !stable || self.unknown.contains(&name) {
            return Err(error("a bad name of a named thing"));
        }
        self.unknown.push(name);
        Ok(None)
    }
}

/// The method of a text form, its kind, and the text after it and its
/// colon.
pub(super) fn method(text: &str) -> Result<(&str, MethodKind, &str), FingerprintError> {
    let rest = text
        .strip_prefix(SCHEME)
        .and_then(|rest| rest.strip_prefix(':'))
        .ok_or(error("no scheme `ss1`"))?;
    // A normaliser's method begins with `n:`, the one colon in a method.
    let start = if rest.starts_with("n:") { 2 } else { 0 };
    let end = rest[start..].find(':').ok_or(error("no value"))? + start;
    let (method, rest) = (&rest[..end], &rest[end + 1..]);
    let kind = if method == "bytes" {
        MethodKind::Bytes
    } else if let Some(normaliser) = method.strip_prefix("n:") {
        MethodKind::Normaliser(normaliser_name(normaliser)?.into())
    } else {
        rules(method)?;
        MethodKind::Meaning
    };
    Ok((method, kind, rest))
}

/// The name of a normaliser's method `NAME[@VERSION][#SETTINGS]`.
fn normaliser_name(method: &str) -> Result<&str, FingerprintError> {
    let (rest, settings) = match method.split_once('#') {
        Some((rest, settings)) => (rest, Some(settings)),
        None => (method, None),
    };
    if let Some(settings) = settings {
        hex(settings, 8)?;
    }
    let (name, version) = match rest.split_once('@') {
        Some((name, version)) => (name, Some(version)),
        None => (rest, None),
    };
    if name.is_empty() {
        return Err(error("a normaliser without a name"));
    }
    encoded(name)?;
    if let Some(version) = version {
        encoded(version)?;
    }
    Ok(name)
}

/// Checks that a text is in the encoding of a normaliser's name or
/// version, with `%` only before a byte that needs it.
fn encoded(text: &str) -> Result<(), FingerprintError> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((byte, after)) = rest.split_first() {
        if *byte == b'%' {
            let digits = after.get(..2).ok_or(error("a short escape"))?;
            let capital = |digit: &u8| digit.is_ascii_digit() || (b'A'..=b'F').contains(digit);
            if !digits.iter().all(capital) {
                return Err(error("an escape that isn't two capital hexadecimal digits"));
            }
            let digits = std::str::from_utf8(digits).map_err(|_| error("a bad escape"))?;
            let decoded = u8::from_str_radix(digits, 16).map_err(|_| error("a bad escape"))?;
            if unreserved(decoded) {
                return Err(error("an escape that isn't needed"));
            }
            bytes.push(decoded);
            rest = &after[2..];
        } else if unreserved(*byte) {
            bytes.push(*byte);
            rest = after;
        } else {
            return Err(error("a character that needs an escape"));
        }
    }
    String::from_utf8(bytes)
        .map(|_| ())
        .map_err(|_| error("an escape that isn't UTF-8"))
}

/// Checks the tag of rules: `TAG.VERSION`, then an optional part
/// `fm+TAG.VERSION` and an optional part of `TAG.VERSION`s joined by `+`.
fn rules(method: &str) -> Result<(), FingerprintError> {
    let mut segments = method.split('/');
    part(segments.next().unwrap_or_default())?;
    let mut front_matter = false;
    let mut fences = false;
    for segment in segments {
        if fences {
            return Err(error("a part after the fences"));
        }
        if let Some(rules) = segment.strip_prefix("fm+") {
            if front_matter {
                return Err(error("two parts of front matter"));
            }
            front_matter = true;
            part(rules)?;
        } else {
            fences = true;
            for rules in segment.split('+') {
                part(rules)?;
            }
        }
    }
    Ok(())
}

/// Checks one `TAG.VERSION` of a tag of rules.
fn part(part: &str) -> Result<(), FingerprintError> {
    let (tag, version) = part
        .rsplit_once('.')
        .ok_or(error("rules without a version"))?;
    let tag_ok = !tag.is_empty()
        && tag.split('.').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        });
    let version_ok = !version.starts_with('0')
        && version.bytes().all(|byte| byte.is_ascii_digit())
        && version.parse::<u16>().is_ok();
    if tag_ok && version_ok {
        Ok(())
    } else {
        Err(error("bad rules"))
    }
}

/// The value of 32 hexadecimal digits.
pub(super) fn value(text: &str) -> Result<[u8; 16], FingerprintError> {
    let mut value = [0; 16];
    value.copy_from_slice(&hex(text, 32)?);
    Ok(value)
}

/// An arrangement of 16 hexadecimal digits.
pub(super) fn arrangement(text: &str) -> Result<[u8; 8], FingerprintError> {
    let mut arrangement = [0; 8];
    arrangement.copy_from_slice(&hex(text, 16)?);
    Ok(arrangement)
}

/// The bytes of exactly `digits` small hexadecimal digits.
fn hex(text: &str, digits: usize) -> Result<Vec<u8>, FingerprintError> {
    let small = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if text.len() != digits || !text.bytes().all(small) {
        return Err(error("not small hexadecimal digits of the right length"));
    }
    (0..digits)
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).map_err(|_| error("bad hex")))
        .collect()
}
