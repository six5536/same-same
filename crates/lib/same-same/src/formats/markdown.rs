//! The reader of Markdown, which reads a text through comrak into a stream
//! of tokens over its tree of blocks and inlines, with its front matter read
//! as YAML, the code of each fence read in the format of its tag, and its
//! link reference definitions read by pulldown-cmark, because comrak keeps no
//! node for them.
//!
//! The walk writes each node by its meaning and skips the fields of
//! comrak's nodes that only spell or lay it out: the bullet character and
//! the delimiter of a list, the character and the length of a fence, whether
//! a heading is setext, and the number of backticks of a code span.

mod definitions;
mod fences;
mod text;

use std::{borrow::Cow, ops::Range};

use comrak::{
    Arena, Options,
    arena_tree::NodeEdge,
    nodes::{AstNode, ListType, NodeValue, TableAlignment},
    parse_document,
};

use crate::{
    Format, Rules,
    formats::markdown::text::{Lines, Run},
    reader::{FenceFormats, ParseFailure, Reader},
    stream::Stream,
};

/// The version of the rules of Markdown, which rises with any change of an
/// answer or a fingerprint of Markdown.
const VERSION: u16 = 3;

/// The first byte of the value of each kind of token, so that no two kinds
/// share a value.
mod kind {
    pub const QUOTE: u8 = b'q';
    pub const LIST: u8 = b'l';
    pub const ITEM: u8 = b'i';
    pub const TASK: u8 = b't';
    pub const PARAGRAPH: u8 = b'p';
    pub const HEADING: u8 = b'h';
    pub const BREAK: u8 = b'-';
    pub const CODE: u8 = b'C';
    pub const FENCE: u8 = b'F';
    pub const HTML: u8 = b'H';
    pub const FOOTNOTE: u8 = b'f';
    pub const TABLE: u8 = b'T';
    pub const ROW: u8 = b'r';
    pub const CELL: u8 = b'c';
    pub const BEYOND: u8 = b'+';
    pub const TEXT: u8 = b'x';
    pub const HARD_BREAK: u8 = b'B';
    pub const CODE_SPAN: u8 = b'k';
    pub const INLINE_HTML: u8 = b'<';
    pub const EMPHASIS: u8 = b'e';
    pub const STRONG: u8 = b's';
    pub const STRIKETHROUGH: u8 = b'~';
    pub const LINK: u8 = b'L';
    pub const IMAGE: u8 = b'I';
    pub const NOTE: u8 = b'n';
    pub const FRONT_MATTER: u8 = b'M';
    pub const FRONT_MATTER_TEXT: u8 = b'm';
    pub const DEFINITION: u8 = b'D';
    pub const OTHER: u8 = b'?';
}

struct Markdown;

static READER: Markdown = Markdown;

/// The reader of the format.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the registry takes the reader of each format's module, or none"
)]
pub(crate) fn reader() -> Option<&'static dyn Reader> {
    Some(&READER)
}

impl Reader for Markdown {
    // sokf-implements: CMP-14_AC-2
    fn rules(&self, fences: FenceFormats) -> Rules {
        let mut rules = Rules::new(Format::Markdown, VERSION).with_front_matter(&yaml_rules());
        for format in fences::formats(fences) {
            let fence = if format == Format::Markdown {
                Rules::new(Format::Markdown, VERSION)
            } else {
                match crate::reader::reader(format) {
                    Some(reader) => reader.rules(FenceFormats::default()),
                    None => continue,
                }
            };
            rules = rules.with_fence(&fence);
        }
        rules
    }

    fn read(
        &self,
        text: &str,
        fragment: bool,
        fences: FenceFormats,
    ) -> Result<Stream, ParseFailure> {
        read(text, fragment, fences)
    }

    // sokf-implements: FMT-2_AC-31
    /// A list reads its tightness from the blank lines between its items and
    /// inside them, and its kind and its start from its items' markers.
    fn joins(&self, open: &[u8]) -> bool {
        open.first() == Some(&kind::LIST)
    }
}

/// The reader of YAML, which the feature `markdown` always compiles.
fn yaml() -> &'static dyn Reader {
    crate::reader::reader(Format::Yaml).expect("the feature `markdown` turns on `yaml`")
}

/// The rules of front matter.
fn yaml_rules() -> Rules {
    yaml().rules(FenceFormats::default())
}

