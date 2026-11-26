//! The mutations of JSON, JSON with comments, TOML and YAML.

use crate::harness::{
    lex::{self, Part},
    mutate::{self, Edit, Kind, differ, indent, lines, numbers, remove, swap, tokens, words},
};

/// Whether a scalar of JSON stands alone as `text`: a string, a number,
/// `true`, `false` or `null`.
fn json_scalar(text: &str) -> bool {
    let text = text.trim();
    (text.len() >= 2
        && text.starts_with('"')
        && text.ends_with('"')
        && !text[1..text.len() - 1].contains('"'))
        || text.parse::<f64>().is_ok()
        || matches!(text, "true" | "false" | "null")
}

/// The key of a line that holds one member, `"key": scalar,`, with its comma.
fn json_member(line: &str) -> Option<&str> {
    let trimmed = line.trim().strip_suffix(',')?;
    let rest = trimmed.strip_prefix('"')?;
    let (key, value) = rest.split_once("\":")?;
    (!key.contains('"') && json_scalar(value)).then_some(key)
}

/// Whether the nearest line before `index` that holds text is a comment.
fn comment_before(text: &str, all: &[(usize, usize)], index: usize, marks: &[&str]) -> bool {
    all[..index]
        .iter()
        .rev()
        .map(|&(s, e)| text[s..e].trim())
        .find(|line| !line.is_empty())
        .is_some_and(|line| {
            marks
                .iter()
                .any(|mark| line.starts_with(mark) || line.ends_with("*/"))
        })
}

/// The keys of the members of the object that holds `at`, by the lines of the
/// same indentation between its brackets.
fn json_keys_near(text: &str, all: &[(usize, usize)], index: usize) -> Vec<String> {
    let width = indent(&text[all[index].0..all[index].1]);
    let mut keys = Vec::new();
    for step in [-1_isize, 1] {
        let mut at = index.cast_signed() + isize::from(step > 0);
        while at >= 0 && (at.cast_unsigned()) < all.len() {
            let (s, e) = all[at.cast_unsigned()];
            let line = &text[s..e];
            if !line.trim().is_empty() && indent(line) < width {
                break;
            }
            if indent(line) == width
                && let Some(rest) = line.trim().strip_prefix('"')
                && let Some((key, _)) = rest.split_once('"')
            {
                keys.push(key.to_owned());
            }
            at += step;
        }
    }
    keys
}

