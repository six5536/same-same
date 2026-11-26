//! The reader of TOML, through `toml_edit`.
//!
//! The reader writes every table as one node, whether a header, dotted keys
//! or an inline table writes it, with each key and its item as a child of a
//! group of `key-order`. It writes each value by its type and its value,
//! floats by their exact decimal value and date-times as written, and an
//! array of tables apart from an array of inline tables. A lexer of the
//! text's strings finds the comments, which the reader anchors to the tokens
//! by their spans, and refuses what TOML 1.1 refuses and `toml_edit` reads,
//! a line break between a key and its value in an inline table, as a text
//! that doesn't parse. The reader refuses too a text that starts with a byte
//! order mark which the rules for bytes didn't drop, such as a second mark or
//! one at the start of a fence's code.

use std::ops::Range;

use toml_edit::{Document, InlineTable, Item, Table, Value};

use crate::{
    Format, Named, Rules,
    reader::{FenceFormats, ParseFailure, Reader},
    stream::Stream,
};

/// The version of the rules of TOML, which rises with any change of an
/// answer or a fingerprint.
const VERSION: u16 = 3;

/// The values of the tokens that open a node.
const TABLE: &[u8] = b"table";
const ARRAY: &[u8] = b"array";
const TABLES: &[u8] = b"array of tables";

/// The first byte of the value of a leaf, by its kind.
const KEY: u8 = b'k';
const STRING: u8 = b's';
const INTEGER: u8 = b'i';
const FLOAT: u8 = b'f';
const BOOLEAN: u8 = b'b';
const DATETIME: u8 = b'd';

/// The reader of TOML.
struct Toml;

static READER: Toml = Toml;

/// The reader of the format.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the registry takes the reader of every format in one form"
)]
pub(crate) fn reader() -> Option<&'static dyn Reader> {
    Some(&READER)
}

impl Reader for Toml {
    fn rules(&self, _fences: FenceFormats) -> Rules {
        Rules::new(Format::Toml, VERSION)
    }

    /// A fragment of TOML is a document of TOML, so the reader reads both
    /// alike, and reads no fence.
    fn read(
        &self,
        text: &str,
        _fragment: bool,
        _fences: FenceFormats,
    ) -> Result<Stream, ParseFailure> {
        read(text)
    }
}

// sokf-implements: FMT-8_AC-3
/// The stream of a text of TOML 1.1.
pub(crate) fn read(text: &str) -> Result<Stream, ParseFailure> {
    // The rules for bytes drop the byte order mark that starts an input, and
    // `toml_edit` would drop one more, such as a second mark or one at the
    // start of a fence's code, which is then a character of the text.
    if text.starts_with('\u{feff}') {
        return Err(failure(
            text,
            0,
            "a byte order mark that the rules for bytes didn't drop".to_owned(),
        ));
    }
    let lexed = lex(text)?;
    let document = Document::parse(text).map_err(|error| {
        let at = error.span().map_or(0, |span| span.start);
        failure(text, at, error.message().to_owned())
    })?;
    // The parser's own error, which can lie earlier in the text, comes first.
    if let Some(refused) = lexed.refused {
        return Err(refused);
    }
    let comments = lexed.comments;
    let mut walk = Walk {
        text,
        stream: Stream::new(),
        keys: Vec::new(),
        depth: 0,
    };
    walk.table(document.as_table(), 0..0)?;
    let Walk {
        mut stream, keys, ..
    } = walk;
    mark_order(&mut stream, &keys);
    // sokf-implements: FMT-4_AC-5
    // sokf-implements: FMT-4_AC-6
    // sokf-implements: FMT-1_AC-7
    let tokens = Tokens::new(&stream);
    for (span, comment) in comments {
        match anchor(&stream, text, &tokens, &span) {
            (token, Side::Trails) => stream.trailing_comment(comment, token, span),
            (token, Side::Leads) => stream.comment(comment, token, span),
        }
    }
    Ok(stream)
}

/// The walk of a document's tree into a stream.
struct Walk<'t> {
    text: &'t str,
    stream: Stream,
    /// The tokens of each pair, from its key, in the order in which the
    /// walk ends them.
    keys: Vec<Range<usize>>,
    /// How many tables and arrays hold the node that the walk writes.
    depth: usize,
}

