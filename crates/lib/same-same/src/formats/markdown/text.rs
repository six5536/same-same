//! The lines of a Markdown text, the spans of comrak's nodes in bytes, the
//! check that every line that holds text is read, and the runs of text.

use std::ops::Range;

use comrak::nodes::{AstNode, NodeValue, Sourcepos};

use crate::{
    formats::markdown::{definitions::Definition, kind, value},
    reader::ParseFailure,
    stream::Stream,
};

/// The offset at which each line of a text starts, with the line ends that
/// comrak reads: a line feed, a carriage return, or both.
pub(super) struct Lines {
    starts: Vec<usize>,
    /// The offset of the end of each line's text, before its line end.
    ends: Vec<usize>,
    len: usize,
    text: String,
}

impl Lines {
    pub(super) fn new(text: &str) -> Lines {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut ends = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            match bytes[at] {
                b'\n' => {
                    ends.push(at);
                    starts.push(at + 1);
                }
                b'\r' => {
                    ends.push(at);
                    if bytes.get(at + 1) == Some(&b'\n') {
                        at += 1;
                    }
                    starts.push(at + 1);
                }
                _ => {}
            }
            at += 1;
        }
        ends.push(bytes.len());
        Lines {
            starts,
            ends,
            len: bytes.len(),
            text: text.to_owned(),
        }
    }

    /// The length of the text in bytes.
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The offset of a line, from 1, and a column, from 1, in bytes, within
    /// the text.
    fn offset(&self, line: usize, column: usize) -> usize {
        let Some(start) = line.checked_sub(1).and_then(|line| self.starts.get(line)) else {
            return self.len;
        };
        (start + column.saturating_sub(1)).min(self.len)
    }

    /// The span in bytes of a node's position, whose end column is the last
    /// byte of the node.
    pub(super) fn span(&self, position: Sourcepos) -> Range<usize> {
        let start = self.offset(position.start.line, position.start.column);
        let end = if position.end.line == 0 {
            start
        } else {
            (self.offset(position.end.line, position.end.column) + 1).min(self.len)
        };
        start..end.max(start)
    }

    /// The line, from 1, that holds an offset.
    pub(super) fn line_of(&self, offset: usize) -> usize {
        self.starts.partition_point(|start| *start <= offset).max(1)
    }

    /// The offset of the start of a line, from 1.
    pub(super) fn line_start(&self, line: usize) -> Option<usize> {
        line.checked_sub(1)
            .and_then(|line| self.starts.get(line))
            .copied()
    }

    /// The end of the text of the line that holds an offset, before its line
    /// end.
    pub(super) fn line_end(&self, offset: usize) -> usize {
        self.ends[self.line_of(offset) - 1]
    }

    /// One past the first byte of the line after the one that holds an
    /// offset, or the end of the text.
    pub(super) fn next_line_start(&self, offset: usize) -> usize {
        let line = self.line_of(offset);
        self.starts
            .get(line)
            .map_or(self.len, |start| (start + 1).min(self.len))
    }

    /// The text of a line, from 1, without its line end.
    pub(super) fn text(&self, line: usize) -> &str {
        let start = self.starts[line - 1];
        &self.text[start..self.ends[line - 1].max(start)]
    }

    fn count(&self) -> usize {
        self.starts.len()
    }

    // sokf-implements: FMT-2_AC-29
    /// Fails where a line that holds text lies in no block that comrak reads
    /// and in no definition that pulldown-cmark reads, because comrak then
    /// consumed a link reference definition that pulldown-cmark didn't find,
    /// whose text would otherwise read as nothing, and where a line lies in
    /// both, because comrak then read as text a definition that
    /// pulldown-cmark found, whose text would otherwise count twice, so that
    /// it could read as the same as that definition before a paragraph of
    /// its text.
    pub(super) fn check_covered<'a>(
        &self,
        root: &'a AstNode<'a>,
        definitions: &[Definition],
    ) -> Result<(), ParseFailure> {
        let mut read = vec![false; self.count() + 1];
        mark_read(root, &mut read);
        let blocks = read.clone();
        for definition in definitions {
            for line in definition.lines.clone() {
                if blocks.get(line) == Some(&true) {
                    return Err(ParseFailure {
                        line: u32::try_from(line).unwrap_or(u32::MAX),
                        message: "a line that one reader of Markdown reads as a link reference definition and the other as a block".to_owned(),
                    });
                }
                if let Some(slot) = read.get_mut(line) {
                    *slot = true;
                }
            }
        }
        for (line, read) in read.iter().enumerate().skip(1) {
            if !read && !markers_only(self.text(line)) {
                return Err(ParseFailure {
                    line: u32::try_from(line).unwrap_or(u32::MAX),
                    message: "a line that neither reader of Markdown reads".to_owned(),
                });
            }
        }
        Ok(())
    }

    // sokf-implements: FMT-2_AC-34
    /// Fails where a vertical tab or a form feed stands outside a code block
    /// and an HTML block, because comrak, as cmark does, reads both as
    /// spaces around a link's destination and title and at the end of a
    /// table's row, where `CommonMark` reads them as characters, so a text
    /// with one would read as the same as the text without it.
    pub(super) fn check_controls<'a>(&self, root: &'a AstNode<'a>) -> Result<(), ParseFailure> {
        let Some(first) = self.text.find(['\u{b}', '\u{c}']) else {
            return Ok(());
        };
        let mut code = vec![false; self.count() + 1];
        for node in root.descendants() {
            let data = node.data();
            if matches!(
                data.value,
                NodeValue::CodeBlock(_) | NodeValue::HtmlBlock(_)
            ) {
                for line in data.sourcepos.start.line..=data.sourcepos.end.line {
                    if let Some(slot) = code.get_mut(line) {
                        *slot = true;
                    }
                }
            }
        }
        for (at, _) in self.text[first..].match_indices(['\u{b}', '\u{c}']) {
            let line = self.line_of(first + at);
            if !code.get(line).copied().unwrap_or(false) {
                return Err(ParseFailure {
                    line: u32::try_from(line).unwrap_or(u32::MAX),
                    message: "a vertical tab or a form feed stands outside code".to_owned(),
                });
            }
        }
        Ok(())
    }
}