#[expect(
    clippy::too_many_lines,
    reason = "one list of the kinds of a format, each a few lines"
)]
pub fn json(text: &str) -> Vec<Kind> {
    let parts = lex::json(text);
    let code = lex::ranges(&parts, Part::Code);
    let strings = lex::ranges(&parts, Part::Str);
    let all = lines(text);
    let bytes = text.as_bytes();
    let next_code = |end: usize| text[end..].trim_start().chars().next();

    let keys: Vec<Edit> = strings
        .iter()
        .filter(|r| next_code(r.end) == Some(':'))
        .map(|r| Edit {
            start: r.end - 1,
            end: r.end - 1,
            with: "x".to_owned(),
        })
        .collect();
    let values: Vec<_> = strings
        .iter()
        .filter(|r| next_code(r.end) != Some(':'))
        .cloned()
        .collect();
    let mut operators = tokens(text, &code, "true", "false");
    operators.extend(tokens(text, &code, "false", "true"));
    operators.extend(tokens(text, &code, "null", "0"));
    let mut types = tokens(text, &code, "true", "\"true\"");
    types.extend(tokens(text, &code, "null", "\"null\""));
    let whole: Vec<Edit> = numbers(text, &code)
        .into_iter()
        .filter(|e| !matches!(bytes.get(e.end), Some(b'e' | b'E')))
        .map(|e| Edit {
            with: format!("{}.0", &text[e.start..e.end]),
            ..e
        })
        .collect();

    let mut order = Vec::new();
    let mut removal = Vec::new();
    let mut key_order = Vec::new();
    for (i, pair) in all.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let (la, lb) = (&text[a.0..a.1], &text[b.0..b.1]);
        let item = |line: &str| line.trim().strip_suffix(',').is_some_and(json_scalar);
        let plain = |line: (usize, usize)| {
            !lex::ranges(&parts, Part::Comment)
                .iter()
                .any(|r| r.start < line.1 && line.0 < r.end)
        };
        if item(la)
            && item(lb)
            && differ(la, lb)
            && indent(la) == indent(lb)
            && plain(a)
            && plain(b)
        {
            order.push(swap(text, a, b));
        }
        if json_member(la).is_some() || item(la) {
            removal.push(remove(text, a));
        }
        if let (Some(ka), Some(kb)) = (json_member(la), json_member(lb))
            && ka != kb
            && indent(la) == indent(lb)
            && plain(a)
            && plain(b)
            && !comment_before(text, &all, i, &["//", "/*", "*"])
        {
            let near = json_keys_near(text, &all, i);
            let mut unique = near.clone();
            unique.sort_unstable();
            unique.dedup();
            // An object with a duplicate key keeps its order, and an escaped
            // key can spell another key.
            if unique.len() == near.len() && !near.iter().any(|k| k.contains('\\')) {
                key_order.push(swap(text, a, b));
            }
        }
    }

    let mut comment_place = Vec::new();
    if lex::comments(&parts) == 1 {
        for (i, pair) in all.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let (la, lb) = (&text[a.0..a.1], &text[b.0..b.1]);
            let x = lb.trim();
            let simple = json_member(lb).is_some()
                || json_scalar(x.strip_suffix(',').unwrap_or(x))
                || x.strip_prefix('"')
                    .and_then(|r| r.split_once("\":"))
                    .is_some_and(|(_, v)| json_scalar(v));
            let lone = la.trim_start().starts_with("//")
                && parts.iter().any(|(r, p)| {
                    *p == Part::Comment && r.start == a.0 + indent(la) && r.end == a.1
                });
            if lone && simple && all.get(i + 2).is_some() {
                comment_place.push(swap(text, a, b));
            }
        }
    }

    vec![
        Kind::changed("value", numbers(text, &code)),
        Kind::changed("key", keys),
        Kind::changed("word", words(text, &values)),
        Kind::changed("operator", operators),
        Kind::changed("order", order),
        Kind::changed("comment", words(text, &lex::ranges(&parts, Part::Comment))),
        Kind::changed("removal", removal),
        Kind::changed("number-kind", whole),
        Kind::changed("type", types),
        Kind::named("key-order", "key-order", key_order),
        Kind::named("comment-place", "comment-place", comment_place),
    ]
}

/// Whether a TOML value on one line is complete and simple: a basic or literal
/// string, a number, a boolean, a date, or an array or inline table that closes
/// on the line.
fn toml_value(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.starts_with("\"\"\"") || value.starts_with("'''") {
        return false;
    }
    let opens = value.matches(['[', '{']).count();
    let closes = value.matches([']', '}']).count();
    opens == closes
}

/// The key of a line `key = value` with a simple value.
fn toml_pair(line: &str) -> Option<&str> {
    let (key, value) = line.split_once('=')?;
    let key = key.trim();
    let bare = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.\"".contains(&b))
        && !line.trim_start().starts_with('[');
    (bare && toml_value(value)).then_some(key)
}

/// The depth of the brackets of code at the start of each line of TOML, so that
/// a line inside a multi-line array reads as no pair.
fn toml_depths(text: &str, parts: &lex::Parts, all: &[(usize, usize)]) -> Vec<i32> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut found = Vec::with_capacity(all.len());
    for &(s, e) in all {
        found.push(depth);
        for (at, byte) in bytes.iter().enumerate().take(e).skip(s) {
            if lex::part_at(parts, at) == Part::Code {
                match byte {
                    b'[' | b'{' => depth += 1,
                    b']' | b'}' => depth -= 1,
                    _ => {}
                }
            }
        }
    }
    found
}

