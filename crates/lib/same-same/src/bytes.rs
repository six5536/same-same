//! The bytes reader: the rules for bytes that hold before every step, and the
//! map from the prepared text back to the input as given.

use std::{borrow::Cow, ops::Range};

use crate::{Place, Span};

/// What the bytes reader found a text to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextKind {
    /// UTF-8 with no NUL byte, which every step can read.
    Text,
    /// No NUL byte, but not valid UTF-8, so only its bytes compare.
    NotUtf8,
    /// A NUL byte, so its bytes as given compare.
    Binary,
}

/// Where the CRLFs of a text stood.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LineEndings {
    /// No CRLF.
    None,
    /// Every LF of the prepared text was a CRLF.
    Every,
    /// The ordinals, from 0, of the LFs that were CRLFs, where some were not.
    Some(Vec<u64>),
}

/// A text after the rules for bytes, with what they took from it.
#[derive(Clone, Debug)]
pub(crate) struct Prepared<'a> {
    kind: TextKind,
    /// The text: each CRLF read as LF, a leading byte order mark dropped,
    /// and for a fragment its common indentation removed, or the bytes as
    /// given for a binary text.
    text: Cow<'a, [u8]>,
    /// Whether a byte order mark started the input.
    bom: bool,
    /// The positions of the LFs that were CRLFs, in order, in the text
    /// before a fragment's indentation was removed.
    crlf: Vec<usize>,
    line_endings: LineEndings,
    indents: Indents,
    /// For the region of a range, where it starts in its whole file: the
    /// bytes as given before it, and the lines before it.
    shift: (usize, u32),
    /// For the region of a range that isn't binary, the indentation that
    /// all its lines share, whether or not it was removed.
    indent: Option<Vec<u8>>,
}

/// For a fragment, each line that lost indentation: where it starts in the
/// prepared text, and the bytes removed from it and from every line before
/// it.
type Indents = Vec<(usize, usize)>;

/// The UTF-8 byte order mark.
const BOM: &[u8] = b"\xEF\xBB\xBF";

impl<'a> Prepared<'a> {
    /// Applies the rules for bytes to the bytes of an input.
    pub(crate) fn new(raw: &'a [u8]) -> Prepared<'a> {
        // sokf-implements: CMP-10_AC-5
        if raw.contains(&0) {
            return Prepared::as_given(raw);
        }
        Prepared::read(raw, true)
    }

    /// The rules for bytes, apart from the NUL byte: each CRLF read as LF,
    /// and a leading byte order mark dropped where `mark` is set.
    fn read(raw: &'a [u8], mark: bool) -> Prepared<'a> {
        // sokf-implements: CMP-10_AC-3
        let (bom, body) = match raw.strip_prefix(BOM) {
            Some(body) if mark => (true, body),
            _ => (false, raw),
        };
        // sokf-implements: CMP-10_AC-1
        let (text, crlf, ordinals, lfs) = read_line_endings(body);
        let line_endings = if ordinals.is_empty() {
            LineEndings::None
        } else if ordinals.len() == lfs {
            LineEndings::Every
        } else {
            LineEndings::Some(ordinals)
        };
        // sokf-implements: CMP-10_AC-7
        let kind = if std::str::from_utf8(&text).is_ok() {
            TextKind::Text
        } else {
            TextKind::NotUtf8
        };
        Prepared {
            kind,
            text,
            bom,
            crlf,
            line_endings,
            indents: Vec::new(),
            shift: (0, 0),
            indent: None,
        }
    }

    // sokf-implements: CMP-11_AC-1
    /// Applies the rules for bytes to the bytes of a fragment, and removes the
    /// indentation that its lines share. A binary text keeps its bytes as
    /// given.
    pub(crate) fn fragment(raw: &'a [u8]) -> Prepared<'a> {
        Prepared::new(raw).dedented()
    }

    /// The same text without the indentation that its lines share, or a
    /// binary text as it is.
    fn dedented(mut self) -> Prepared<'a> {
        // sokf-implements: CMP-10_AC-5
        if self.kind == TextKind::Binary {
            return self;
        }
        if let Some((text, indents)) = dedent(&self.text) {
            self.text = Cow::Owned(text);
            self.indents = indents;
        }
        self
    }

    // sokf-implements: CMP-1_AC-7
    // sokf-implements: CMP-8_AC-7
    /// The bytes of the region of a range, `raw`, after the rules for bytes,
    /// without the indentation that its lines share where `dedent` is set,
    /// whose spans and lines map back to the whole file: as given where the
    /// whole file is `binary`, and with a leading U+FEFF kept, which is no
    /// byte order mark of the file but a character of a line.
    pub(crate) fn region(
        raw: &'a [u8],
        region: &Region,
        binary: bool,
        dedent: bool,
    ) -> Prepared<'a> {
        let prepared = if binary {
            Prepared::as_given(raw)
        } else {
            let mut read = Prepared::read(raw, false);
            // sokf-implements: CMP-11_AC-13
            read.indent = Some(common(&read.text).to_vec());
            if dedent { read.dedented() } else { read }
        };
        prepared.of_region(region)
    }

    /// The bytes of an input as given, with no rule for bytes, as the bytes
    /// of two inputs compare where one of them is binary.
    pub(crate) fn as_given(raw: &'a [u8]) -> Prepared<'a> {
        Prepared {
            kind: TextKind::Binary,
            text: Cow::Borrowed(raw),
            bom: false,
            crlf: Vec::new(),
            line_endings: LineEndings::None,
            indents: Vec::new(),
            shift: (0, 0),
            indent: None,
        }
    }

    // sokf-implements: CMP-8_AC-7
    /// The same prepared text as the region of a range, whose spans and lines
    /// map back to the whole file.
    #[must_use]
    pub(crate) fn of_region(mut self, region: &Region) -> Prepared<'a> {
        self.shift = (region.bytes.start, region.first - 1);
        self
    }

    /// What the text is.
    pub(crate) fn kind(&self) -> TextKind {
        self.kind
    }

    /// The prepared bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.text
    }

