//! The answer of a comparison: its verdict, its method, its first place and
//! its notes.

use std::ops::Range;

use crate::{Format, NamedSet, NormaliserId, NormaliserSource, Rules, Unavailable};

// sokf:begin answer
/// The answer of a comparison of two inputs.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// Whether the two texts mean the same.
    pub verdict: Verdict,
    /// How the answer was reached.
    pub method: Method,
    /// The first place of a difference, where the caller asked for it.
    pub place: Option<Place>,
    /// Why a step gave no answer, in the order of the steps.
    pub notes: Vec<Note>,
}

// sokf-implements: CMP-6_AC-1
/// Whether two texts mean the same.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The texts mean the same.
    Same,
    /// They mean the same once the named things are set aside. The set is
    /// never empty.
    SameApartFrom(NamedSet),
    /// They differ in meaning.
    Different,
    /// No step reached a verdict by meaning or through a normaliser, and
    /// their bytes differ; or two fingerprints differ whose rules, whose
    /// normaliser's version or settings, or whose kinds of method differ,
    /// or which are both by bytes. The notes of an answer say why a
    /// comparison gave it, and `Fingerprint::why_unknown` why two
    /// fingerprints did.
    Unknown,
}

// sokf-implements: CMP-6_AC-2
// sokf-implements: FMT-9_AC-1
/// How an answer was reached, and so what it vouches for.
///
/// - By `Meaning`, `Same` vouches that the two texts differ only in what the
///   rules of their format set aside as layout or spelling, and
///   `SameApartFrom` that they differ only in that and in the named things
///   of the verdict; `Different` that they differ under those rules.
/// - Through a `Normaliser`, `Same` vouches only that the normaliser's two
///   outputs were equal byte for byte; that the outputs keep the meaning is
///   the normaliser's own claim. `Different` vouches that the outputs differ.
/// - By `Bytes`, `Same` vouches that the bytes are equal, and `SameApartFrom`
///   that they are equal once each CRLF reads as LF and a byte order mark
///   is dropped.
/// - `Unknown` vouches for nothing of the meaning.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// The library's own comparison, by the rules named.
    Meaning {
        /// The rules of the format, with their version.
        rules: Rules,
    },
    /// A normaliser, by its identity and where it came from.
    Normaliser {
        /// The normaliser's name, version and settings.
        id: NormaliserId,
        /// Where the normaliser came from.
        source: NormaliserSource,
    },
    /// The bytes, after the rules for bytes.
    Bytes,
}

// sokf:end answer

// sokf:begin place
/// The first place where two texts differ, in each input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The span in the first input.
    pub a: Span,
    /// The span in the second input.
    pub b: Span,
}

/// A range of one input, in bytes of the input as given and in lines that
/// count from 1. An empty range of bytes stands between two bytes, and its
/// empty range of lines, such as `4..4`, names the line that holds that
/// place, or stands after the last line of an input that has no line 4.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// The bytes of the input as the caller gave them.
    pub bytes: Range<usize>,
    /// The lines, from 1.
    pub lines: Range<u32>,
}

// sokf:end place

// sokf:begin note
// sokf-implements: CMP-9_AC-1
/// Why a step gave no answer, as plain data for each tool to word.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The input isn't valid UTF-8, so only its bytes compare.
    NotUtf8 {
        /// The input.
        side: Side,
    },
    /// The input holds a NUL byte, so its bytes as given compare.
    Binary {
        /// The input.
        side: Side,
    },
    /// The name of an input gives no format.
    FormatUnknown {
        /// The name.
        name: String,
    },
    /// The name of an input gives a format that the caller didn't turn on.
    FormatOff {
        /// The format.
        format: Format,
    },
    /// The two inputs are of two formats, so no format reads both.
    FormatsDiffer {
        /// The format of the first input.
        a: Format,
        /// The format of the second input.
        b: Format,
    },
    /// A text doesn't parse in its format. `fragment` says that the text was
    /// a fragment of either mark, read as a whole document without its
    /// context.
    ParseError {
        /// The input.
        side: Side,
        /// The format.
        format: Format,
        /// Whether the text was a fragment.
        fragment: bool,
        /// The line of the error, from 1.
        line: u32,
        /// The parser's message.
        message: String,
    },
    /// A range of a whole file cuts through something of the file, so its
    /// region compares by none of its meaning.
    RangeNotWhole {
        /// The input.
        side: Side,
        /// The line of the whole file where the cut lies, from 1: the
        /// range's last line where the cut lies at its end, and its first
        /// line otherwise.
        line: u32,
        /// What the range cuts.
        cut: Cut,
    },
    /// A normaliser can't normalise the text, for good.
    NormaliserCannot {
        /// The normaliser.
        id: NormaliserId,
        /// The input.
        side: Side,
        /// The normaliser's reason.
        why: String,
    },
    /// A normaliser couldn't run, so nothing is known of the text.
    NormaliserUnavailable {
        /// The normaliser.
        id: NormaliserId,
        /// The reason.
        why: Unavailable,
    },
    /// The cache failed to read or write its folder.
    CacheFailed {
        /// The reason.
        why: String,
    },
    /// A configured formatter set aside these keys of its configuration
    /// file, because the run needs them as the library sets them, such as
    /// Biome's `files` or dprint's `includes`; each is named by its path of
    /// keys, such as `formatter.includes` or `overrides[0].linter`.
    ConfigIgnored {
        /// The formatter.
        id: NormaliserId,
        /// The keys.
        keys: Vec<String>,
    },
}

/// What a range of a whole file cuts through, so that its region compares by
/// none of its meaning.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// A value of several lines, such as a string, a block scalar or the
    /// code of a block.
    Value,
    /// A comment of several lines.
    Comment,
    /// A node, such as an object, a table or a list, or a member of one:
    /// the range holds part of it, or text of its own outside its children,
    /// or lies inside a node that reads its meaning from how its children
    /// join.
    Node,
    /// A reference and what it names, such as an alias and its anchor, lie
    /// on the two sides of an end of the range.
    Reference,
    /// The region's lines read alone mean something else than they mean in
    /// the whole file, such as a reference link whose definition lies
    /// outside the range.
    Context,
}

/// One of the two inputs of a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The first input, `a`.
    A,
    /// The second input, `b`.
    B,
}
// sokf:end note

impl Answer {
    /// An answer with no place and no notes.
    pub(crate) fn new(verdict: Verdict, method: Method) -> Answer {
        Answer {
            verdict,
            method,
            place: None,
            notes: Vec::new(),
        }
    }
}

impl Verdict {
    /// `Same` for an empty set of named things, and `SameApartFrom` the set
    /// otherwise.
    pub(crate) fn same_apart_from(named: NamedSet) -> Verdict {
        if named.is_empty() {
            Verdict::Same
        } else {
            Verdict::SameApartFrom(named)
        }
    }
}