#[expect(
    clippy::too_many_lines,
    reason = "one list of the kinds of a format, each a few lines"
)]
pub fn toml(text: &str) -> Vec<Kind> {
    let parts = lex::toml(text);
    let code = lex::ranges(&parts, Part::Code);
    let comments = lex::ranges(&parts, Part::Comment);
    let all = lines(text);
    let plain = |line: (usize, usize)| !comments.iter().any(|r| r.start < line.1 && line.0 < r.end);
    let mut operators = tokens(text, &code, "true", "false");
    operators.extend(tokens(text, &code, "false", "true"));

    let mut keys = Vec::new();
    let mut removal = Vec::new();
    let mut types = Vec::new();
    let mut tables = Vec::new();
    let mut order = Vec::new();
    let mut key_order = Vec::new();
    let mut comment_place = Vec::new();
    let depth = toml_depths(text, &parts, &all);
    // A pair stands at the margin of brackets, with its key in code.
    let pair_at = |i: usize| {
        let (s, e) = all[i];
        let line = &text[s..e];
        toml_pair(line).filter(|key| {
            let at = s + line.find(key).expect("the key");
            depth[i] == 0
                && depth.get(i + 1).is_none_or(|d| *d == 0)
                && lex::all_code(&parts, &(s..at + key.len()))
        })
    };
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = &text[s..e];
        let trimmed = line.trim();
        let lone = parts
            .iter()
            .any(|(r, p)| *p == Part::Comment && r.start == s + indent(line) && r.end == e);
        if comments.len() == 1
            && trimmed.starts_with('#')
            && lone
            && let Some(&(s2, e2)) = all.get(i + 1)
            && plain((s2, e2))
            && pair_at(i + 1).is_some()
            && all.get(i + 2).is_some()
        {
            comment_place.push(swap(text, (s, e), (s2, e2)));
        }
        if !lex::all_code(&parts, &(s..s + 1)) {
            continue;
        }
        if let Some(key) = pair_at(i) {
            let at = s + line.find(key).expect("the key");
            keys.push(Edit {
                start: at + key.len(),
                end: at + key.len(),
                with: "x".to_owned(),
            });
            removal.push(remove(text, (s, e)));
            let value = line.split_once('=').expect("a pair").1.trim();
            if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) && plain((s, e)) {
                let at = s + line.rfind(value).expect("the value");
                types.push(Edit {
                    start: at + value.len(),
                    end: at + value.len(),
                    with: ".0".to_owned(),
                });
            }
        }
        if depth[i] == 0
            && trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && !trimmed.contains(['"', '\'', '='])
        {
            let close = s + line.find(']').expect("a bracket");
            tables.push(Edit {
                start: close,
                end: close,
                with: "x".to_owned(),
            });
        }
        if let Some(&(s2, e2)) = all.get(i + 1) {
            let next = &text[s2..e2];
            let item = |l: &str| {
                let t = l.trim();
                t.ends_with(',')
                    && !t.contains(['=', '[', '{', '#'])
                    && t.len() > 1
                    && indent(l) > 0
            };
            if item(line) && item(next) && differ(line, next) && indent(line) == indent(next) {
                order.push(swap(text, (s, e), (s2, e2)));
            }
            if let (Some(ka), Some(kb)) = (pair_at(i), pair_at(i + 1))
                && ka != kb
                && lex::all_code(&parts, &(s2..s2 + 1))
                && plain((s, e))
                && plain((s2, e2))
                && !comment_before(text, &all, i, &["#"])
            {
                key_order.push(swap(text, (s, e), (s2, e2)));
            }
        }
    }

    vec![
        Kind::changed("value", numbers(text, &code)),
        Kind::changed("key", keys),
        Kind::changed("word", words(text, &lex::ranges(&parts, Part::Str))),
        Kind::changed("operator", operators),
        Kind::changed("order", order),
        Kind::changed("comment", words(text, &comments)),
        Kind::changed("removal", removal),
        Kind::changed("type", types),
        Kind::changed("table", tables),
        Kind::named("key-order", "key-order", key_order),
        Kind::named("comment-place", "comment-place", comment_place),
    ]
}

/// The key of a YAML line `key: scalar` with a plain one-line scalar that no
/// anchor, alias, tag, block indicator, flow collection or comment touches.
pub fn yaml_pair(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let (key, value) = trimmed.split_once(": ")?;
    let value = value.trim();
    let simple_key = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
    let simple_value = !value.is_empty()
        && !value.contains([
            '#', '&', '*', '!', '|', '>', '{', '}', '[', ']', ',', '"', '\'', ':',
        ])
        && !value.starts_with(['%', '@', '`', ',', '?', '-']);
    (simple_key && simple_value && key != "<<").then_some(key)
}

