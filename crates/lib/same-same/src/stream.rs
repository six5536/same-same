//! The stream of meaning that a format's reader builds from a prepared text,
//! and that the verdict, the fingerprint and the first place all read.

use std::ops::Range;

use crate::Named;

// sokf:begin stream
/// The kind of a token of meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Opens a node whose tokens follow up to its `Close`, such as an object,
    /// a table or a paragraph; the value names the node's type. Its span is
    /// the node's whole span.
    Open,
    /// Closes the node of the latest `Open` that is still open; its span is
    /// the node's closing delimiter, or the empty span at the node's end.
    Close,
    /// A leaf of meaning, such as a key, a string or a run of text; the value
    /// holds its type and its value.
    Leaf,
}

/// One token of meaning, with its span in the prepared text. Two tokens of
/// different meaning hold different kinds or values, and no spelling or
/// layout reaches a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub kind: Kind,
    pub value: Box<[u8]>,
    pub span: Range<usize>,
}

/// A run of tokens whose children's order a named thing sets aside, such as
/// the members of one object (`KeyOrder`) or the imports of a module
/// (`ImportOrder`). Each child is a run of tokens, by their indexes, that
/// opens as many nodes as it closes; the children follow each other with no
/// token between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub named: Named,
    pub children: Vec<Range<usize>>,
    pub span: Range<usize>,
}

/// A comment, by its text with whitespace collapsed, and the index of the
/// token that anchors it: the token that follows it, the token that ends on
/// its line where it trails that token, or the `Close` of its container, or
/// the number of tokens for the end of the text. A comment stands before its
/// anchor, or after it where it trails it, so that a comment at the end of a
/// container and one that trails the container's `Close` stand apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Comment {
    pub text: Box<str>,
    pub anchor: usize,
    pub trails: bool,
    pub span: Range<usize>,
}

/// A value of a token that a named thing sets aside, such as how a reader
/// of an older version of the format takes it, which the comparison
/// compares on its own as the named thing's arrangement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub named: Named,
    pub token: usize,
    pub value: Box<[u8]>,
}

/// A place of the text that refers to another, such as an alias of YAML to
/// the node of its anchor, which no token holds: the span that refers, and
/// the span that it names. The canonical form reads no reference, and a
/// range of a whole file that holds one end and not the other isn't whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    pub from: Range<usize>,
    pub to: Range<usize>,
}

/// The meaning of one text: its tokens, the groups of its named things, its
/// comments, which are no tokens, the marks of named things on tokens, and
/// the references between its places.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stream {
    pub tokens: Vec<Token>,
    pub groups: Vec<Group>,
    pub comments: Vec<Comment>,
    pub marks: Vec<Mark>,
    pub references: Vec<Reference>,
}
// sokf:end stream

// sokf-implements: FMT-1_AC-7
/// The whitespace of a comment's text that a run of reads as one space:
/// spaces, tabs and line breaks, which formatters re-lay. Any other
/// character, such as a no-break space or a form feed, is a character of the
/// text, as in the formats whose whitespace is only these.
pub(crate) const COMMENT_SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

impl Stream {
    /// An empty stream.
    pub(crate) fn new() -> Stream {
        Stream::default()
    }

    /// The index of the next token.
    pub(crate) fn len(&self) -> usize {
        self.tokens.len()
    }

    /// Adds a token that opens a node, and gives its index.
    pub(crate) fn open(&mut self, value: &[u8], span: Range<usize>) -> usize {
        self.push(Kind::Open, value, span)
    }

    /// Adds a token that closes the latest open node, and gives its index.
    pub(crate) fn close(&mut self, span: Range<usize>) -> usize {
        self.push(Kind::Close, &[], span)
    }

    /// Adds a leaf of meaning, and gives its index.
    pub(crate) fn leaf(&mut self, value: &[u8], span: Range<usize>) -> usize {
        self.push(Kind::Leaf, value, span)
    }

    /// Marks the children of a run of tokens as a group of a named thing.
    pub(crate) fn group(&mut self, named: Named, children: Vec<Range<usize>>, span: Range<usize>) {
        self.groups.push(Group {
            named,
            children,
            span,
        });
    }

    /// Adds a comment by its text, with each run of spaces, tabs and line
    /// breaks read as one space, anchored to a token's index.
    pub(crate) fn comment(&mut self, text: &str, anchor: usize, span: Range<usize>) {
        self.push_comment(text, anchor, false, span);
    }

    /// Adds a comment, as `comment` does, that trails the token of its
    /// anchor, after it.
    pub(crate) fn trailing_comment(&mut self, text: &str, anchor: usize, span: Range<usize>) {
        self.push_comment(text, anchor, true, span);
    }

    fn push_comment(&mut self, text: &str, anchor: usize, trails: bool, span: Range<usize>) {
        let text = text
            .split(COMMENT_SPACE)
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        self.comments.push(Comment {
            text: text.into(),
            anchor,
            trails,
            span,
        });
    }

    /// Marks a value of a token as one that a named thing sets aside.
    #[cfg_attr(
        not(any(test, feature = "toml", feature = "yaml")),
        expect(dead_code, reason = "the readers of YAML and TOML mark values")
    )]
    pub(crate) fn mark(&mut self, named: Named, token: usize, value: &[u8]) {
        self.marks.push(Mark {
            named,
            token,
            value: value.into(),
        });
    }

    /// Records that the span `from` refers to the span `to`.
    #[cfg_attr(
        not(any(test, feature = "yaml")),
        expect(dead_code, reason = "the reader of YAML records its aliases")
    )]
    pub(crate) fn reference(&mut self, from: Range<usize>, to: Range<usize>) {
        self.references.push(Reference { from, to });
    }

    fn push(&mut self, kind: Kind, value: &[u8], span: Range<usize>) -> usize {
        self.tokens.push(Token {
            kind,
            value: value.into(),
            span,
        });
        self.tokens.len() - 1
    }
}