// sokf-implements: FMT-8_AC-1
/// The options of comrak: `CommonMark` with the extensions of GitHub for
/// tables, strikethrough, task lists, autolinks and footnotes, and with each
/// footnote definition left where it stands, so that one that no reference
/// uses still counts.
fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options.extension.footnotes = true;
    // sokf-implements: FMT-2_AC-28
    options.parse.leave_footnote_definitions = true;
    options
}

// sokf-implements: FMT-2_AC-1
// sokf-implements: FMT-2_AC-9
/// The stream of a text, or why it doesn't parse. comrak's tree holds no
/// blank line, no indentation and no marker of a lazy line, so none of them
/// reaches the stream.
pub(crate) fn read(
    text: &str,
    fragment: bool,
    fences: FenceFormats,
) -> Result<Stream, ParseFailure> {
    let mut stream = Stream::new();
    // sokf-implements: FMT-2_AC-23
    let front = if fragment { None } else { front_matter(text) };
    let body = match &front {
        Some(front) => {
            front_matter_tokens(&mut stream, text, front);
            blank(text, &front.whole)
        }
        None => text.to_owned(),
    };
    let lines = Lines::new(&body);
    // sokf-implements: FMT-2_AC-33
    // comrak drops a U+FEFF that starts the text it parses as a byte order
    // mark, which the rules for bytes already dropped, so the text that
    // `CommonMark` reads as starting with that character doesn't parse.
    if body.starts_with('\u{feff}') {
        return Err(ParseFailure {
            line: 1,
            message: "the text starts with U+FEFF, which comrak drops as a byte order mark"
                .to_owned(),
        });
    }
    if let Some(at) = definitions::label_with_other_space(&body) {
        return Err(ParseFailure {
            line: u32::try_from(lines.line_of(at)).unwrap_or(u32::MAX),
            message:
                "a link label holds whitespace that the parsers read otherwise than CommonMark"
                    .to_owned(),
        });
    }
    let parsed = line_ended(&body);
    let arena = Arena::new();
    let root = parse_document(&arena, &parsed, &options());
    // The nesting is checked before pulldown-cmark parses, so that a text
    // that comrak caps never reaches it.
    check_nesting(root)?;
    let definitions = definitions::read(&parsed, &lines);
    lines.check_covered(root, &definitions)?;
    lines.check_controls(root)?;
    // sokf-implements: FMT-2_AC-17
    // sokf-implements: FMT-2_AC-18
    // sokf-implements: FMT-2_AC-21
    // The definitions come before the blocks, because a link that a changed
    // definition resolves lies anywhere in the text, so that the first place
    // of such a change is the definition.
    for definition in &definitions {
        stream.leaf(&definition.value(), definition.span.clone());
    }
    let mut walk = Walk {
        text: &body,
        lines: &lines,
        fences,
        stream,
    };
    for child in root.children() {
        walk.block(child);
    }
    Ok(walk.stream)
}

/// How deep blocks may nest in each other: below 100, the depth at which
/// comrak stops opening containers and reads the deeper lines as the text
/// of the last one, which would read two texts that differ below it as the
/// same.
const BLOCKS: usize = 90;

/// How deep the reader reads nodes nested in each other, blocks and inlines
/// together, so that the recursion of the walk, through
/// the 4 fences of Markdown that one text can nest, stays within a thread's
/// stack of 2 MiB.
const NESTING: usize = 128;

// sokf-implements: FMT-2_AC-30
/// Fails where blocks nest deeper than `BLOCKS`, or nodes deeper than
/// `NESTING`, which comrak builds without recursion and the walk and
/// pulldown-cmark read with it.
fn check_nesting<'a>(root: &'a AstNode<'a>) -> Result<(), ParseFailure> {
    let mut depth: usize = 0;
    for edge in root.traverse() {
        match edge {
            NodeEdge::Start(node) => {
                depth += 1;
                let data = node.data();
                let block = data.value.block();
                if depth > NESTING || (block && depth > BLOCKS) {
                    let line = data.sourcepos.start.line;
                    return Err(ParseFailure {
                        line: u32::try_from(line).unwrap_or(u32::MAX),
                        message: format!(
                            "blocks nested deeper than {BLOCKS}, or blocks and inlines deeper than {NESTING}"
                        ),
                    });
                }
            }
            NodeEdge::End(_) => depth = depth.saturating_sub(1),
        }
    }
    Ok(())
}

