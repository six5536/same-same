//! The fences of Markdown that the reader reads in the format of their tag,
//! and the splice of another reader's stream into the stream of Markdown.

use std::ops::Range;

use comrak::nodes::NodeCodeBlock;

use crate::{
    Format,
    formats::markdown::{kind, text::Lines, value},
    reader::{FenceFormats, FormatSet},
    stream::Stream,
};

/// How deep in fences of Markdown the reader reads a fence of Markdown.
const DEPTH: u8 = 4;

// sokf-implements: FMT-7_AC-7
// sokf:begin fence-format
/// The format of a fence's tag, the first word of its info string, where
/// the caller reads fences in it, and for Markdown within a depth of 4
/// fences.
pub(crate) fn fence_format(tag: &str, fences: FenceFormats) -> Option<Format> {
    let format = match tag {
        "json" | "jsonc" => Format::Jsonc,
        "toml" => Format::Toml,
        "yaml" | "yml" => Format::Yaml,
        "markdown" | "md" => Format::Markdown,
        "js" | "javascript" | "mjs" | "cjs" => Format::JavaScript,
        "jsx" => Format::Jsx,
        "ts" | "typescript" | "mts" | "cts" => Format::TypeScript,
        "tsx" => Format::Tsx,
        _ => return None,
    };
    let deep = format == Format::Markdown && fences.depth >= DEPTH;
    (fences.formats.contains(format) && !deep).then_some(format)
}
// sokf:end fence-format

/// The formats in which the reader reads some fence, of those of `fences`.
pub(super) fn formats(fences: FenceFormats) -> impl Iterator<Item = Format> {
    let read: FormatSet = [
        Format::Jsonc,
        Format::Toml,
        Format::Yaml,
        Format::Markdown,
        Format::JavaScript,
        Format::Jsx,
        Format::TypeScript,
        Format::Tsx,
    ]
    .into_iter()
    .filter(|format| fences.formats.contains(*format))
    .collect();
    read.iter()
}

// sokf-implements: FMT-7_AC-1
// sokf-implements: FMT-7_AC-2
// sokf-implements: FMT-7_AC-3
// sokf-implements: FMT-7_AC-4
// sokf-implements: FMT-7_AC-5
// sokf-implements: FMT-7_AC-6
// sokf-implements: design-formats#PARSE-1_AC-1
/// Writes a fence whose tag names a format that the caller reads fences in,
/// and whose code parses in it, as its info string and the stream of its
/// code, and gives whether it did. The code goes to the reader as `CommonMark`
/// gives it, as a fragment.
pub(super) fn read_fence(
    stream: &mut Stream,
    code: &NodeCodeBlock,
    lines: &Lines,
    fences: FenceFormats,
    span: &Range<usize>,
) -> bool {
    if !code.fenced {
        return false;
    }
    let tag = code.info.split_whitespace().next().unwrap_or_default();
    let Some(format) = fence_format(tag, fences) else {
        return false;
    };
    let inner = FenceFormats {
        formats: fences.formats,
        depth: fences.depth + u8::from(format == Format::Markdown),
    };
    let Some(Ok(code_stream)) = read_code(format, &code.literal, inner) else {
        return false;
    };
    let map = CodeMap::new(&code.literal, lines, span);
    stream.open(
        &value(
            kind::FENCE,
            &[code.info.as_bytes(), format.tag().as_bytes()],
        ),
        span.clone(),
    );
    splice(stream, code_stream, |offset| map.offset(offset));
    stream.close(span.end..span.end);
    true
}

/// The stack of the thread that reads a fence's code, which holds the
/// deepest reading of any reader within its limits, whatever the depth of
/// the Markdown that holds the fence: the system reserves it and fills it
/// only as deep as the reading goes.
const STACK: usize = 64 << 20;

/// The stream of a fence's code in its format, read as a fragment on a
/// thread of its own, or none where the build has no reader of the format
/// or no thread runs.
fn read_code(
    format: Format,
    code: &str,
    fences: FenceFormats,
) -> Option<Result<Stream, crate::reader::ParseFailure>> {
    let reader = if format == Format::Markdown {
        None
    } else {
        Some(crate::reader::reader(format)?)
    };
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("same-same-fence".to_owned())
            .stack_size(STACK)
            .spawn_scoped(scope, move || match reader {
                Some(reader) => reader.read(code, true, fences),
                None => crate::formats::markdown::read(code, true, fences),
            })
            .ok()?
            .join()
            .ok()
    })
}

/// Appends another reader's stream to a stream, with its groups, its
/// comments, its marks and its references kept with their tokens, and each span moved by
/// `map` from an offset of the other text to one of this text. A comment at
/// the end of the other text anchors to the token that follows the splice.
pub(super) fn splice(stream: &mut Stream, inner: Stream, map: impl Fn(usize) -> usize) {
    let base = stream.tokens.len();
    let count = inner.tokens.len();
    let span = |range: Range<usize>| {
        let start = map(range.start);
        start..map(range.end).max(start)
    };
    for mut token in inner.tokens {
        token.span = span(token.span);
        stream.tokens.push(token);
    }
    for mut group in inner.groups {
        group.children = group
            .children
            .into_iter()
            .map(|child| child.start + base..child.end + base)
            .collect();
        group.span = span(group.span);
        stream.groups.push(group);
    }
    for mut comment in inner.comments {
        comment.anchor = comment.anchor.min(count) + base;
        comment.span = span(comment.span);
        stream.comments.push(comment);
    }
    for mut mark in inner.marks {
        mark.token = mark.token.min(count) + base;
        stream.marks.push(mark);
    }
    for mut reference in inner.references {
        reference.from = span(reference.from);
        reference.to = span(reference.to);
        stream.references.push(reference);
    }
}

/// The map from an offset of a fence's code, as `CommonMark` gives it, to one
/// of the Markdown text: each line of the code is the end of a line of the
/// fence, after the markers of its containers and its indentation.
struct CodeMap {
    /// The offset of each line of the code in the code.
    code_starts: Vec<usize>,
    /// The offset in the text at which each line of the code starts.
    text_starts: Vec<usize>,
    /// The end of each line of the text that holds a line of the code.
    text_ends: Vec<usize>,
    end: usize,
}

impl CodeMap {
    fn new(code: &str, lines: &Lines, span: &Range<usize>) -> CodeMap {
        let first = lines.line_of(span.start) + 1;
        let mut map = CodeMap {
            code_starts: Vec::new(),
            text_starts: Vec::new(),
            text_ends: Vec::new(),
            end: span.end,
        };
        let mut at = 0;
        for (index, line) in code.split_inclusive('\n').enumerate() {
            let code_line = line.strip_suffix('\n').unwrap_or(line);
            let (start, end) = match lines.line_start(first + index) {
                Some(start) if start < span.end => {
                    let end = lines.line_end(start).min(span.end);
                    let lead = (end - start).saturating_sub(code_line.len());
                    (start + lead, end)
                }
                _ => (span.end, span.end),
            };
            map.code_starts.push(at);
            map.text_starts.push(start);
            map.text_ends.push(end);
            at += line.len();
        }
        map
    }

    fn offset(&self, offset: usize) -> usize {
        let line = self.code_starts.partition_point(|start| *start <= offset);
        let Some(index) = line.checked_sub(1) else {
            return self.text_starts.first().copied().unwrap_or(self.end);
        };
        let column = offset - self.code_starts[index];
        (self.text_starts[index] + column)
            .min(self.text_ends[index])
            .min(self.end)
    }
}
