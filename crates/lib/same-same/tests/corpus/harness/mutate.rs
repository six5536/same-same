//! The mutations of an original: real changes of its meaning, which the library
//! must never call the same, and changes of one or more named things alone,
//! which it must call the same apart from exactly those.
//!
//! Each mutation chooses its site from a generator seeded by the original's
//! path and the mutation's kind, so a run makes the same mutants on every
//! machine, and a failure names the kind that reproduces it.

use crate::harness::{
    corpus::{Family, Original},
    mutate_data, mutate_markdown, mutate_script,
};

/// What the library must answer for a mutant against its original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expect {
    /// A real change: neither `Same` nor `SameApartFrom`.
    Changed,
    /// `SameApartFrom` exactly these named things, by their stable names.
    Named(Vec<&'static str>),
}

/// One mutant of an original.
#[derive(Clone, Debug)]
pub struct Mutant {
    pub kind: &'static str,
    pub expect: Expect,
    pub bytes: Vec<u8>,
    /// The line of the change, from 1.
    pub line: usize,
    /// The text that the change replaced, and its replacement, cut short.
    pub before: String,
    pub after: String,
}

/// A site of a mutation: the bytes of `range` become `with`.
#[derive(Clone, Debug)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub with: String,
}

/// A generator of 64 bits, splitmix64, seeded from a text.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: &str) -> Rng {
        // FNV-1a over the seed.
        let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
        for byte in seed.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01B3);
        }
        Rng(hash)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// An index below `n`, which is more than 0.
    pub fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n as u64)).expect("an index")
    }
}

/// The lines of a text, each by its range without its line end.
pub fn lines(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            let end = if at > start && text.as_bytes()[at - 1] == b'\r' {
                at - 1
            } else {
                at
            };
            found.push((start, end));
            start = at + 1;
        }
    }
    if start < text.len() {
        found.push((start, text.len()));
    }
    found
}

pub fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// An edit that swaps the texts of two lines, keeping their line ends.
pub fn swap(text: &str, a: (usize, usize), b: (usize, usize)) -> Edit {
    let first = &text[a.0..a.1];
    let second = &text[b.0..b.1];
    let between = &text[a.1..b.0];
    Edit {
        start: a.0,
        end: b.1,
        with: format!("{second}{between}{first}"),
    }
}

/// Whether two items of a list surely say different things, so that a swap of
/// the two changes the meaning: two numbers of different values, in any base
/// and with any `_`, or two items whose letters differ in more than their case,
/// with whitespace, quotes and a trailing comma dropped and `~` read as `null`.
/// An item with an escape or an entity, which can spell the same text another
/// way, never counts as different.
pub fn differ(a: &str, b: &str) -> bool {
    let bare = |item: &str| -> String {
        let item = item.trim().trim_start_matches("- ").trim_end_matches(',');
        let item = if item == "~" { "null" } else { item };
        item.chars()
            .filter(|c| !c.is_whitespace() && !"\"'`_".contains(*c))
            .collect()
    };
    let letters = |item: &str| -> String {
        bare(item)
            .chars()
            .filter(|c| c.is_alphabetic())
            .flat_map(char::to_lowercase)
            .collect()
    };
    // A plain scalar of YAML 1.1's kinds, such as `yes` or `020`, reads as
    // another value to a reader of YAML 1.1.
    let yaml11 = |item: &str| {
        let word = bare(item).to_lowercase();
        ["y", "yes", "n", "no", "on", "off"].contains(&word.as_str())
            || (word.len() > 1 && word.starts_with('0') && word.bytes().all(|b| b.is_ascii_digit()))
            || word.contains(':')
    };
    let spelled = |item: &str| item.contains('\\') || item.contains('&');
    if spelled(a) || spelled(b) || yaml11(a) || yaml11(b) {
        return false;
    }
    match (number(&bare(a)), number(&bare(b))) {
        (Some(x), Some(y)) => x != y,
        _ => letters(a) != letters(b),
    }
}