/// Where a text's front matter lies: the whole block with its two lines of
/// `---`, and the YAML between them.
struct FrontMatter {
    whole: Range<usize>,
    yaml: Range<usize>,
}

/// The front matter of a whole text: a first line of `---`, and the lines up
/// to the next line of `---`, each ended by a line feed or a carriage
/// return, as comrak ends a line.
fn front_matter(text: &str) -> Option<FrontMatter> {
    let lines = text_lines(text);
    let (first, start) = lines.first()?;
    if *first != "---" {
        return None;
    }
    for (line, end) in &lines[1..] {
        if *line == "---" {
            let line_start = end - line.len() - ending(text, *end);
            return Some(FrontMatter {
                whole: 0..*end,
                yaml: *start..line_start.max(*start),
            });
        }
    }
    None
}

/// Each line of a text without its line end, with the offset after its line
/// end.
fn text_lines(text: &str) -> Vec<(&str, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if matches!(bytes[at], b'\n' | b'\r') {
            let mut end = at + 1;
            if bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n') {
                end += 1;
            }
            lines.push((&text[start..at], end));
            start = end;
            at = end;
        } else {
            at += 1;
        }
    }
    if start < bytes.len() {
        lines.push((&text[start..], bytes.len()));
    }
    lines
}

/// The length of the line end that ends before `end`.
fn ending(text: &str, end: usize) -> usize {
    let bytes = text.as_bytes();
    match (
        end.checked_sub(2).map(|at| &bytes[at..end]),
        end.checked_sub(1).map(|at| bytes[at]),
    ) {
        (Some(b"\r\n"), _) => 2,
        (_, Some(b'\n' | b'\r')) => 1,
        _ => 0,
    }
}

// sokf-implements: FMT-2_AC-22
// sokf-implements: FMT-2_AC-24
/// Writes the front matter as the stream of its YAML, with the YAML's
/// groups, comments and marks, or as its text where it doesn't parse.
fn front_matter_tokens(stream: &mut Stream, text: &str, front: &FrontMatter) {
    let yaml_text = &text[front.yaml.clone()];
    if let Ok(inner) = yaml().read(yaml_text, false, FenceFormats::default()) {
        stream.open(&[kind::FRONT_MATTER], front.whole.clone());
        let shift = front.yaml.start;
        fences::splice(stream, inner, |offset| shift + offset);
        stream.close(front.whole.end..front.whole.end);
    } else {
        stream.leaf(
            &value(kind::FRONT_MATTER_TEXT, &[yaml_text.as_bytes()]),
            front.whole.clone(),
        );
    }
}

/// The text with a range written as spaces, its line ends kept, so that
/// every other byte keeps its offset and its line.
fn blank(text: &str, range: &Range<usize>) -> String {
    let mut body = String::with_capacity(text.len());
    body.extend(text[..range.end].bytes().map(|byte| match byte {
        b'\n' | b'\r' => char::from(byte),
        _ => ' ',
    }));
    body.push_str(&text[range.end..]);
    body
}

// sokf-implements: FMT-2_AC-9
/// The text that the parsers read: the body with a line feed after its last
/// line where it ends without a line end, which gives `CommonMark` the same
/// lines, because comrak 1.2 reads a link reference definition whose
/// destination in angle brackets ends the text as a paragraph, while
/// pulldown-cmark reads it as a definition. Every span stays within the
/// body, because the lines of the body, not those of this text, map each
/// node to its bytes.
fn line_ended(body: &str) -> Cow<'_, str> {
    if body.is_empty() || body.ends_with(['\n', '\r']) {
        body.into()
    } else {
        format!("{body}\n").into()
    }
}

/// The text of a code block or an HTML block with a line end after its last
/// line, which a block at the end of a text without one lacks, as `CommonMark`
/// renders each line of such a block with its line end.
fn ended(literal: &str) -> Cow<'_, str> {
    if literal.is_empty() || literal.ends_with('\n') {
        literal.into()
    } else {
        format!("{literal}\n").into()
    }
}

/// The value of a token: its kind, then each field with its length, so that
/// no two lists of fields share a value.
fn value(kind: u8, fields: &[&[u8]]) -> Vec<u8> {
    let mut value = vec![kind];
    for field in fields {
        let length = u32::try_from(field.len()).unwrap_or(u32::MAX);
        value.extend_from_slice(&length.to_le_bytes());
        value.extend_from_slice(field);
    }
    value
}