    /// The prepared text, where it is UTF-8 with no NUL byte.
    pub(crate) fn text(&self) -> Option<&str> {
        match self.kind {
            TextKind::Text => std::str::from_utf8(&self.text).ok(),
            TextKind::NotUtf8 | TextKind::Binary => None,
        }
    }

    /// The arrangement of `line-endings`, none where the text holds no CRLF.
    pub(crate) fn line_endings(&self) -> Option<Vec<u8>> {
        match &self.line_endings {
            LineEndings::None => None,
            LineEndings::Every => Some(vec![1]),
            LineEndings::Some(ordinals) => {
                let mut encoding = vec![2];
                encoding.extend_from_slice(&(ordinals.len() as u64).to_le_bytes());
                for ordinal in ordinals {
                    encoding.extend_from_slice(&ordinal.to_le_bytes());
                }
                Some(encoding)
            }
        }
    }

    /// The arrangement of `byte-order-mark`, none where no mark started the
    /// text.
    pub(crate) fn byte_order_mark(&self) -> Option<Vec<u8>> {
        self.bom.then(|| vec![1])
    }

    /// The indentation that all the lines of the region of a range share,
    /// empty where they share none, and none for a text that is no region of
    /// a range, or a binary one.
    pub(crate) fn region_indent(&self) -> Option<&[u8]> {
        self.indent.as_deref()
    }

    // sokf-implements: CMP-8_AC-3
    // sokf-implements: CMP-8_AC-4
    /// The span in the input as given of a range of the prepared text. At
    /// the start of a line that lost a fragment's indentation, a range starts
    /// after the indentation and ends before it.
    pub(crate) fn span(&self, range: Range<usize>) -> Span {
        let start = self.offset(range.start, false);
        let (end, lines_end) = if range.is_empty() {
            (start, self.line(range.start))
        } else {
            (
                self.offset(range.end, true),
                self.line(range.end - 1).saturating_add(1),
            )
        };
        let (bytes, lines) = self.shift;
        Span {
            bytes: start + bytes..end + bytes,
            lines: self.line(range.start).saturating_add(lines)..lines_end.saturating_add(lines),
        }
    }

    /// The line, from 1, of the input of a line of the prepared text, which
    /// is the same line, because no rule for bytes removes a line, and for
    /// the region of a range the line of its whole file.
    pub(crate) fn line_in_input(&self, line: u32) -> u32 {
        line.saturating_add(self.shift.1)
    }

    /// The offset in the input as given of an offset of the prepared text;
    /// at the start of a line that lost indentation, after the indentation,
    /// or before it for the end of a range.
    fn offset(&self, offset: usize, end: bool) -> usize {
        let lines = if end {
            self.indents.partition_point(|(start, _)| *start < offset)
        } else {
            self.indents.partition_point(|(start, _)| *start <= offset)
        };
        let removed = lines.checked_sub(1).map_or(0, |line| self.indents[line].1);
        let offset = offset + removed;
        let bom = if self.bom { BOM.len() } else { 0 };
        offset + bom + self.crlf.partition_point(|lf| *lf < offset)
    }

    /// The line, from 1, that holds an offset of the prepared text.
    #[expect(clippy::naive_bytecount, reason = "one count needs no dependency")]
    fn line(&self, offset: usize) -> u32 {
        let lfs = self.text[..offset]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        u32::try_from(lfs).unwrap_or(u32::MAX).saturating_add(1)
    }
}

/// Where the region of a range lies in its whole file: its bytes as given,
/// without a byte order mark, and its first line, from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Region {
    pub bytes: Range<usize>,
    pub first: u32,
}

// sokf-implements: CMP-1_AC-7
/// The region of the lines `lines` of a whole file's bytes as given: the
/// lines that count from 1 by line feeds, from `lines.start` and before
/// `lines.end`, that the file holds, with their line ends, and without a
/// byte order mark. An empty range gives the empty region at the start of
/// its first line, and a range that starts after the last line the empty
/// region at the end, on the line after the last line feed.
#[expect(clippy::naive_bytecount, reason = "one count needs no dependency")]
pub(crate) fn region(raw: &[u8], lines: &Range<u32>) -> Region {
    let first = lines.start.max(1);
    let span = line_span(raw, first..lines.end.max(first));
    let start = if span.start == 0 && raw.starts_with(BOM) {
        BOM.len().min(span.end)
    } else {
        span.start
    };
    // The first line is the line where the region starts, which for a range
    // that starts after the file's last line is the line after it.
    let lfs = raw[..span.start]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count();
    Region {
        bytes: start..span.end.max(start),
        first: u32::try_from(lfs).unwrap_or(u32::MAX).saturating_add(1),
    }
}