/// The deepest nesting of tables and arrays that the reader reads, which
/// keeps the recursion of the walk and of the canonical form within a
/// thread's stack.
const NESTING: usize = 256;

impl Walk<'_> {
    // sokf-implements: FMT-4_AC-1
    // sokf-implements: FMT-4_AC-3
    /// Writes a table, whether a header, dotted keys or the root writes it,
    /// as the same node as an inline table of the same pairs, with its pairs
    /// as the children of a group of `key-order`.
    fn table(&mut self, table: &Table, span: Range<usize>) -> Result<(), ParseFailure> {
        self.enter(span.start)?;
        let open = self.stream.open(TABLE, span.clone());
        let mut children = Vec::new();
        for (key, item) in table {
            let start = self.stream.len();
            let at = table.key(key).and_then(toml_edit::Key::span);
            self.key(key, at.unwrap_or(span.start..span.start));
            self.item(item)?;
            self.keys.push(start..self.stream.len());
            children.push(start..self.stream.len());
        }
        self.group(children, span);
        self.close_at_end(open);
        self.depth -= 1;
        Ok(())
    }

    /// Writes an inline table as the table of its pairs.
    fn inline(&mut self, table: &InlineTable, span: Range<usize>) -> Result<(), ParseFailure> {
        self.enter(span.start)?;
        let open = self.stream.open(TABLE, span.clone());
        let mut children = Vec::new();
        for (key, value) in table {
            let start = self.stream.len();
            let at = table.key(key).and_then(toml_edit::Key::span);
            self.key(key, at.unwrap_or(span.start..span.start));
            self.value(value)?;
            self.keys.push(start..self.stream.len());
            children.push(start..self.stream.len());
        }
        self.group(children, span.clone());
        if table.is_dotted() {
            self.close_at_end(open);
        } else {
            self.stream.close(span.end.saturating_sub(1)..span.end);
        }
        self.depth -= 1;
        Ok(())
    }

    // sokf-implements: FMT-4_AC-11
    /// Enters a table or an array, or fails where the text nests them deeper
    /// than `NESTING`.
    fn enter(&mut self, at: usize) -> Result<(), ParseFailure> {
        self.depth += 1;
        if self.depth > NESTING {
            return Err(failure(
                self.text,
                at,
                format!("tables and arrays nested deeper than {NESTING}"),
            ));
        }
        Ok(())
    }

    /// Marks the pairs of a table as a group of `key-order`. TOML refuses a
    /// duplicate key, so each group holds unique keys.
    fn group(&mut self, children: Vec<Range<usize>>, span: Range<usize>) {
        if !children.is_empty() {
            self.stream.group(Named::KeyOrder, children, span);
        }
    }

    /// Writes a key by its value, whether it is bare or quoted.
    fn key(&mut self, key: &str, span: Range<usize>) {
        self.stream.leaf(&tagged(KEY, key.as_bytes()), span);
    }

    fn item(&mut self, item: &Item) -> Result<(), ParseFailure> {
        match item {
            Item::None => {
                self.stream.leaf(b"none", 0..0);
            }
            Item::Value(value) => self.value(value)?,
            Item::Table(table) => {
                let span = table.span().unwrap_or_default();
                self.table(table, span)?;
            }
            // sokf-implements: FMT-4_AC-9
            // An array of tables opens a node of its own, apart from an
            // array of inline tables. Its opening has no span, so no comment
            // anchors to it rather than to its first table.
            Item::ArrayOfTables(tables) => {
                let start = tables.span().map_or(0, |span| span.start);
                self.enter(start)?;
                let open = self.stream.open(TABLES, start..start);
                for table in tables {
                    let span = table.span().unwrap_or_default();
                    self.table(table, span)?;
                }
                self.close_at_end(open);
                self.depth -= 1;
            }
        }
        Ok(())
    }

    // sokf-implements: FMT-4_AC-2
    /// Writes a value by its type and its value, so that no spelling, such
    /// as the quotes of a string or the base of an integer, reaches the
    /// stream.
    fn value(&mut self, value: &Value) -> Result<(), ParseFailure> {
        let span = value.span().unwrap_or_default();
        match value {
            // sokf-implements: FMT-4_AC-1
            Value::String(string) => {
                self.stream
                    .leaf(&tagged(STRING, string.value().as_bytes()), span);
            }
            Value::Integer(integer) => {
                let bytes = integer.value().to_le_bytes();
                self.stream.leaf(&tagged(INTEGER, &bytes), span);
            }
            // sokf-implements: FMT-4_AC-7
            Value::Float(float) => {
                let written = self.text.get(span.clone()).unwrap_or_default();
                let exact = exact_float(written, *float.value())
                    .map_err(|message| failure(self.text, span.start, message.to_owned()))?;
                self.stream.leaf(&tagged(FLOAT, &exact), span);
            }
            Value::Boolean(boolean) => {
                let bytes = [u8::from(*boolean.value())];
                self.stream.leaf(&tagged(BOOLEAN, &bytes), span);
            }
            Value::Datetime(_) => {
                let written = written_datetime(self.text.get(span.clone()).unwrap_or_default());
                self.stream
                    .leaf(&tagged(DATETIME, written.as_bytes()), span);
            }
            // sokf-implements: FMT-4_AC-4
            // An array is no group, so the order of its items counts.
            Value::Array(array) => {
                self.enter(span.start)?;
                self.stream.open(ARRAY, span.clone());
                for item in array {
                    self.value(item)?;
                }
                self.stream.close(span.end.saturating_sub(1)..span.end);
                self.depth -= 1;
            }
            Value::InlineTable(table) => self.inline(table, span)?,
        }
        Ok(())
    }

    /// Closes the node that `open` opened, with the empty span at the end of
    /// its last token, because a table written with a header has no closing
    /// delimiter.
    fn close_at_end(&mut self, open: usize) {
        let end = self.stream.tokens[open..]
            .iter()
            .map(|token| token.span.end)
            .max()
            .unwrap_or_default();
        self.stream.close(end..end);
    }
}

