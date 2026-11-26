//! Small scanners that find where the strings, the comments and the code of a
//! text lie, so that a mutation can choose its site. They read no grammar: a
//! mutation of a real change is a change wherever it lands, and only the
//! mutations of a named thing need a site that they are sure of.

use std::ops::Range;

/// What a run of a text holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Code,
    Str,
    Comment,
    /// A template literal of a script.
    Template,
    /// A regular expression literal of a script.
    Regex,
}

/// The runs of a text, in order, that together cover it.
pub type Parts = Vec<(Range<usize>, Part)>;

/// The part at byte `at`.
pub fn part_at(parts: &Parts, at: usize) -> Part {
    parts
        .iter()
        .find(|(range, _)| range.contains(&at))
        .map_or(Part::Code, |&(_, part)| part)
}

/// The ranges of the parts of one kind.
pub fn ranges(parts: &Parts, kind: Part) -> Vec<Range<usize>> {
    parts
        .iter()
        .filter(|(_, part)| *part == kind)
        .map(|(range, _)| range.clone())
        .collect()
}

/// The number of comments of a text.
pub fn comments(parts: &Parts) -> usize {
    parts
        .iter()
        .filter(|(_, part)| *part == Part::Comment)
        .count()
}

/// Whether a range of the text holds only code.
pub fn all_code(parts: &Parts, range: &Range<usize>) -> bool {
    parts
        .iter()
        .filter(|(r, _)| r.start < range.end && range.start < r.end)
        .all(|(_, part)| *part == Part::Code)
}

fn push(parts: &mut Parts, range: Range<usize>, part: Part) {
    if range.is_empty() {
        return;
    }
    if let Some((last, kind)) = parts.last_mut()
        && *kind == part
        && last.end == range.start
    {
        last.end = range.end;
        return;
    }
    parts.push((range, part));
}

/// The end of a quoted string that opens at `start` with `quote`, after the
/// closing quote, with `\` escaping the next byte where `escapes` holds.
fn string_end(bytes: &[u8], start: usize, quote: &[u8], escapes: bool, lines: bool) -> usize {
    let mut at = start + quote.len();
    while at < bytes.len() {
        if escapes && bytes[at] == b'\\' {
            at += 2;
            continue;
        }
        if bytes[at..].starts_with(quote) {
            return at + quote.len();
        }
        if !lines && bytes[at] == b'\n' {
            return at;
        }
        at += 1;
    }
    bytes.len()
}

/// The parts of JSON or JSON with comments.
pub fn json(text: &str) -> Parts {
    let bytes = text.as_bytes();
    let mut parts = Parts::new();
    let mut at = 0;
    let mut code = 0;
    while at < bytes.len() {
        let (end, part) = match bytes[at] {
            b'"' => (string_end(bytes, at, b"\"", true, false), Part::Str),
            b'/' if bytes.get(at + 1) == Some(&b'/') => (line_end(bytes, at), Part::Comment),
            b'/' if bytes.get(at + 1) == Some(&b'*') => (block_end(bytes, at), Part::Comment),
            _ => {
                at += 1;
                continue;
            }
        };
        push(&mut parts, code..at, Part::Code);
        push(&mut parts, at..end, part);
        at = end;
        code = end;
    }
    push(&mut parts, code..bytes.len(), Part::Code);
    parts
}

/// The parts of TOML.
pub fn toml(text: &str) -> Parts {
    let bytes = text.as_bytes();
    let mut parts = Parts::new();
    let mut at = 0;
    let mut code = 0;
    while at < bytes.len() {
        let (end, part) = if bytes[at..].starts_with(b"\"\"\"") {
            (string_end(bytes, at, b"\"\"\"", true, true), Part::Str)
        } else if bytes[at..].starts_with(b"'''") {
            (string_end(bytes, at, b"'''", false, true), Part::Str)
        } else {
            match bytes[at] {
                b'"' => (string_end(bytes, at, b"\"", true, false), Part::Str),
                b'\'' => (string_end(bytes, at, b"'", false, false), Part::Str),
                b'#' => (line_end(bytes, at), Part::Comment),
                _ => {
                    at += 1;
                    continue;
                }
            }
        };
        push(&mut parts, code..at, Part::Code);
        push(&mut parts, at..end, part);
        at = end;
        code = end;
    }
    push(&mut parts, code..bytes.len(), Part::Code);
    parts
}