#[expect(
    clippy::too_many_lines,
    reason = "one list of the kinds of a format, each a few lines"
)]
pub fn yaml(text: &str) -> Vec<Kind> {
    let parts = lex::yaml(text);
    let comments = lex::ranges(&parts, Part::Comment);
    let all = lines(text);
    let mut values = Vec::new();
    let mut keys = Vec::new();
    let mut operators = Vec::new();
    let mut order = Vec::new();
    let mut removal = Vec::new();
    let mut types = Vec::new();
    let mut key_order = Vec::new();
    let mut comment_place = Vec::new();
    let item = |line: &str| {
        let t = line.trim_start();
        t.strip_prefix("- ").is_some_and(|v| {
            let v = v.trim();
            !v.is_empty() && !v.contains([':', '#', '&', '*', '!', '|', '>', '{', '['])
        })
    };
    let block = block_scalars(text, &all);
    // Whether the next line that holds text, if any, is no deeper than line i.
    let childless = |i: usize| {
        let width = indent(&text[all[i].0..all[i].1]);
        all[i + 1..]
            .iter()
            .map(|&(s, e)| &text[s..e])
            .find(|line| !line.trim().is_empty())
            .is_none_or(|line| indent(line) <= width)
    };
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = &text[s..e];
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, _)) = trimmed
            .strip_prefix("- ")
            .unwrap_or(trimmed)
            .split_once(':')
            && !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            let at = s + line.find(key).expect("the key") + key.len();
            keys.push(Edit {
                start: at,
                end: at,
                with: "x".to_owned(),
            });
        }
        if let Some((_, value)) = line.split_once(": ") {
            let start = e - value.len();
            let end = comments
                .iter()
                .find(|r| r.start >= start && r.start < e)
                .map_or(e, |r| r.start);
            values.push(start..end);
            let range = start..end;
            let value = std::slice::from_ref(&range);
            operators.extend(tokens(text, value, "true", "false"));
            operators.extend(tokens(text, value, "false", "true"));
        }
        if let Some(value) = trimmed.strip_prefix("- ") {
            values.push(e - value.len()..e);
        }
        if (yaml_pair(line).is_some() || item(line)) && childless(i) {
            removal.push(remove(text, (s, e)));
        }
        if yaml_pair(line).is_some() && !block[i] {
            let value = line.split_once(": ").expect("a pair").1.trim();
            if value.bytes().all(|b| b.is_ascii_digit())
                || ["true", "false", "null", "~"].contains(&value)
            {
                let at = s + line.rfind(value).expect("the value");
                types.push(Edit {
                    start: at,
                    end: at + value.len(),
                    with: format!("\"{value}\""),
                });
            }
        }
        let Some(&(s2, e2)) = all.get(i + 1) else {
            continue;
        };
        let next = &text[s2..e2];
        if item(line)
            && item(next)
            && differ(line, next)
            && indent(line) == indent(next)
            && !block[i]
            && !block[i + 1]
        {
            order.push(swap(text, (s, e), (s2, e2)));
        }
        if let (Some(ka), Some(kb)) = (yaml_pair(line), yaml_pair(next))
            && ka != kb
            && !block[i]
            && !block[i + 1]
            && indent(line) == indent(next)
            && !trimmed.starts_with("- ")
            && childless(i + 1)
            && !comment_before(text, &all, i, &["#"])
        {
            key_order.push(swap(text, (s, e), (s2, e2)));
        }
    }
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = &text[s..e];
        if comments.len() == 1
            && line.trim_start().starts_with('#')
            && let Some(&(s2, e2)) = all.get(i + 1)
            && (yaml_pair(&text[s2..e2]).is_some() || item(&text[s2..e2]))
            && !block[i]
            && !block[i + 1]
            && childless(i + 1)
            && all.get(i + 2).is_some()
        {
            comment_place.push(swap(text, (s, e), (s2, e2)));
        }
    }
    let code = lex::ranges(&parts, Part::Code);
    let mut strings = lex::ranges(&parts, Part::Str);
    strings.extend(values);
    let quotes: Vec<Edit> = yaml11_quotes(text, &all, 0..all.len())
        .into_iter()
        .filter(|edit| {
            let line = all
                .iter()
                .position(|&(s, e)| s <= edit.start && edit.start <= e);
            line.is_some_and(|i| !block[i]) && lex::part_at(&parts, edit.start) == Part::Code
        })
        .collect();
    vec![
        Kind::changed("value", numbers(text, &code)),
        Kind::changed("key", keys),
        Kind::changed("word", words(text, &strings)),
        Kind::named(
            "yaml11-quote",
            "yaml11-value",
            strings_of_yaml12(text, &quotes),
        ),
        Kind::changed("yaml11-octal-quote", numbers_of_yaml12(text, quotes)),
        Kind::changed("operator", operators),
        Kind::changed("order", order),
        Kind::changed("comment", words(text, &comments)),
        Kind::changed("removal", removal),
        Kind::changed("type", types),
        Kind::named("key-order", "key-order", key_order),
        Kind::named("comment-place", "comment-place", comment_place),
        Kind::changed("directive", yaml_directives(text, &all, &block)),
    ]
}