// sokf-implements: FMT-4_AC-8
/// The text of a date-time as written, with its delimiter `t` or a space
/// read as `T` and its offset `z` read as `Z`, which TOML reads as one
/// spelling. Its seconds, its fraction of a second and its offset stay as
/// written, so that `07:32` differs from `07:32:00`, `.5` from `.50` and
/// `-00:00` from `+00:00` and from `Z`.
fn written_datetime(written: &str) -> String {
    written
        .chars()
        .map(|c| match c {
            't' | ' ' => 'T',
            'z' => 'Z',
            c => c,
        })
        .collect()
}

/// The kinds of a float, the first byte of its value after its kind of
/// leaf.
const FINITE: u8 = b'd';
const INFINITY: u8 = b'i';
const NAN: u8 = b'n';

// sokf-implements: FMT-4_AC-7
/// The value of a float from its text as written: an infinity or a NaN by
/// its sign, and any other by its sign, its decimal exponent and its digits
/// without leading or trailing zeros, so that two floats have one value
/// exactly where their signs and exact decimal values are equal, whatever
/// their `_`, their exponent or their trailing zeros. A zero is zero
/// whatever its exponent, and keeps its sign. It fails where the text isn't
/// the float that `toml_edit` read, which a wrong span would cause, and for
/// a float other than zero whose exponent is beyond 64 bits.
fn exact_float(written: &str, read: f64) -> Result<Vec<u8>, &'static str> {
    let text: String = written.chars().filter(|c| *c != '_').collect();
    let unsigned = text.trim_start_matches(['+', '-']);
    let negative = text.starts_with('-');
    let parsed = match unsigned {
        "inf" => f64::INFINITY,
        "nan" => f64::NAN,
        _ => unsigned.parse::<f64>().map_err(|_| SPAN)?,
    };
    let parsed = if negative { -parsed } else { parsed };
    // A NaN's sign is the only part of its bits that the text gives.
    let agrees = if read.is_nan() {
        parsed.is_nan() && parsed.is_sign_negative() == read.is_sign_negative()
    } else {
        parsed.to_bits() == read.to_bits()
    };
    if !agrees || unsigned.len() + 1 < text.len() {
        return Err(SPAN);
    }
    let mut value = Vec::with_capacity(10 + unsigned.len());
    match unsigned {
        "inf" => value.extend_from_slice(&[INFINITY, u8::from(negative)]),
        "nan" => value.extend_from_slice(&[NAN, u8::from(negative)]),
        _ => {
            let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
            let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
            let digits = format!("{integer}{fraction}");
            let significant = digits.trim_start_matches('0');
            let trimmed = significant.trim_end_matches('0');
            let exponent: i64 = if trimmed.is_empty() {
                0
            } else {
                // The parts fit 128 bits whatever their sum, and only the
                // sum has to fit 64.
                let written: i128 = exponent.parse().map_err(|_| EXPONENT)?;
                let fraction = i128::try_from(fraction.len()).map_err(|_| EXPONENT)?;
                let zeros =
                    i128::try_from(significant.len() - trimmed.len()).map_err(|_| EXPONENT)?;
                written
                    .checked_sub(fraction)
                    .and_then(|exponent| exponent.checked_add(zeros))
                    .and_then(|exponent| i64::try_from(exponent).ok())
                    .ok_or(EXPONENT)?
            };
            value.extend_from_slice(&[FINITE, u8::from(negative)]);
            value.extend_from_slice(&exponent.to_le_bytes());
            value.extend_from_slice(trimmed.as_bytes());
        }
    }
    Ok(value)
}