/// The parts of YAML, line by line: a comment starts at a `#` that opens its
/// line or follows a space, outside a quoted scalar on that line.
pub fn yaml(text: &str) -> Parts {
    let bytes = text.as_bytes();
    let mut parts = Parts::new();
    let mut at = 0;
    let mut code = 0;
    while at < bytes.len() {
        let (end, part) = match bytes[at] {
            b'"' if at == 0 || b" \t[{,:-".contains(&bytes[at - 1]) => {
                (string_end(bytes, at, b"\"", true, false), Part::Str)
            }
            b'\'' if at == 0 || b" \t[{,:-".contains(&bytes[at - 1]) => {
                (string_end(bytes, at, b"'", false, false), Part::Str)
            }
            b'#' if at == 0 || b" \t\n".contains(&bytes[at - 1]) => {
                (line_end(bytes, at), Part::Comment)
            }
            _ => {
                at += 1;
                continue;
            }
        };
        push(&mut parts, code..at, Part::Code);
        push(&mut parts, at..end, part);
        at = end;
        code = end;
    }
    push(&mut parts, code..bytes.len(), Part::Code);
    parts
}

/// The parts of a script of JavaScript or TypeScript. A `/` starts a regular
/// expression where the code before it, past spaces, ends in an operator, a
/// bracket or nothing.
pub fn script(text: &str) -> Parts {
    let bytes = text.as_bytes();
    let mut parts = Parts::new();
    let mut at = 0;
    let mut code = 0;
    while at < bytes.len() {
        let (end, part) = match bytes[at] {
            b'"' => (string_end(bytes, at, b"\"", true, false), Part::Str),
            b'\'' => (string_end(bytes, at, b"'", true, false), Part::Str),
            b'`' => (template_end(bytes, at), Part::Template),
            b'/' if bytes.get(at + 1) == Some(&b'/') => (line_end(bytes, at), Part::Comment),
            b'/' if bytes.get(at + 1) == Some(&b'*') => (block_end(bytes, at), Part::Comment),
            b'/' if regex_may_start(&bytes[..at]) => (regex_end(bytes, at), Part::Regex),
            _ => {
                at += 1;
                continue;
            }
        };
        push(&mut parts, code..at, Part::Code);
        push(&mut parts, at..end, part);
        at = end;
        code = end;
    }
    push(&mut parts, code..bytes.len(), Part::Code);
    parts
}

fn line_end(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |n| at + n)
}

fn block_end(bytes: &[u8], at: usize) -> usize {
    bytes[at + 2..]
        .windows(2)
        .position(|w| w == b"*/")
        .map_or(bytes.len(), |n| at + 2 + n + 2)
}

/// The end of a template literal, past the `}` of each substitution, which can
/// hold strings and templates of its own.
fn template_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'`' => return at + 1,
            b'$' if bytes.get(at + 1) == Some(&b'{') => {
                let mut depth = 1;
                at += 2;
                while at < bytes.len() && depth > 0 {
                    match bytes[at] {
                        b'{' => depth += 1,
                        b'}' => depth -= 1,
                        b'`' => {
                            at = template_end(bytes, at);
                            continue;
                        }
                        b'"' | b'\'' => {
                            at = string_end(bytes, at, &bytes[at..=at], true, false);
                            continue;
                        }
                        _ => {}
                    }
                    at += 1;
                }
            }
            _ => at += 1,
        }
    }
    bytes.len()
}

fn regex_may_start(before: &[u8]) -> bool {
    let trimmed = before.trim_ascii_end();
    match trimmed.last() {
        None => true,
        Some(b) if b"(,=:[!&|?{};+-*%<>~^".contains(b) => true,
        Some(_) => trimmed.ends_with(b"return") || trimmed.ends_with(b"typeof"),
    }
}

