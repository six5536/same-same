//! The comments of a YAML text, found outside the content of its scalars,
//! with their anchors, and the map from saphyr's characters to bytes.

use std::ops::Range;

use crate::stream::{Kind, Token};

// sokf-implements: FMT-5_AC-11
/// The byte offset of each character index of a text, which saphyr's
/// markers count.
pub(super) struct Offsets {
    /// The offset of each character, and the text's length after them; none
    /// for a text of ASCII, whose indexes are its offsets.
    table: Option<Vec<usize>>,
    len: usize,
}

impl Offsets {
    pub(super) fn new(text: &str) -> Offsets {
        let table = (!text.is_ascii()).then(|| {
            text.char_indices()
                .map(|(at, _)| at)
                .chain(std::iter::once(text.len()))
                .collect()
        });
        Offsets {
            table,
            len: text.len(),
        }
    }

    /// The byte offset of a character index, or the text's end past it.
    pub(super) fn byte(&self, index: usize) -> usize {
        match &self.table {
            None => index.min(self.len),
            Some(table) => table.get(index).copied().unwrap_or(self.len),
        }
    }
}

/// Where the content of a scalar starts in its span, which saphyr starts at
/// its first property: after each anchor, tag, whitespace and comment.
pub(super) fn content_start(text: &str, span: Range<usize>) -> usize {
    let bytes = text.as_bytes();
    let mut at = span.start;
    while at < span.end {
        match bytes[at] {
            b' ' | b'\t' | b'\n' | b'\r' => at += 1,
            b'#' => at = line_end(bytes, at),
            b'&' | b'!' => {
                while at < span.end && !matches!(bytes[at], b' ' | b'\t' | b'\n' | b'\r') {
                    at += 1;
                }
            }
            _ => break,
        }
    }
    at.min(span.end)
}

/// The end of a quoted scalar that starts at `content`: after its closing
/// quote, which saphyr's span passes to the end of the line, comments and
/// all. A single quote doubles itself inside, and a backslash escapes the
/// next character inside double quotes.
pub(super) fn quoted_end(text: &str, content: usize, end: usize) -> usize {
    let bytes = text.as_bytes();
    let Some(&quote) = bytes.get(content) else {
        return end;
    };
    let mut at = content + 1;
    while at < end {
        match bytes[at] {
            b'\\' if quote == b'"' => at += 2,
            b'\'' if quote == b'\'' && bytes.get(at + 1) == Some(&b'\'') => at += 2,
            byte if byte == quote => return at + 1,
            _ => at += 1,
        }
    }
    end
}

/// The part of a scalar's span that only its content holds: from its
/// content's start, or for a block scalar from the line after its header,
/// to its end.
pub(super) fn mask(text: &str, content: usize, end: usize, block: bool) -> Range<usize> {
    if !block {
        return content..end;
    }
    let after = line_end(text.as_bytes(), content) + 1;
    after.min(end)..end
}

/// A comment: its text after the `#`, and its span from the `#` to the end
/// of its line.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Found<'t> {
    pub text: &'t str,
    pub span: Range<usize>,
}

// sokf-implements: FMT-5_AC-8
/// The comments of a text: each `#` at a line's start or after a space or
/// a tab, outside every mask, up to the end of its line. `masks` are sorted
/// and don't overlap.
pub(super) fn find<'t>(text: &'t str, masks: &[Range<usize>]) -> Vec<Found<'t>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = bytes[at..].iter().position(|b| *b == b'#') {
        let hash = at + offset;
        let starts = hash == 0 || matches!(bytes[hash - 1], b' ' | b'\t' | b'\n' | b'\r');
        if starts && !masked(masks, hash) {
            let end = line_end(bytes, hash);
            found.push(Found {
                text: &text[hash + 1..end],
                span: hash..end,
            });
            at = end;
        } else {
            at = hash + 1;
        }
    }
    found
}

/// Whether an offset lies in one of the sorted masks that don't overlap.
pub(super) fn masked(masks: &[Range<usize>], at: usize) -> bool {
    let index = masks.partition_point(|mask| mask.end <= at);
    masks.get(index).is_some_and(|mask| mask.contains(&at))
}

/// The end of the line at `at`: its line feed or carriage return, both of
/// which YAML reads as a line break.
fn line_end(bytes: &[u8], at: usize) -> usize {
    bytes[at.min(bytes.len())..]
        .iter()
        .position(|b| matches!(b, b'\n' | b'\r'))
        .map_or(bytes.len(), |end| at + end)
}

/// The anchors of comments in a stream's tokens.
pub(super) struct Anchors {
    /// The leaves and the closing brackets with a span, by their end and
    /// their index.
    ends: Vec<(usize, usize)>,
    /// Each start of a token, with the innermost token that starts there:
    /// the last of them.
    starts: Vec<(usize, usize)>,
    count: usize,
}

/// Where a comment stands: its anchor's index, and whether it trails the
/// token of its anchor, after it, or leads it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Anchor {
    pub token: usize,
    pub trails: bool,
}

impl Anchors {
    pub(super) fn new(tokens: &[Token]) -> Anchors {
        let mut ends: Vec<(usize, usize)> = tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| token.kind != Kind::Open && !token.span.is_empty())
            .map(|(index, token)| (token.span.end, index))
            .collect();
        ends.sort_unstable();
        let mut starts: Vec<(usize, usize)> = tokens
            .iter()
            .enumerate()
            .map(|(index, token)| (token.span.start, index))
            .collect();
        starts.sort_unstable();
        // Of the tokens that start at one offset, the last is the innermost.
        starts.reverse();
        starts.dedup_by_key(|(start, _)| *start);
        starts.reverse();
        Anchors {
            ends,
            starts,
            count: tokens.len(),
        }
    }

    // sokf-implements: FMT-1_AC-5
    /// The anchor of a comment: the token that ends last on its line before
    /// it, which the comment trails, else the innermost token of those that
    /// start first after it, else the end of the tokens, which it leads.
    pub(super) fn of(&self, text: &str, comment: &Range<usize>) -> Anchor {
        let before = self.ends.partition_point(|(end, _)| *end <= comment.start);
        if let Some((end, index)) = before.checked_sub(1).map(|at| self.ends[at]) {
            let between = &text.as_bytes()[end.saturating_sub(1)..comment.start];
            if !between.iter().any(|b| matches!(b, b'\n' | b'\r')) {
                return Anchor {
                    token: index,
                    trails: true,
                };
            }
        }
        let after = self
            .starts
            .partition_point(|(start, _)| *start < comment.end);
        let token = self
            .starts
            .get(after)
            .map_or(self.count, |(_, index)| *index);
        Anchor {
            token,
            trails: false,
        }
    }
}

#[cfg(test)]
mod tests;