/// The bytes of the lines `lines` of a text, which count from 1 by line
/// feeds, with their line ends: from the start of line `lines.start` to the
/// start of line `lines.end`, each the end of the text where the text holds
/// no such line.
pub(crate) fn line_span(text: &[u8], lines: Range<u32>) -> Range<usize> {
    let start = line_start(text, lines.start);
    let end = line_start(text, lines.end.max(lines.start));
    start..end
}

/// The offset at which the line `line`, from 1, starts, or the end of the
/// text where the text holds no such line.
fn line_start(text: &[u8], line: u32) -> usize {
    if line <= 1 {
        return 0;
    }
    let mut lfs: u32 = 0;
    for (index, byte) in text.iter().enumerate() {
        if *byte == b'\n' {
            lfs += 1;
            if lfs == line - 1 {
                return index + 1;
            }
        }
    }
    text.len()
}

/// Reads each CRLF as LF, and gives the text, the positions of the LFs that
/// were CRLFs, their ordinals among the LFs, and the number of LFs.
fn read_line_endings(body: &[u8]) -> (Cow<'_, [u8]>, Vec<usize>, Vec<u64>, usize) {
    let mut text = Vec::new();
    let mut crlf = Vec::new();
    let mut ordinals = Vec::new();
    let mut lfs = 0;
    let mut start = 0;
    for (index, byte) in body.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        if index > 0 && body[index - 1] == b'\r' {
            text.extend_from_slice(&body[start..index - 1]);
            crlf.push(text.len());
            ordinals.push(lfs as u64);
            start = index;
        }
        lfs += 1;
    }
    if crlf.is_empty() {
        return (Cow::Borrowed(body), crlf, ordinals, lfs);
    }
    text.extend_from_slice(&body[start..]);
    (Cow::Owned(text), crlf, ordinals, lfs)
}

/// A text without the indentation that its lines share, with the records of
/// `Prepared::indents`, or none where the lines share none. The indentation
/// is the longest run of spaces and tabs that starts each line that holds
/// anything else; a line of only spaces and tabs loses the part of it that
/// the line starts with. Lines end at LF alone, and no line is removed.
fn dedent(text: &[u8]) -> Option<(Vec<u8>, Indents)> {
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let common = Some(common(text)).filter(|common| !common.is_empty())?;
    let mut dedented = Vec::with_capacity(text.len());
    let mut indents = Vec::new();
    let mut removed = 0;
    for line in text.split_inclusive(|byte| *byte == b'\n') {
        let lead = line.iter().take_while(|byte| blank(byte)).count();
        let cut = shared(common, &line[..lead]);
        if cut > 0 {
            removed += cut;
            indents.push((dedented.len(), removed));
        }
        dedented.extend_from_slice(&line[cut..]);
    }
    Some((dedented, indents))
}

/// The indentation that the lines of a text share: the longest run of spaces
/// and tabs that starts each line that holds anything else, empty where they
/// share none. Lines end at LF alone.
fn common(text: &[u8]) -> &[u8] {
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let mut common: Option<&[u8]> = None;
    for line in text.split(|byte| *byte == b'\n') {
        let lead = line.iter().take_while(|byte| blank(byte)).count();
        if lead == line.len() {
            continue;
        }
        let indent = &line[..lead];
        common = Some(match common {
            None => indent,
            Some(common) => &common[..shared(common, indent)],
        });
    }
    common.unwrap_or_default()
}

/// The length of the run of bytes that starts both `a` and `b`.
fn shared(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

// sokf-implements: CMP-8_AC-1
/// The first line in which two prepared texts differ, each line with its
/// line ending, and for a side that has no such line the empty span at its
/// end.
pub(crate) fn first_line(a: &Prepared<'_>, b: &Prepared<'_>) -> Place {
    let mut lines_a = lines(a.bytes());
    let mut lines_b = lines(b.bytes());
    loop {
        match (lines_a.next(), lines_b.next()) {
            (Some(line_a), Some(line_b))
                if a.bytes()[line_a.clone()] == b.bytes()[line_b.clone()] => {}
            (line_a, line_b) => {
                let end_a = a.bytes().len()..a.bytes().len();
                let end_b = b.bytes().len()..b.bytes().len();
                return Place {
                    a: a.span(line_a.unwrap_or(end_a)),
                    b: b.span(line_b.unwrap_or(end_b)),
                };
            }
        }
    }
}

/// The ranges of the lines of a text, each with its LF.
fn lines(text: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = 0;
    text.split_inclusive(|byte| *byte == b'\n')
        .map(move |line| {
            let range = start..start + line.len();
            start = range.end;
            range
        })
}

#[cfg(test)]
mod tests;