/// The edits that add a reserved directive before the first document of a
/// YAML text, with a `---` where the document has none, and that remove or
/// rename each directive that the text holds.
fn yaml_directives(text: &str, all: &[(usize, usize)], block: &[bool]) -> Vec<Edit> {
    let mut found = Vec::new();
    let unmarked = |(s, e): (usize, usize)| {
        let line = &text[s..e];
        let bare = line.trim_start_matches('\u{feff}');
        (s + line.len() - bare.len(), bare)
    };
    let first = all.iter().map(|&line| unmarked(line)).find(|(_, line)| {
        let trimmed = line.trim();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    if let Some((at, line)) = first {
        let explicit = line.starts_with('%') || line.split([' ', '\t']).next() == Some("---");
        found.push(Edit {
            start: at,
            end: at,
            with: if explicit {
                "%MUTANT x\n"
            } else {
                "%MUTANT x\n---\n"
            }
            .to_owned(),
        });
    }
    for (i, &line) in all.iter().enumerate() {
        let (at, bare) = unmarked(line);
        if bare.starts_with('%') && !block[i] {
            found.push(remove(text, (at, line.1)));
            found.push(Edit {
                start: at + 1,
                end: at + 1,
                with: "X".to_owned(),
            });
        }
    }
    found
}

/// Whether a plain scalar is one that a reader of YAML 1.1 takes for another
/// type than YAML 1.2 does: a boolean word such as `no`, `on` or `y`, a number
/// in base 60 such as `1:20`, an octal number such as `010`, or a date. The
/// mutation `type` quotes the scalars that both read as another type than a
/// string, such as `true` and `~`.
fn yaml11(value: &str) -> bool {
    const WORDS: [&str; 16] = [
        "y", "Y", "yes", "Yes", "YES", "n", "N", "no", "No", "NO", "on", "On", "ON", "off", "Off",
        "OFF",
    ];
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let base60 = value
        .split_once(':')
        .is_some_and(|(a, b)| digits(a) && b.len() == 2 && digits(b));
    let octal = value.len() > 1
        && value.starts_with('0')
        && value.bytes().all(|b| (b'0'..=b'7').contains(&b));
    let date = value.len() == 10
        && value.split('-').map(str::len).eq([4, 2, 2])
        && value.split('-').all(digits);
    WORDS.contains(&value) || base60 || octal || date
}

/// The edits of `yaml11_quotes` that quote a scalar that YAML 1.2 reads as a
/// string, such as `on`, `1:20` or a date, which a reader of YAML 1.1 reads
/// as another type, so that the library reads the two texts as the same
/// apart from `yaml11-value`.
pub fn strings_of_yaml12(text: &str, quotes: &[Edit]) -> Vec<Edit> {
    quotes
        .iter()
        .filter(|edit| !octal(&text[edit.start..edit.end]))
        .cloned()
        .collect()
}

/// The edits of `yaml11_quotes` that quote an octal number such as `010`,
/// which YAML 1.2 reads as the decimal integer 10, so that the quoted string
/// is a real change.
pub fn numbers_of_yaml12(text: &str, quotes: Vec<Edit>) -> Vec<Edit> {
    quotes
        .into_iter()
        .filter(|edit| octal(&text[edit.start..edit.end]))
        .collect()
}

fn octal(value: &str) -> bool {
    value.len() > 1 && value.starts_with('0') && value.bytes().all(|b| (b'0'..=b'7').contains(&b))
}

/// The edits that quote a plain key or value of the kinds of `yaml11`, in the
/// lines of `range`, such as `on:` to `"on":` or `date: 2024-01-01` to
/// `date: "2024-01-01"`.
pub fn yaml11_quotes(
    text: &str,
    all: &[(usize, usize)],
    range: std::ops::Range<usize>,
) -> Vec<Edit> {
    let mut found = Vec::new();
    let block = block_scalars(text, &all[range.clone()]);
    for (k, &(s, e)) in all[range].iter().enumerate() {
        if block[k] {
            continue;
        }
        let line = &text[s..e];
        let trimmed = line
            .trim_start()
            .strip_prefix("- ")
            .unwrap_or(line.trim_start());
        let lead = e - trimmed.len();
        if let Some((key, value)) = trimmed.split_once(':') {
            if yaml11(key) {
                found.push(Edit {
                    start: lead,
                    end: lead + key.len(),
                    with: format!("\"{key}\""),
                });
            }
            let value = value.split(" #").next().unwrap_or("");
            let v = value.trim();
            if !v.is_empty() && yaml11(v) {
                let at = lead + key.len() + 1 + value.find(v).expect("the value");
                found.push(Edit {
                    start: at,
                    end: at + v.len(),
                    with: format!("\"{v}\""),
                });
            }
        } else if yaml11(trimmed.trim()) && line.trim_start().starts_with("- ") {
            let v = trimmed.trim();
            found.push(Edit {
                start: lead,
                end: lead + v.len(),
                with: format!("\"{v}\""),
            });
        }
    }
    found
}

/// The quote of a scalar that `line` opens and doesn't close.
fn opens_quote(line: &str) -> Option<char> {
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        match quote {
            None if c == '#' && previous.is_whitespace() => return None,
            None if (c == '"' || c == '\'')
                && (previous.is_whitespace() || "[{,:-".contains(previous)) =>
            {
                quote = Some(c);
            }
            Some('"') if c == '\\' => {
                chars.next();
            }
            Some('\'') if c == '\'' && chars.peek() == Some(&'\'') => {
                chars.next();
            }
            Some(q) if c == q => quote = None,
            _ => {}
        }
        previous = c;
    }
    quote
}

/// Whether `line` closes a quoted scalar that an earlier line opened.
fn closes(line: &str, quote: char) -> bool {
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let escape = quote == '"' && c == '\\';
        let doubled = quote == '\'' && c == '\'' && chars.peek() == Some(&'\'');
        if escape || doubled {
            chars.next();
        } else if c == quote {
            return true;
        }
    }
    false
}

