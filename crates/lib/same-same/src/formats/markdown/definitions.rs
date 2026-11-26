//! The link reference definitions of a Markdown text, which pulldown-cmark
//! reads, because comrak consumes each definition into the links that use
//! it and keeps no node for it.
//!
//! pulldown-cmark keeps the first definition of each label, so a second one
//! lies on lines that neither reader reads, and the text then doesn't parse.

use std::ops::Range;

use pulldown_cmark::{Options, Parser};

use crate::formats::markdown::{kind, text::Lines, value};

/// One link reference definition.
pub(super) struct Definition {
    /// The label, with its runs of whitespace read as one space and its
    /// Unicode case fold, as `CommonMark` matches labels and comrak folds
    /// them.
    label: String,
    destination: String,
    title: Option<String>,
    pub(super) span: Range<usize>,
    /// The lines, from 1, that the definition spans.
    pub(super) lines: std::ops::RangeInclusive<usize>,
}

impl Definition {
    /// The value of the definition's token.
    pub(super) fn value(&self) -> Vec<u8> {
        let title = self.title.as_deref().unwrap_or_default();
        value(
            kind::DEFINITION,
            &[
                self.label.as_bytes(),
                self.destination.as_bytes(),
                &[u8::from(self.title.is_some())],
                title.as_bytes(),
            ],
        )
    }
}

// sokf-implements: FMT-2_AC-19
/// The definitions of a text in its order, read as `CommonMark` with the
/// extensions of GitHub, which the reader of the tree reads too, with each
/// span within the lines, which can end a line end before the text.
pub(super) fn read(text: &str, lines: &Lines) -> Vec<Definition> {
    let len = lines.len();
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    let parser = Parser::new_ext(text, options);
    let mut found: Vec<Definition> = parser
        .reference_definitions()
        .iter()
        .map(|(label, definition)| {
            let span = definition.span.start.min(len)..definition.span.end.min(len);
            let last = span.end.saturating_sub(1).max(span.start);
            Definition {
                label: fold(label),
                // sokf-implements: FMT-2_AC-35
                destination: definition.dest.to_string(),
                title: definition.title.as_ref().map(ToString::to_string),
                lines: lines.line_of(span.start)..=lines.line_of(last),
                span,
            }
        })
        .collect();
    found.sort_by_key(|definition| definition.span.start);
    found
}

// sokf-implements: FMT-2_AC-17
/// A label as `CommonMark` matches it: its runs of whitespace read as one
/// space, without the whitespace at its ends, and its Unicode case fold, as
/// comrak normalises a label through the same crate, so that `[ẞ]` and
/// `[SS]` define one label, which a lower case alone reads as `ß` and `ss`.
pub(super) fn fold(label: &str) -> String {
    let collapsed = label.split_whitespace().collect::<Vec<_>>().join(" ");
    caseless::default_case_fold_str(&collapsed)
}

/// The longest label of `CommonMark`, in characters, inside its brackets.
const LABEL: usize = 999;

// sokf-implements: FMT-2_AC-32
/// The offset of the first character in the brackets of what can be a link
/// label, in a text that can hold a definition, that `CommonMark` reads as a
/// character of the label and the parsers as its whitespace: a vertical tab,
/// a form feed, or whitespace of Unicode other than a space, a tab and a
/// line end. comrak matches a link with a definition by labels whose runs of
/// Unicode's whitespace read as one space, and pulldown-cmark reads a
/// vertical tab or a form feed so, where `CommonMark` collapses only spaces,
/// tabs and line ends, so `[x][a b]` would read as the link of `[a b]: /u`.
/// Every run from a `[` to the next `]`, or to the next `[`, that no
/// backslash escapes counts, to the `LABEL` characters of the longest label,
/// which holds every label, and each character is read once.
pub(super) fn label_with_other_space(text: &str) -> Option<usize> {
    if !text.contains("]:") {
        return None;
    }
    let other = |c: char| c.is_whitespace() && !matches!(c, ' ' | '\t' | '\n' | '\r');
    // The characters of the run that is open, if one is.
    let mut run: Option<usize> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            // A backslash escapes the punctuation after it, a bracket among
            // it, which the run then holds.
            '\\' if chars
                .peek()
                .is_some_and(|&(_, next)| next.is_ascii_punctuation()) =>
            {
                chars.next();
                run = run.map(|count| count + 2);
            }
            '[' => run = Some(0),
            ']' => run = None,
            c if run.is_some() && other(c) => return Some(at),
            _ => run = run.map(|count| count + 1),
        }
        if run.is_some_and(|count| count > LABEL) {
            run = None;
        }
    }
    None
}
