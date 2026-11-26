//! The mutations of Markdown.

use std::ops::Range;

use crate::harness::{
    lex::{self, Block},
    mutate::{Edit, Kind, indent, lines, numbers, remove, swap, words},
    mutate_data,
};

/// The tags of the fences that a caller can read in a format of their own, which
/// the library can read as more than their text.
const FORMAT_TAGS: [&str; 22] = [
    "json",
    "jsonc",
    "toml",
    "yaml",
    "yml",
    "markdown",
    "md",
    "js",
    "javascript",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "typescript",
    "mts",
    "cts",
    "tsx",
    "json5",
    "jsonl",
    "mdx",
    "vue",
    "svelte",
];

/// Whether two items of a list say different things once their markers, their
/// whitespace and the marks of emphasis are dropped, and neither holds an
/// escape.
fn says_else(a: &str, b: &str) -> bool {
    let norm = |line: &str| -> String {
        let t = line.trim_start();
        t[marker(line).unwrap_or(0).min(t.len())..]
            .chars()
            .filter(|c| !c.is_whitespace() && !"*_".contains(*c))
            .collect()
    };
    let spelled = |line: &str| line.contains('\\') || line.contains('&');
    !spelled(a) && !spelled(b) && norm(a) != norm(b)
}

/// The length of the marker of a list item that opens `line` after its
/// indentation, with the space after it, or none.
fn marker(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let bytes = trimmed.as_bytes();
    let dense: Vec<u8> = bytes.iter().copied().filter(|&b| b != b' ').collect();
    if dense.len() >= 3 && dense.iter().all(|&b| b == dense[0]) && b"-*_".contains(&dense[0]) {
        // A thematic break.
        return None;
    }
    if bytes.len() >= 2 && b"-*+".contains(&bytes[0]) && bytes[1] == b' ' {
        return Some(2);
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    (digits > 0
        && digits <= 9
        && bytes.len() > digits + 1
        && b".)".contains(&bytes[digits])
        && bytes[digits + 1] == b' ')
        .then_some(digits + 2)
}

/// The ranges of the single-backtick code spans of a line that holds an even
/// number of backticks and no escaped one.
fn code_spans(line: &str, offset: usize) -> Vec<Range<usize>> {
    // A backtick inside a tag, an autolink or a destination can pair with
    // another in a way that only a parser sees.
    if !line.matches('`').count().is_multiple_of(2)
        || line.contains("\\`")
        || line.contains("``")
        || line.contains(['<', '('])
    {
        return Vec::new();
    }
    let ticks: Vec<usize> = line.match_indices('`').map(|(at, _)| at).collect();
    ticks
        .chunks(2)
        .map(|pair| offset + pair[0] + 1..offset + pair[1])
        .collect()
}

/// The edits that turn emphasis of one word, `*word*` or `_word_`, into strong
/// emphasis, outside code spans.
fn emphasis(text: &str, line: (usize, usize)) -> Vec<Edit> {
    let (s, e) = line;
    let bytes = text.as_bytes();
    let spans = code_spans(&text[s..e], s);
    let mut found = Vec::new();
    for at in s..e {
        let delim = bytes[at];
        if !b"*_".contains(&delim) || spans.iter().any(|r| r.contains(&at)) {
            continue;
        }
        let before = at.checked_sub(1).map(|i| bytes[i]);
        if before.is_some_and(|b| b.is_ascii_alphanumeric() || b"*_\\".contains(&b)) {
            continue;
        }
        let word = (at + 1..e)
            .take_while(|&i| bytes[i].is_ascii_alphanumeric())
            .count();
        let close = at + 1 + word;
        if word > 0
            && bytes.get(close) == Some(&delim)
            && bytes
                .get(close + 1)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && !b"*_".contains(b))
        {
            found.push(Edit {
                start: at,
                end: close + 1,
                with: format!("**{}**", &text[at + 1..close]),
            });
        }
    }
    found
}