fn regex_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    let mut class = false;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return at + 1,
            b'\n' => return at,
            _ => {}
        }
        at += 1;
    }
    bytes.len()
}

/// What a line of Markdown holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    FrontMatter,
    /// A line that opens or closes a fence, or the front matter's markers.
    Marker,
    /// A line of a fence's code, by the index of the fence's opening line.
    Fence(usize),
    /// A line that an HTML comment touches.
    Comment,
    Body,
}

/// The kind of each line of a Markdown text, by its lines without their ends.
pub fn markdown(lines: &[&str]) -> Vec<Block> {
    let mut kinds = vec![Block::Body; lines.len()];
    let mut at = 0;
    if lines.first() == Some(&"---")
        && let Some(end) = lines.iter().skip(1).position(|line| *line == "---")
    {
        kinds[0] = Block::Marker;
        for kind in &mut kinds[1..=end] {
            *kind = Block::FrontMatter;
        }
        kinds[end + 1] = Block::Marker;
        at = end + 2;
    }
    // The fence that is open: its opening line, its character, its length,
    // and the column of the content of the list item that holds it.
    let mut fence: Option<(usize, u8, usize, usize)> = None;
    let mut comment = false;
    // The columns of the content of the list items that hold the line, in
    // which a fence's indentation counts from the item's content, as
    // CommonMark reads a block inside a container.
    let mut items: Vec<usize> = Vec::new();
    while at < lines.len() {
        let line = lines[at];
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let run = |c: u8| trimmed.bytes().take_while(|&b| b == c).count();
        // A fence inside a list item ends with its item, at a line that holds
        // text less indented than the item's content.
        if let Some((_, _, _, held)) = fence
            && !line.trim().is_empty()
            && indent < held
        {
            fence = None;
        }
        if fence.is_none() && !line.trim().is_empty() {
            while items.last().is_some_and(|&column| indent < column) {
                items.pop();
            }
            if let Some(width) = item_marker(trimmed) {
                items.push(indent + width);
            }
        }
        let base = items.last().copied().unwrap_or(0);
        if let Some((open, char, length, held)) = fence {
            if indent >= held
                && indent - held < 4
                && run(char) >= length
                && trimmed.trim_start_matches(char as char).trim().is_empty()
            {
                kinds[at] = Block::Marker;
                fence = None;
            } else {
                kinds[at] = Block::Fence(open);
            }
        } else if comment || trimmed.contains("<!--") {
            kinds[at] = Block::Comment;
            let last_open = line.rfind("<!--");
            let last_close = line.rfind("-->");
            comment = match (last_open, last_close) {
                (Some(open), Some(close)) => open > close,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => comment,
            };
        } else if indent >= base
            && indent - base < 4
            && (run(b'~') >= 3
                || (run(b'`') >= 3 && !trimmed.trim_start_matches('`').contains('`')))
        {
            let char = trimmed.as_bytes()[0];
            kinds[at] = Block::Marker;
            fence = Some((at, char, run(char), base));
        }
        at += 1;
    }
    kinds
}

/// The width of the marker of a list item that opens a line after its
/// indentation, with the spaces after it, which set the column of the item's
/// content, or none.
fn item_marker(trimmed: &str) -> Option<usize> {
    let bytes = trimmed.as_bytes();
    let marker = if bytes.first().is_some_and(|b| b"-*+".contains(b)) {
        1
    } else {
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if !(1..10).contains(&digits) || !bytes.get(digits).is_some_and(|b| b".)".contains(b)) {
            return None;
        }
        digits + 1
    };
    let spaces = bytes[marker..].iter().take_while(|&&b| b == b' ').count();
    let spaces = if spaces > 4 { 1 } else { spaces };
    (spaces > 0 && marker + spaces < bytes.len()).then_some(marker + spaces)
}

/// The lowercase first word of the info string of a fence's opening line.
pub fn fence_tag(line: &str) -> String {
    line.trim_start()
        .trim_start_matches(['`', '~'])
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}