/// The value of a number of JSON, TOML, YAML or a script, in a base of 2, 8, 10
/// or 16, written in one way, or none. A value past 2^53 can round to another,
/// which reads two numbers as equal and only leaves a swap out.
#[expect(
    clippy::cast_precision_loss,
    reason = "a rounded value only leaves a swap out"
)]
fn number(text: &str) -> Option<String> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let radix = |prefix: &str, base: u32| {
        digits
            .strip_prefix(prefix)
            .and_then(|d| u64::from_str_radix(d, base).ok())
            .map(|v| sign * v as f64)
    };
    radix("0x", 16)
        .or_else(|| radix("0o", 8))
        .or_else(|| radix("0b", 2))
        .or_else(|| {
            digits
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| sign * v)
        })
        .map(|value| format!("{value:e}"))
}

/// An edit that removes a line with its line end.
pub fn remove(text: &str, line: (usize, usize)) -> Edit {
    let end = text[line.1..]
        .find('\n')
        .map_or(text.len(), |n| line.1 + n + 1);
    Edit {
        start: line.0,
        end,
        with: String::new(),
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The edits that raise a whole number of 1 to 6 digits by one, in `ranges`,
/// where the number stands alone: no letter, digit, `_`, `.` or `-` before or
/// after it, and no `#`, `&`, `*` or `!` before it.
pub fn numbers(text: &str, ranges: &[std::ops::Range<usize>]) -> Vec<Edit> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for range in ranges {
        let mut at = range.start;
        while at < range.end {
            if !bytes[at].is_ascii_digit() {
                at += 1;
                continue;
            }
            let end = (at..range.end)
                .find(|&i| !bytes[i].is_ascii_digit())
                .unwrap_or(range.end);
            let before = at.checked_sub(1).map(|i| bytes[i]);
            let after = bytes.get(end).copied();
            let alone = before.is_none_or(|b| !is_word(b) && !b".-#&*!".contains(&b))
                && after.is_none_or(|b| !is_word(b) && !b".-".contains(&b));
            if alone && end - at <= 6 {
                let value: u64 = text[at..end].parse().expect("digits");
                found.push(Edit {
                    start: at,
                    end,
                    with: (value + 1).to_string(),
                });
            }
            at = end;
        }
    }
    found
}

/// The edits that change the last letter of a word of 4 or more ASCII letters
/// in `ranges` to another letter, never to the same letter in another case.
pub fn words(text: &str, ranges: &[std::ops::Range<usize>]) -> Vec<Edit> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for range in ranges {
        let mut at = range.start;
        while at < range.end {
            if !bytes[at].is_ascii_alphabetic() {
                at += 1;
                continue;
            }
            let end = (at..range.end)
                .find(|&i| !bytes[i].is_ascii_alphabetic())
                .unwrap_or(range.end);
            let before = at.checked_sub(1).map(|i| bytes[i]);
            let after = bytes.get(end).copied();
            // A word in a token after `&`, `*` or `!` can be part of a YAML
            // anchor, alias or tag, whose name is no meaning.
            let token = (0..at)
                .rev()
                .take_while(|&i| is_word(bytes[i]) || b"-.".contains(&bytes[i]))
                .last()
                .unwrap_or(at);
            let anchor = token
                .checked_sub(1)
                .is_some_and(|i| b"&*!".contains(&bytes[i]));
            if end - at >= 4
                && !anchor
                && before.is_none_or(|b| !is_word(b) && !b"&*!".contains(&b))
                && after.is_none_or(|b| !is_word(b))
            {
                let last = bytes[end - 1].to_ascii_lowercase();
                let with = if last == b'x' { "y" } else { "x" };
                found.push(Edit {
                    start: end - 1,
                    end,
                    with: with.to_owned(),
                });
            }
            at = end;
        }
    }
    found
}