/// Which lines lie inside a block scalar or a quoted scalar of several lines:
/// the lines deeper than a line whose value opens with `|` or `>`, up to the
/// next line that isn't, and the lines after a quote that its line doesn't
/// close, up to the line that does.
fn block_scalars(text: &str, all: &[(usize, usize)]) -> Vec<bool> {
    let mut inside = vec![false; all.len()];
    let mut open: Option<usize> = None;
    let mut quote: Option<char> = None;
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = &text[s..e];
        if let Some(q) = quote {
            inside[i] = true;
            if closes(line, q) {
                quote = None;
            }
            continue;
        }
        if let Some(width) = open {
            if line.trim().is_empty() || indent(line) > width {
                inside[i] = true;
                continue;
            }
            open = None;
        }
        quote = opens_quote(line);
        let value = line.split_once(": ").map_or_else(
            || line.trim_start().strip_prefix("- ").unwrap_or(""),
            |(_, v)| v,
        );
        let value = value.split(" #").next().unwrap_or("").trim();
        // An anchor or a tag can stand before the indicator of a block scalar.
        let value = value
            .split_whitespace()
            .find(|token| !token.starts_with(['&', '!']))
            .unwrap_or("");
        if value.starts_with(['|', '>']) {
            open = Some(indent(line));
        }
    }
    inside
}

/// The edits of a change of the order of two keys of the YAML of a front
/// matter, whose lines are `lines` of `text`.
pub fn yaml_key_order(
    text: &str,
    all: &[(usize, usize)],
    range: std::ops::Range<usize>,
) -> Vec<Edit> {
    let mut found = Vec::new();
    let block = block_scalars(text, &all[range.clone()]);
    for i in range.clone() {
        if i + 1 >= range.end {
            break;
        }
        if block[i - range.start] || block[i + 1 - range.start] {
            continue;
        }
        let (a, b) = (all[i], all[i + 1]);
        let (la, lb) = (&text[a.0..a.1], &text[b.0..b.1]);
        let after = all.get(i + 2).map(|&(s, e)| &text[s..e]);
        let comment = all[range.start..i]
            .iter()
            .rev()
            .map(|&(s, e)| text[s..e].trim())
            .find(|line| !line.is_empty())
            .is_some_and(|line| line.starts_with('#'));
        if let (Some(ka), Some(kb)) = (yaml_pair(la), yaml_pair(lb))
            && ka != kb
            && indent(la) == 0
            && indent(lb) == 0
            && after.is_none_or(|l| l.is_empty() || indent(l) == 0)
            && !comment
        {
            found.push(mutate::swap(text, a, b));
        }
    }
    found
}