/// Why a float doesn't read.
const SPAN: &str = "a float whose text is not the value that the parser read";
const EXPONENT: &str = "a float whose exponent is beyond 64 bits";

// sokf-implements: FMT-4_AC-10
/// Marks each key with its rank in the text as a value of `key-order`,
/// where the keys of the stream don't follow the order of the text, such as
/// where a header `[a.y]` follows `[b]` while the stream writes `a` whole
/// before `b`, because the tables then match while the text writes their
/// keys in another order.
fn mark_order(stream: &mut Stream, keys: &[Range<usize>]) {
    let mut keys = keys.to_vec();
    keys.sort_by_key(|pair| pair.start);
    // Where the text first writes each pair: a key that a later header
    // names again, such as `a` of `[a]` after `[a.b]`, keeps its place.
    let starts: Vec<usize> = keys
        .iter()
        .map(|pair| {
            stream.tokens[pair.clone()]
                .iter()
                .filter(|token| !token.span.is_empty())
                .map(|token| token.span.start)
                .min()
                .unwrap_or_default()
        })
        .collect();
    if starts.is_sorted() {
        return;
    }
    let mut by_place: Vec<usize> = (0..keys.len()).collect();
    by_place.sort_by_key(|key| (starts[*key], *key));
    for (rank, key) in by_place.into_iter().enumerate() {
        stream.mark(
            Named::KeyOrder,
            keys[key].start,
            &(rank as u64).to_le_bytes(),
        );
    }
}

// sokf-implements: FMT-1_AC-5
// sokf-implements: FMT-1_AC-6
// sokf-implements: FMT-4_AC-12
/// The token that anchors a comment: the token that ends latest on the
/// comment's line before it, where the comment trails it with only spaces
/// and commas between them, or on an earlier line where only spaces and a
/// comma stand before the comment on its line; else the token that starts first after it; else
/// the end of the text, so that a comment after the `[` of an array anchors
/// to its first item and not to its key. Among tokens with one end or one
/// start, the first in the stream, which is the outermost node, anchors it,
/// so that a comment after the `]` of an array or the `}` of an inline table
/// trails the whole array or table, and one inside the brackets after the
/// last item trails that item, as it does after the last pair under a
/// header. A token with an empty span, such as the end of a table written
/// with a header, anchors no comment. The comment then moves with its
/// anchor when the canonical form sorts the keys.
fn anchor(stream: &Stream, text: &str, tokens: &Tokens, comment: &Range<usize>) -> (usize, Side) {
    let line = text[..comment.start].rfind('\n').map_or(0, |at| at + 1);
    // The first of the tokens with the latest end before the comment.
    let before = tokens
        .by_end
        .partition_point(|(end, _)| *end <= comment.start);
    if let Some((end, _)) = before.checked_sub(1).map(|last| tokens.by_end[last]) {
        let first = tokens.by_end.partition_point(|(other, _)| *other < end);
        let between = |also: &[u8]| {
            text[end..comment.start]
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b',') || also.contains(&byte))
        };
        // A comment after a comma that starts its line trails the item
        // before the comma, as it does after a comma that ends the item's.
        let leading_comma = {
            let before = &text[line..comment.start];
            before.contains(',')
                && before
                    .bytes()
                    .all(|byte| matches!(byte, b' ' | b'\t' | b','))
        };
        let trails = (end > line && between(&[])) || (leading_comma && between(b"\n"));
        if trails {
            return (tokens.by_end[first].1, Side::Trails);
        }
    }
    // The first of the tokens that start first after the comment.
    let after = tokens
        .by_start
        .partition_point(|(start, _)| *start < comment.end);
    let token = tokens
        .by_start
        .get(after)
        .map_or(stream.len(), |(_, index)| *index);
    (token, Side::Leads)
}