/// The edits that replace each whole word `from` in `ranges` with `to`.
pub fn tokens(text: &str, ranges: &[std::ops::Range<usize>], from: &str, to: &str) -> Vec<Edit> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for range in ranges {
        let slice = &text[range.clone()];
        for (offset, _) in slice.match_indices(from) {
            let at = range.start + offset;
            let end = at + from.len();
            let word_start = from.as_bytes()[0].is_ascii_alphanumeric();
            let alone = !word_start
                || (at.checked_sub(1).is_none_or(|i| !is_word(bytes[i]))
                    && bytes.get(end).is_none_or(|&b| !is_word(b)));
            if alone {
                found.push(Edit {
                    start: at,
                    end,
                    with: to.to_owned(),
                });
            }
        }
    }
    found
}

/// A candidate mutation: its kind, what the library must answer, and its sites.
pub struct Kind {
    pub name: &'static str,
    pub expect: Expect,
    pub sites: Vec<Edit>,
}

impl Kind {
    pub fn changed(name: &'static str, sites: Vec<Edit>) -> Kind {
        Kind {
            name,
            expect: Expect::Changed,
            sites,
        }
    }

    pub fn named(name: &'static str, named: &'static str, sites: Vec<Edit>) -> Kind {
        Kind {
            name,
            expect: Expect::Named(vec![named]),
            sites,
        }
    }
}

fn short(text: &str) -> String {
    let line = text.replace('\r', "\\r").replace('\n', "\\n");
    if line.chars().count() > 100 {
        format!("{}…", line.chars().take(100).collect::<String>())
    } else {
        line
    }
}

fn apply(text: &str, edit: &Edit) -> String {
    format!("{}{}{}", &text[..edit.start], edit.with, &text[edit.end..])
}

/// The mutants of a text by its path, as `mutants` makes them of an original.
#[cfg(test)]
pub fn mutants_of(path: &str, text: &str) -> Vec<Mutant> {
    let family = Family::of(path).expect("a path of a format of the corpora");
    mutants(&Original {
        path: path.to_owned(),
        bytes: text.as_bytes().to_vec(),
        family,
    })
}

/// The mutants of an original: one for each kind of its family that finds a
/// site, then one for each change of the rules for bytes, then one that joins
/// a change of a named thing of the format with both.
pub fn mutants(original: &Original) -> Vec<Mutant> {
    let Ok(text) = std::str::from_utf8(&original.bytes) else {
        return Vec::new();
    };
    let kinds = match original.family {
        Family::Json => mutate_data::json(text),
        Family::Toml => mutate_data::toml(text),
        Family::Yaml => mutate_data::yaml(text),
        Family::Markdown => mutate_markdown::markdown(text),
        Family::Script => mutate_script::script(text, &original.path),
    };
    let mut found = Vec::new();
    let mut first_named = None;
    for kind in kinds {
        if kind.sites.is_empty() {
            continue;
        }
        let mut rng = Rng::new(&format!("{}\0{}", original.path, kind.name));
        let edit = &kind.sites[rng.below(kind.sites.len())];
        let changed = apply(text, edit);
        if changed == text {
            continue;
        }
        if first_named.is_none() && matches!(kind.expect, Expect::Named(_)) {
            first_named = Some((changed.clone(), kind.expect.clone()));
        }
        found.push(Mutant {
            kind: kind.name,
            expect: kind.expect,
            line: text[..edit.start].matches('\n').count() + 1,
            before: short(&text[edit.start..edit.end]),
            after: short(&edit.with),
            bytes: changed.into_bytes(),
        });
    }
    // sokf-tests: FMT_P-17
    let invisible = invisible(text, original.family);
    if !invisible.is_empty() {
        let mut rng = Rng::new(&format!("{}\0invisible-character", original.path));
        let edit = &invisible[rng.below(invisible.len())];
        found.push(Mutant {
            kind: "invisible-character",
            expect: Expect::Changed,
            line: text[..edit.start].matches('\n').count() + 1,
            before: String::new(),
            after: format!("{:?}", edit.with),
            bytes: apply(text, edit).into_bytes(),
        });
    }
    // A second mark, after the one that the rules for bytes drop, is a
    // character of the text, which ECMAScript alone reads as white space.
    if original.family != Family::Script {
        let bare = text.strip_prefix('\u{feff}').unwrap_or(text);
        found.push(Mutant {
            kind: "second-byte-order-mark",
            expect: Expect::Changed,
            bytes: format!("\u{feff}\u{feff}{bare}").into_bytes(),
            line: 1,
            before: String::new(),
            after: "two byte order marks".to_owned(),
        });
    }
    let crlf = !text.contains('\r');
    if crlf {
        found.push(Mutant {
            kind: "line-endings",
            expect: Expect::Named(vec!["line-endings"]),
            bytes: text.replace('\n', "\r\n").into_bytes(),
            line: 1,
            before: "LF".to_owned(),
            after: "CRLF".to_owned(),
        });
    }
    found.push(Mutant {
        kind: "byte-order-mark",
        expect: Expect::Named(vec!["byte-order-mark"]),
        bytes: toggle_mark(text.as_bytes()),
        line: 1,
        before: String::new(),
        after: "the byte order mark".to_owned(),
    });
    if let (Some((changed, Expect::Named(mut named))), true) = (first_named, crlf) {
        named.extend(["line-endings", "byte-order-mark"]);
        named.sort_unstable();
        found.push(Mutant {
            kind: "several",
            expect: Expect::Named(named),
            bytes: toggle_mark(changed.replace('\n', "\r\n").as_bytes()),
            line: 1,
            before: String::new(),
            after: "a named thing, CRLF and the byte order mark".to_owned(),
        });
    }
    found
}