#[expect(
    clippy::too_many_lines,
    reason = "one list of the kinds of a format, each a few lines"
)]
pub fn markdown(text: &str) -> Vec<Kind> {
    let all = lines(text);
    let texts: Vec<&str> = all.iter().map(|&(s, e)| &text[s..e]).collect();
    let kinds = lex::markdown(&texts);
    let mut values = Vec::new();
    let mut prose = Vec::new();
    let mut front = Vec::new();
    let mut comments = Vec::new();
    let mut names = Vec::new();
    let mut headings = Vec::new();
    let mut order = Vec::new();
    let mut removal = Vec::new();
    let mut emphases = Vec::new();
    let mut spans = Vec::new();
    let mut fences = Vec::new();
    let mut loose = Vec::new();
    let mut definitions = Vec::new();
    let front_lines: Vec<usize> = (0..all.len())
        .filter(|&i| kinds[i] == Block::FrontMatter)
        .collect();

    // Whether a code span that an earlier line of the paragraph opened is open.
    let mut ticks_open = false;
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = texts[i];
        let after_open = ticks_open;
        ticks_open = kinds[i] == Block::Body
            && !line.trim().is_empty()
            && (ticks_open == line.matches('`').count().is_multiple_of(2));
        match kinds[i] {
            Block::FrontMatter => {
                if let Some((_, value)) = line.split_once(": ") {
                    front.push(e - value.len()..e);
                }
                values.push(s..e);
            }
            Block::Comment => comments.push(s..e),
            Block::Fence(open) => {
                values.push(s..e);
                prose.push(s..e);
                if !FORMAT_TAGS.contains(&lex::fence_tag(texts[open]).as_str()) {
                    let gap = line.trim_start().find(' ').map(|at| s + indent(line) + at);
                    if let Some(at) = gap.filter(|&at| at > s + indent(line)) {
                        fences.push(Edit {
                            start: at,
                            end: at,
                            with: " ".to_owned(),
                        });
                    }
                }
            }
            Block::Marker => {}
            Block::Body => {
                let start = s + indent(line) + marker(line).unwrap_or(0);
                values.push(start..e);
                prose.push(s..e);
                emphases.extend(emphasis(text, (s, e)));
                for span in if after_open {
                    Vec::new()
                } else {
                    code_spans(line, s)
                } {
                    let inner = &text[span.clone()];
                    if let Some(at) = inner.trim().find(' ') {
                        let at = span.start + (inner.len() - inner.trim_start().len()) + at;
                        spans.push(Edit {
                            start: at,
                            end: at,
                            with: " ".to_owned(),
                        });
                    }
                }
                for (at, _) in line.match_indices("](") {
                    if let Some(close) = line[at..].find(')') {
                        let end = s + at + close;
                        if close > 2 {
                            names.push(Edit {
                                start: end,
                                end,
                                with: "x".to_owned(),
                            });
                        }
                    }
                }
                let trimmed = line.trim_start();
                let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
                if (1..=5).contains(&hashes)
                    && trimmed.as_bytes().get(hashes) == Some(&b' ')
                    && indent(line) < 4
                {
                    headings.push(Edit {
                        start: s + indent(line),
                        end: s + indent(line),
                        with: "#".to_owned(),
                    });
                }
                if indent(line) < 4
                    && trimmed.starts_with('[')
                    && let Some(colon) = trimmed.find("]:")
                    && let Some(dest) = trimmed[colon + 2..].split_whitespace().next()
                {
                    let at = s
                        + line.find(dest).expect("the destination")
                        + dest.trim_end_matches('>').len();
                    definitions.push(Edit {
                        start: at,
                        end: at,
                        with: "x".to_owned(),
                    });
                }
                let item = marker(line).is_some();
                if (item || trimmed.starts_with(|c: char| c.is_ascii_alphabetic()))
                    && indent(line) < 4
                {
                    removal.push(remove(text, (s, e)));
                }
                if item
                    && let Some(&next) = texts.get(i + 1)
                    && kinds.get(i + 1) == Some(&Block::Body)
                    && marker(next).is_some()
                    && indent(next) == indent(line)
                    && next.trim_start().as_bytes()[0] == trimmed.as_bytes()[0]
                    && says_else(next, line)
                    && texts.get(i + 2).is_none_or(|after| {
                        after.trim().is_empty()
                            || (marker(after).is_some() && indent(after) == indent(line))
                    })
                {
                    order.push(swap(text, (s, e), all[i + 1]));
                }
            }
        }
    }

    // A tight list at the margin that a blank line would make loose: its items
    // each take one line, and no line of the list's own follows them.
    let mut i = 0;
    while i < all.len() {
        let bullet = |j: usize| {
            kinds.get(j) == Some(&Block::Body)
                && marker(texts[j]) == Some(2)
                && indent(texts[j]) == 0
        };
        if !bullet(i) || (i > 0 && bullet(i - 1)) {
            i += 1;
            continue;
        }
        let char = texts[i].as_bytes()[0];
        let mut end = i;
        while bullet(end + 1) && texts[end + 1].as_bytes()[0] == char {
            end += 1;
        }
        let after_blank = texts.get(end + 1).is_none_or(|l| l.trim().is_empty());
        let next_text = texts[end + 1..].iter().find(|l| !l.trim().is_empty());
        let ends = next_text.is_none_or(|l| indent(l) == 0 && !l.starts_with(char as char));
        let before = i == 0 || texts[i - 1].trim().is_empty();
        if end > i && after_blank && ends && before {
            let at = all[i].1;
            loose.push(Edit {
                start: at,
                end: at,
                with: "\n".to_owned(),
            });
        }
        i = end + 1;
    }

    let (key_order, quotes) = match (front_lines.first(), front_lines.last()) {
        (Some(&first), Some(&last)) => (
            mutate_data::yaml_key_order(text, &all, first..last + 1),
            mutate_data::yaml11_quotes(text, &all, first..last + 1),
        ),
        _ => (Vec::new(), Vec::new()),
    };
    vec![
        // A number before `)` can be the marker of an ordered list's item, whose
        // number after the first is spelling.
        Kind::changed(
            "value",
            numbers(text, &values)
                .into_iter()
                .filter(|e| text.as_bytes().get(e.end) != Some(&b')'))
                .collect(),
        ),
        Kind::changed("name", names),
        Kind::changed("word", words(text, &prose)),
        Kind::changed("operator", headings),
        Kind::changed("order", order),
        Kind::changed("comment", words(text, &comments)),
        Kind::changed("removal", removal),
        Kind::changed("emphasis", emphases),
        Kind::changed("code-span", spans),
        Kind::changed("fence", fences),
        Kind::changed("loose", loose),
        Kind::changed("definition", definitions),
        Kind::changed("front-matter", words(text, &front)),
        Kind::named(
            "yaml11-quote",
            "yaml11-value",
            mutate_data::strings_of_yaml12(text, &quotes),
        ),
        Kind::changed(
            "yaml11-octal-quote",
            mutate_data::numbers_of_yaml12(text, quotes),
        ),
        Kind::named("key-order", "key-order", key_order),
    ]
}