/// Whether a comment trails its anchor or leads it, so that a comment moved
/// from before a token to after it, or past a closing bracket, stands
/// elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Trails,
    Leads,
}

/// The tokens with a span that isn't empty, by their end and by their
/// start, each with its index, so that a comment finds its anchor without a
/// walk of every token.
struct Tokens {
    by_end: Vec<(usize, usize)>,
    by_start: Vec<(usize, usize)>,
}

impl Tokens {
    fn new(stream: &Stream) -> Tokens {
        let spans = stream
            .tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| !token.span.is_empty());
        let mut by_end: Vec<(usize, usize)> = spans
            .clone()
            .map(|(index, token)| (token.span.end, index))
            .collect();
        let mut by_start: Vec<(usize, usize)> = spans
            .map(|(index, token)| (token.span.start, index))
            .collect();
        by_end.sort_unstable();
        by_start.sort_unstable();
        Tokens { by_end, by_start }
    }
}

/// The deepest nesting of arrays and inline tables, and the most dots of
/// one key, that `toml_edit` reads where no crate of the build turns on its
/// feature `unbounded`.
const DEPTH: usize = 80;
const DOTS: usize = 79;

/// A comment that the lexer finds: its span and its text after the `#`.
type Comment<'t> = (Range<usize>, &'t str);

/// What the lexer finds in a text: its comments, and the first line break
/// between a key and its value in an inline table, which `toml_edit` reads.
struct Lexed<'t> {
    comments: Vec<Comment<'t>>,
    refused: Option<ParseFailure>,
}

// sokf-implements: CMP-18_AC-3
// sokf-implements: FMT-4_AC-11
/// Lexes a text before `toml_edit` parses it, and refuses a text that holds
/// arrays and inline tables nested deeper than `DEPTH`, or a key of more
/// than `DOTS` dots, which `toml_edit` refuses only where no crate of the
/// build turns on its feature `unbounded`, so that the answer is the same in
/// every build. In a text that parses, every `"` or `'` outside a comment
/// starts a string, and every `#` outside a string starts a comment.
fn lex(text: &str) -> Result<Lexed<'_>, ParseFailure> {
    let mut lexer = Lexer {
        text,
        lexed: Lexed {
            comments: Vec::new(),
            refused: None,
        },
        open: Vec::new(),
        key: true,
        dots: 0,
        pair: false,
        header: 1,
        level: 1,
        levels: Vec::new(),
        tables: false,
    };
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        at = lexer.step(at)?;
    }
    Ok(lexer.lexed)
}

/// The state of the lexer between two bytes of a text.
struct Lexer<'t> {
    text: &'t str,
    lexed: Lexed<'t>,
    /// The brackets and braces that are open, the innermost last. A
    /// header's brackets hold no array, so they count among them.
    open: Vec<u8>,
    /// Whether a key comes next, and the dots of the key so far.
    key: bool,
    dots: usize,
    /// Whether a pair of an inline table has begun and its value hasn't,
    /// where TOML allows no line break.
    pair: bool,
    /// How deep the tables and arrays of the walk nest: the level of the
    /// current header's table, of the next value, and of each bracket or
    /// brace of a value that is open, so that a text nested beyond
    /// `NESTING` is refused before `toml_edit` builds, and drops, its tree.
    header: usize,
    level: usize,
    levels: Vec<usize>,
    /// Whether the header that is open is that of an array of tables.
    tables: bool,
}