/// Marks the lines of each block that holds text. The first line of an item
/// or a footnote definition that holds no block passes only where it holds
/// its markers alone, so that a definition on it that only comrak consumed
/// still counts.
fn mark_read<'a>(node: &'a AstNode<'a>, read: &mut [bool]) {
    let data = node.data();
    let position = data.sourcepos;
    let leaf = matches!(
        data.value,
        NodeValue::Paragraph
            | NodeValue::Heading(_)
            | NodeValue::CodeBlock(_)
            | NodeValue::HtmlBlock(_)
            | NodeValue::ThematicBreak(_)
            | NodeValue::Table(_)
    );
    drop(data);
    if leaf {
        for line in position.start.line..=position.end.line {
            if let Some(slot) = read.get_mut(line) {
                *slot = true;
            }
        }
        return;
    }
    for child in node.children() {
        mark_read(child, read);
    }
}

/// The whitespace that indents a line and follows a marker in `CommonMark`:
/// spaces and tabs. Any other whitespace of Unicode is text.
const SPACE: [char; 2] = [' ', '\t'];

/// Whether a line holds only the markers of block quotes, list items and
/// footnote definitions, with the box of an empty task.
fn markers_only(line: &str) -> bool {
    matches!(markers(line), "" | "[ ]" | "[x]" | "[X]")
}

/// The rest of a line after the markers of block quotes and list items that
/// open it.
fn markers(line: &str) -> &str {
    let mut rest = line.trim_start_matches(SPACE);
    loop {
        if let Some(label) = rest.strip_prefix("[^")
            && let Some(end) = label.find("]:")
            && !label[..end].contains(char::is_whitespace)
        {
            rest = label[end + 2..].trim_start_matches(SPACE);
            continue;
        }
        if let Some(after) = rest.strip_prefix('>') {
            rest = after.trim_start_matches(SPACE);
            continue;
        }
        let bytes = rest.as_bytes();
        let spaced = |at: usize| bytes.get(at).is_none_or(|b| *b == b' ' || *b == b'\t');
        if bytes.first().is_some_and(|b| b"-*+".contains(b)) && spaced(1) {
            rest = rest[1..].trim_start_matches(SPACE);
            continue;
        }
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if (1..10).contains(&digits)
            && bytes.get(digits).is_some_and(|b| b".)".contains(b))
            && spaced(digits + 1)
        {
            rest = rest[digits + 1..].trim_start_matches(SPACE);
            continue;
        }
        break;
    }
    rest
}

/// A run of text and soft breaks, written as one token with each run of
/// spaces, tabs and line ends read as one space.
#[derive(Default)]
pub(super) struct Run {
    text: String,
    span: Option<Range<usize>>,
}

impl Run {
    pub(super) fn push(&mut self, text: &str, span: &Range<usize>) {
        self.text.push_str(text);
        self.span = Some(match self.span.take() {
            Some(whole) => whole.start.min(span.start)..whole.end.max(span.end),
            None => span.clone(),
        });
    }

    /// Writes the run, if it holds anything, and starts a new one.
    pub(super) fn flush(&mut self, stream: &mut Stream) {
        let Some(span) = self.span.take() else {
            return;
        };
        let text = collapse(&std::mem::take(&mut self.text));
        if !text.is_empty() {
            stream.leaf(&value(kind::TEXT, &[text.as_bytes()]), span);
        }
    }
}

/// A text with each run of spaces, tabs and line ends read as one space,
/// kept at its ends, because a space between a word and an inline, as in
/// `a *b*` against `a*b*`, is meaning. Other whitespace, such as a no-break
/// space, is text.
pub(super) fn collapse(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            if !space {
                collapsed.push(' ');
            }
            space = true;
        } else {
            collapsed.push(c);
            space = false;
        }
    }
    collapsed
}