/// The walk of comrak's tree into the stream.
struct Walk<'t> {
    text: &'t str,
    lines: &'t Lines,
    fences: FenceFormats,
    stream: Stream,
}

impl Walk<'_> {
    /// The span of a node in the text.
    fn span<'a>(&self, node: &'a AstNode<'a>) -> Range<usize> {
        self.lines.span(node.data().sourcepos)
    }

    fn open(&mut self, value: &[u8], span: &Range<usize>) {
        self.stream.open(value, span.clone());
    }

    fn close(&mut self, span: &Range<usize>) {
        self.stream.close(span.end..span.end);
    }

    /// Writes a node of a block and the nodes that it holds.
    fn block<'a>(&mut self, node: &'a AstNode<'a>) {
        let span = self.span(node);
        let node_value = node.data().value.clone();
        match node_value {
            NodeValue::BlockQuote => self.container(&[kind::QUOTE], node, &span),
            // sokf-implements: FMT-2_AC-3
            // sokf-implements: FMT-2_AC-4
            // sokf-implements: FMT-2_AC-15
            NodeValue::List(list) => {
                let tight = [u8::from(list.tight)];
                let open = match list.list_type {
                    ListType::Bullet => value(kind::LIST, &[b"bullet", &tight]),
                    ListType::Ordered => value(
                        kind::LIST,
                        &[b"ordered", &tight, &(list.start as u64).to_le_bytes()],
                    ),
                };
                self.container(&open, node, &span);
            }
            NodeValue::Item(_) => self.container(&[kind::ITEM], node, &span),
            NodeValue::TaskItem(task) => {
                let symbol = task.symbol.map(String::from).unwrap_or_default();
                let open = value(
                    kind::TASK,
                    &[&[u8::from(task.symbol.is_some())], symbol.as_bytes()],
                );
                self.container(&open, node, &span);
            }
            NodeValue::FootnoteDefinition(note) => {
                let open = value(kind::FOOTNOTE, &[note.name.as_bytes()]);
                self.container(&open, node, &span);
            }
            NodeValue::Paragraph => self.wrapper(&[kind::PARAGRAPH], node, &span),
            // sokf-implements: FMT-2_AC-7
            NodeValue::Heading(heading) => {
                self.wrapper(&[kind::HEADING, heading.level], node, &span);
            }
            // sokf-implements: FMT-2_AC-12
            NodeValue::ThematicBreak(_) => {
                self.stream.leaf(&[kind::BREAK], span);
            }
            // sokf-implements: FMT-2_AC-5
            // sokf-implements: FMT-2_AC-6
            // sokf-implements: FMT-2_AC-16
            NodeValue::CodeBlock(code) => {
                let read =
                    fences::read_fence(&mut self.stream, &code, self.lines, self.fences, &span);
                if !read {
                    let literal = ended(&code.literal);
                    let code = value(kind::CODE, &[code.info.as_bytes(), literal.as_bytes()]);
                    self.stream.leaf(&code, span);
                }
            }
            NodeValue::HtmlBlock(html) => {
                let literal = ended(&html.literal);
                self.stream
                    .leaf(&value(kind::HTML, &[literal.as_bytes()]), span);
            }
            // sokf-implements: FMT-2_AC-14
            NodeValue::Table(table) => {
                let alignments: Vec<u8> = table
                    .alignments
                    .iter()
                    .map(|alignment| match alignment {
                        TableAlignment::None => b'n',
                        TableAlignment::Left => b'l',
                        TableAlignment::Center => b'c',
                        TableAlignment::Right => b'r',
                    })
                    .collect();
                self.container(&value(kind::TABLE, &[&alignments]), node, &span);
            }
            NodeValue::TableRow(row) => {
                self.open(&[kind::ROW, u8::from(row.header)], &span);
                let mut end = span.start;
                for cell in node.children() {
                    let cell_span = self.span(cell);
                    end = end.max(cell_span.end);
                    self.wrapper(&[kind::CELL], cell, &cell_span);
                }
                self.beyond(end, &span);
                self.close(&span);
            }
            other => {
                // A node of an extension that the options leave off counts
                // with every field that comrak gives it.
                let open = value(kind::OTHER, &[format!("{other:?}").as_bytes()]);
                self.container(&open, node, &span);
            }
        }
    }

    /// Writes a block that holds blocks.
    fn container<'a>(&mut self, open: &[u8], node: &'a AstNode<'a>, span: &Range<usize>) {
        self.open(open, span);
        for child in node.children() {
            self.block(child);
        }
        self.close(span);
    }

    // sokf-implements: FMT-2_AC-27
    /// Writes the text of a table row after its last cell, which GitHub's
    /// table extension drops where the row holds more cells than the
    /// delimiter row.
    fn beyond(&mut self, from: usize, row: &Range<usize>) {
        let end = self.lines.line_end(row.end.saturating_sub(1)).max(from);
        let Some(rest) = self.text.get(from..end) else {
            return;
        };
        let kept = rest.trim_matches(|c: char| c == '|' || c.is_ascii_whitespace());
        if !kept.is_empty() {
            self.stream
                .leaf(&value(kind::BEYOND, &[kept.as_bytes()]), from..end);
        }
    }

    // sokf-implements: FMT-2_AC-8
    /// Writes the inlines that a node holds, with each run of text and soft
    /// breaks as one token.
    fn inlines<'a>(&mut self, node: &'a AstNode<'a>) {
        let mut run = Run::default();
        for child in node.children() {
            let span = self.span(child);
            let node_value = child.data().value.clone();
            match node_value {
                // sokf-implements: FMT-2_AC-11
                // sokf-implements: FMT-2_AC-20
                NodeValue::Text(text) => run.push(&text, &span),
                // A soft break spans to the first byte of the next line, so
                // that a run that a removed line joined holds that line.
                NodeValue::SoftBreak => {
                    let next = self.lines.next_line_start(span.start);
                    run.push("\n", &(span.start..next));
                }
                other => {
                    run.flush(&mut self.stream);
                    self.inline(child, other, &span);
                }
            }
        }
        run.flush(&mut self.stream);
    }

    /// Writes one inline other than text.
    fn inline<'a>(&mut self, node: &'a AstNode<'a>, node_value: NodeValue, span: &Range<usize>) {
        match node_value {
            // sokf-implements: FMT-2_AC-10
            NodeValue::LineBreak => {
                self.stream.leaf(&[kind::HARD_BREAK], span.clone());
            }
            // sokf-implements: FMT-2_AC-13
            NodeValue::Code(code) => {
                let code = value(kind::CODE_SPAN, &[code.literal.as_bytes()]);
                self.stream.leaf(&code, span.clone());
            }
            NodeValue::HtmlInline(html) => {
                let html = value(kind::INLINE_HTML, &[html.as_bytes()]);
                self.stream.leaf(&html, span.clone());
            }
            // sokf-implements: FMT-2_AC-2
            NodeValue::Emph(_) => self.wrapper(&[kind::EMPHASIS], node, span),
            NodeValue::Strong(_) => self.wrapper(&[kind::STRONG], node, span),
            // sokf-implements: FMT-2_AC-26
            NodeValue::Strikethrough(_) => self.wrapper(&[kind::STRIKETHROUGH], node, span),
            // sokf-implements: FMT-2_AC-25
            // sokf-implements: FMT-2_AC-35
            // The destination as comrak gives it, with its percent-encoding
            // as written.
            NodeValue::Link(link) => {
                let open = value(kind::LINK, &[link.url.as_bytes(), link.title.as_bytes()]);
                self.wrapper(&open, node, span);
            }
            // sokf-implements: FMT-2_AC-35
            NodeValue::Image(link) => {
                let open = value(kind::IMAGE, &[link.url.as_bytes(), link.title.as_bytes()]);
                self.wrapper(&open, node, span);
            }
            NodeValue::FootnoteReference(note) => {
                let note = value(kind::NOTE, &[note.name.as_bytes()]);
                self.stream.leaf(&note, span.clone());
            }
            other => {
                let open = value(kind::OTHER, &[format!("{other:?}").as_bytes()]);
                self.wrapper(&open, node, span);
            }
        }
    }

    /// Writes a node that holds inlines.
    fn wrapper<'a>(&mut self, open: &[u8], node: &'a AstNode<'a>, span: &Range<usize>) {
        self.open(open, span);
        self.inlines(node);
        self.close(span);
    }
}

#[cfg(test)]
mod tests;