impl Lexer<'_> {
    /// Reads the byte at `at`, or the string or comment that starts there,
    /// and gives the place of the next byte.
    fn step(&mut self, at: usize) -> Result<usize, ParseFailure> {
        let text = self.text;
        let byte = text.as_bytes()[at];
        let inline = self.open.last() == Some(&b'{');
        // sokf-implements: FMT-8_AC-3
        // TOML 1.1 allows a line break in an inline table around a pair and
        // its comma, and not between a key and its value, which `toml_edit`
        // reads.
        if inline {
            match byte {
                b'\n' if self.pair => {
                    self.lexed.refused.get_or_insert_with(|| {
                        failure(
                            text,
                            at,
                            "a line break between a key and its value in an inline table"
                                .to_owned(),
                        )
                    });
                }
                b' ' | b'\t' | b'\n' | b'#' | b',' | b'}' | b'=' => {}
                _ => self.pair = self.key,
            }
        }
        match byte {
            b'#' => {
                let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
                self.lexed.comments.push((at..end, &text[at + 1..end]));
                return Ok(end);
            }
            b'"' | b'\'' => return Ok(string(text, at)),
            b'\n' if self.open.is_empty() => {
                self.key = true;
                self.dots = 0;
                self.level = self.header;
            }
            b',' if inline => {
                self.key = true;
                self.dots = 0;
            }
            b',' => self.level = self.base(),
            b'=' => {
                self.key = false;
                self.level = self.base() + self.dots;
            }
            b'.' if self.key => {
                self.dots += 1;
                if self.dots > DOTS {
                    return Err(failure(text, at, format!("a key of more than {DOTS} dots")));
                }
            }
            byte @ (b'[' | b'{' | b']' | b'}') => self.bracket(byte, at)?,
            _ => {}
        }
        Ok(at + 1)
    }

    /// Opens or closes a header, an array or an inline table.
    fn bracket(&mut self, byte: u8, at: usize) -> Result<(), ParseFailure> {
        let header = self.key && self.levels.is_empty();
        match byte {
            // A header opens no value, and its table nests by its parts,
            // and by one more for an array of tables.
            b'[' if header && self.open.len() < 2 => {
                self.tables = !self.open.is_empty();
                self.open.push(byte);
            }
            b']' if header && !self.open.is_empty() => {
                self.open.pop();
                if self.open.is_empty() {
                    self.header = 2 + self.dots + usize::from(self.tables);
                    if self.header > NESTING {
                        return Err(self.deeper(at));
                    }
                    self.key = false;
                }
            }
            b'[' | b'{' => {
                self.open.push(byte);
                self.level += 1;
                self.levels.push(self.level);
                if self.level > NESTING {
                    return Err(self.deeper(at));
                }
                if self.open.len() > DEPTH {
                    return Err(failure(
                        self.text,
                        at,
                        format!("arrays and inline tables nested deeper than {DEPTH}"),
                    ));
                }
                if byte == b'{' {
                    self.key = true;
                    self.dots = 0;
                }
            }
            // A value or a header ends here, and no key follows before a
            // comma of an inline table or the next line.
            _ => {
                self.open.pop();
                self.levels.pop();
                self.key = false;
            }
        }
        Ok(())
    }

    /// The level of the table that holds the next key or item.
    fn base(&self) -> usize {
        self.levels.last().copied().unwrap_or(self.header)
    }

    fn deeper(&self, at: usize) -> ParseFailure {
        failure(
            self.text,
            at,
            format!("tables and arrays nested deeper than {NESTING}"),
        )
    }
}

/// The end of the string that starts at `at`, after its closing quotes.
fn string(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let quote = bytes[at];
    let basic = quote == b'"';
    let delimiter = [quote; 3];
    let multiline = bytes[at..].starts_with(&delimiter);
    let mut next = at + if multiline { 3 } else { 1 };
    while next < bytes.len() {
        if basic && bytes[next] == b'\\' {
            next += 2;
        } else if multiline && bytes[next..].starts_with(&delimiter) {
            // Up to two quotes of the content can come before the closing
            // three.
            let mut end = next + 3;
            while end < next + 5 && bytes.get(end) == Some(&quote) {
                end += 1;
            }
            return end;
        } else if !multiline && bytes[next] == quote {
            return next + 1;
        } else {
            next += 1;
        }
    }
    bytes.len()
}

/// A failure at a byte of the text, with its line from 1.
fn failure(text: &str, at: usize, message: String) -> ParseFailure {
    let before = &text.as_bytes()[..at.min(text.len())];
    let line = before.split(|byte| *byte == b'\n').count();
    ParseFailure {
        line: u32::try_from(line).unwrap_or(u32::MAX),
        message,
    }
}

/// A value of a leaf: its kind, then its bytes.
fn tagged(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut value = Vec::with_capacity(bytes.len() + 1);
    value.push(kind);
    value.extend_from_slice(bytes);
    value
}

#[cfg(test)]
mod tests;