/// The characters that a parser can read as nothing or as white space, which
/// FMT_P-17 lists.
const INVISIBLE: [char; 9] = [
    '\u{feff}', '\u{a0}', '\u{200b}', '\u{2028}', '\u{2029}', '\u{85}', '\u{b}', '\u{c}',
    '\u{3000}',
];

/// The characters of `INVISIBLE` that ECMAScript reads as neither white
/// space nor a line terminator, which a script's tokens can't stand around.
const NOT_SCRIPT_SPACE: [char; 2] = ['\u{85}', '\u{200b}'];

/// The most places of a text at which `invisible` inserts.
const PLACES: usize = 4096;

/// The edits that insert a character of `INVISIBLE` at a place of a text, a
/// character of its own at each place, at most `PLACES` places spread over
/// the text: for a script, and in the code of a fence that can be a
/// script's, only those of `NOT_SCRIPT_SPACE`, because ECMAScript reads the
/// others as white space between tokens. A U+FEFF stands at no start of a
/// line, where the rules for bytes read it as the byte order mark of a
/// region cut from the text.
fn invisible(text: &str, family: Family) -> Vec<Edit> {
    let script_lines = match family {
        Family::Script => vec![true; lines(text).len() + 1],
        Family::Markdown => mutate_markdown::script_lines(text),
        Family::Json | Family::Toml | Family::Yaml => Vec::new(),
    };
    // Each place after the start, with the line, from 0, that holds it.
    let mut places = Vec::new();
    let mut line = 0;
    for (at, c) in text.char_indices() {
        if at > 0 {
            places.push((at, line));
        }
        if c == '\n' {
            line += 1;
        }
    }
    places.push((text.len(), line));
    let step = places.len().div_ceil(PLACES).max(1);
    let mut found = Vec::new();
    for &(at, line) in places.iter().step_by(step) {
        if at == 0 {
            continue;
        }
        let index = found.len();
        let chars: &[char] = if script_lines.get(line).copied().unwrap_or(false) {
            &NOT_SCRIPT_SPACE
        } else {
            &INVISIBLE
        };
        let mut c = chars[index % chars.len()];
        if c == '\u{feff}' && text.as_bytes()[at - 1] == b'\n' {
            c = chars[(index + 1) % chars.len()];
        }
        found.push(Edit {
            start: at,
            end: at,
            with: c.to_string(),
        });
    }
    found
}

fn toggle_mark(bytes: &[u8]) -> Vec<u8> {
    const MARK: &[u8] = b"\xef\xbb\xbf";
    match bytes.strip_prefix(MARK) {
        Some(rest) => rest.to_vec(),
        None => [MARK, bytes].concat(),
    }
}