/// The tags of the fences of the script formats.
const SCRIPT_TAGS: [&str; 10] = [
    "js",
    "javascript",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "typescript",
    "mts",
    "cts",
    "tsx",
];

/// Whether each line of a text, from 0, can lie in the code of a fence of a
/// script: a line that the lexer reads in such a fence, or that lies inside a
/// fence of a script tag, opened after any `>`, list markers and spaces and
/// closed by a run of its character at least as long, so that a fence in a
/// block quote, which the lexer doesn't read, and one inside another fence
/// count too.
pub fn script_lines(text: &str) -> Vec<bool> {
    let all = lines(text);
    let texts: Vec<&str> = all.iter().map(|&(s, e)| &text[s..e]).collect();
    let kinds = lex::markdown(&texts);
    let mut found: Vec<bool> = kinds
        .iter()
        .map(|kind| match kind {
            Block::Fence(open) => SCRIPT_TAGS.contains(&lex::fence_tag(texts[*open]).as_str()),
            _ => false,
        })
        .collect();
    // The fences that are open, each by its character, the length of its
    // run and whether its tag is a script's, so that a script fence inside a
    // fence of Markdown counts too.
    let mut open: Vec<(char, usize, bool)> = Vec::new();
    for (i, line) in texts.iter().enumerate() {
        let bare = line.trim_start_matches(|c: char| " \t>-*+.)0123456789".contains(c));
        let fence = ['`', '~']
            .into_iter()
            .map(|c| (c, bare.chars().take_while(|&b| b == c).count()))
            .find(|&(_, run)| run >= 3);
        let in_script = open.iter().any(|&(_, _, script)| script);
        match fence {
            Some((c, run))
                if open
                    .last()
                    .is_some_and(|&(char, length, _)| char == c && run >= length)
                    && bare[run..].trim().is_empty() =>
            {
                found[i] |= in_script;
                open.pop();
            }
            Some((c, run)) => {
                let script = SCRIPT_TAGS.contains(&lex::fence_tag(bare).as_str());
                found[i] |= in_script || script;
                open.push((c, run, script));
            }
            None => found[i] |= in_script,
        }
    }
    found.push(false);
    found
}
