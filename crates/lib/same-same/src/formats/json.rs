//! The reader of JSON and of JSON with comments, through jsonc-parser.
//!
//! The reader takes the comments and trailing commas of JSON with comments
//! in both formats, and refuses everything else that RFC 8259 refuses, and
//! an escape of a lone surrogate, which jsonc-parser refuses. It
//! writes an object as an `Open`, each member as the leaf of its key and the
//! tokens of its value, and a `Close`, so that the canonical form sorts the
//! members of a group of `key-order` with their values and their comments.

use std::ops::Range;

use jsonc_parser::{
    CollectOptions, CommentCollectionStrategy, ParseOptions,
    ast::{Array, Object, ObjectPropName, StringLit, Value},
    common::{self, Ranged},
    tokens::{Token as Lexeme, TokenAndRange},
};

use crate::{
    Format, Named, Rules,
    reader::{FenceFormats, ParseFailure, Reader},
    stream::{Kind, Stream, Token},
};

/// The version of the rules of JSON and of JSON with comments.
const VERSION: u16 = 2;

/// The first byte of the value of each kind of token, so that no two kinds
/// share a value.
const OBJECT: u8 = b'o';
const ARRAY: u8 = b'a';
const KEY: u8 = b'k';
const STRING: u8 = b's';
const NUMBER: u8 = b'n';
const BOOLEAN: u8 = b'b';
const NULL: u8 = b'z';
const TRAILING_COMMA: u8 = b',';

/// The reader of one of the two formats.
struct Json {
    format: Format,
}

static JSON: Json = Json {
    format: Format::Json,
};
static JSONC: Json = Json {
    format: Format::Jsonc,
};

/// The reader of the format, or none for a format that isn't JSON.
pub(crate) fn reader(format: Format) -> Option<&'static dyn Reader> {
    match format {
        Format::Json => Some(&JSON),
        Format::Jsonc => Some(&JSONC),
        _ => None,
    }
}

impl Reader for Json {
    fn rules(&self, _fences: FenceFormats) -> Rules {
        Rules::new(self.format, VERSION)
    }

    fn read(
        &self,
        text: &str,
        _fragment: bool,
        _fences: FenceFormats,
    ) -> Result<Stream, ParseFailure> {
        read(text, self.format == Format::Json)
    }
}

// sokf-implements: FMT-3_AC-2
// sokf-implements: FMT-8_AC-2
/// The options of the parser: the comments and trailing commas of JSON with
/// comments, and none of its other extensions, which RFC 8259 refuses.
fn options() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

/// The stream of a prepared text, which `strict` reads as a file of strict
/// JSON, whose trailing commas count.
fn read(text: &str, strict: bool) -> Result<Stream, ParseFailure> {
    let collect = CollectOptions {
        comments: CommentCollectionStrategy::AsTokens,
        tokens: true,
    };
    let parsed = jsonc_parser::parse_to_ast(text, &collect, &options())
        .map_err(|error| failure(text, error.range().start, error.kind().to_string()))?;
    let lexemes = parsed.tokens.unwrap_or_default();
    gaps(text, &lexemes)?;
    // sokf-implements: FMT-3_AC-13
    let Some(value) = parsed.value else {
        return Err(failure(text, text.len(), "the text holds no JSON value"));
    };
    let mut walk = Walk {
        text,
        strict,
        commas: lexemes
            .iter()
            .filter(|lexeme| lexeme.token == Lexeme::Comma)
            .map(|lexeme| lexeme.range.start)
            .collect(),
        stream: Stream::new(),
    };
    walk.value(&value)?;
    let mut stream = walk.stream;
    comments(&mut stream, text, &lexemes);
    Ok(stream)
}

// sokf-implements: FMT-8_AC-2
/// Fails where a gap between two tokens, or before the first or after the
/// last, holds anything but the four characters of whitespace of RFC 8259,
/// which the parser widens to every whitespace of Unicode.
fn gaps(text: &str, lexemes: &[TokenAndRange<'_>]) -> Result<(), ParseFailure> {
    let mut start = 0;
    let ranges = lexemes
        .iter()
        .map(|lexeme| lexeme.range.start..lexeme.range.end)
        .chain(std::iter::once(text.len()..text.len()));
    for range in ranges {
        if let Some(at) = text
            .get(start..range.start)
            .and_then(|gap| gap.find(|c: char| !matches!(c, ' ' | '\t' | '\n' | '\r')))
        {
            return Err(failure(
                text,
                start + at,
                "a character between tokens that JSON doesn't read as whitespace",
            ));
        }
        start = range.end;
    }
    Ok(())
}

/// The walk of a parsed tree into its stream.
struct Walk<'t> {
    text: &'t str,
    strict: bool,
    /// The offset of each comma of the text, in order.
    commas: Vec<usize>,
    stream: Stream,
}

impl Walk<'_> {
    // sokf-implements: FMT-3_AC-8
    fn value(&mut self, value: &Value<'_>) -> Result<(), ParseFailure> {
        match value {
            Value::Object(object) => self.object(object),
            Value::Array(array) => self.array(array),
            Value::StringLit(string) => {
                let value = self.string(string, STRING)?;
                self.stream.leaf(&value, span(string.range));
                Ok(())
            }
            Value::NumberLit(number) => {
                let start = number.range.start;
                let value =
                    self::number(number.value).map_err(|why| failure(self.text, start, why))?;
                self.stream.leaf(&value, span(number.range));
                Ok(())
            }
            Value::BooleanLit(boolean) => {
                self.stream
                    .leaf(&[BOOLEAN, u8::from(boolean.value)], span(boolean.range));
                Ok(())
            }
            Value::NullKeyword(null) => {
                self.stream.leaf(&[NULL], span(null.range));
                Ok(())
            }
        }
    }

    // sokf-implements: FMT-3_AC-5
    // sokf-implements: FMT-3_AC-9
    // sokf-implements: FMT-3_AC-14
    /// An object, with its members in a list of the reader's own in the
    /// order of the text, as a group of `key-order` where no two keys are
    /// equal.
    fn object(&mut self, object: &Object<'_>) -> Result<(), ParseFailure> {
        let range = span(object.range);
        self.stream.open(&[OBJECT], range.clone());
        let mut children = Vec::with_capacity(object.properties.len());
        let mut keys = Vec::with_capacity(object.properties.len());
        for member in &object.properties {
            let start = self.stream.len();
            let ObjectPropName::String(key) = &member.name else {
                return Err(failure(
                    self.text,
                    member.range.start,
                    "a key that isn't a string",
                ));
            };
            let value = self.string(key, KEY)?;
            self.stream.leaf(&value, span(key.range));
            keys.push(key.value.as_ref());
            self.value(&member.value)?;
            children.push(start..self.stream.len());
        }
        let last = object.properties.last().map(|member| member.range.end);
        self.trailing_comma(last, range.end);
        keys.sort_unstable();
        let unique = keys.windows(2).all(|pair| pair[0] != pair[1]);
        if children.len() > 1 && unique {
            self.stream.group(Named::KeyOrder, children, range.clone());
        }
        self.stream.close(range.end - 1..range.end);
        Ok(())
    }

    // sokf-implements: FMT-3_AC-6
    /// An array, whose items keep their order.
    fn array(&mut self, array: &Array<'_>) -> Result<(), ParseFailure> {
        let range = span(array.range);
        self.stream.open(&[ARRAY], range.clone());
        for item in &array.elements {
            self.value(item)?;
        }
        let last = array.elements.last().map(Ranged::end);
        self.trailing_comma(last, range.end);
        self.stream.close(range.end - 1..range.end);
        Ok(())
    }

    // sokf-implements: FMT-3_AC-12
    /// Writes the trailing comma of a container of strict JSON, between the
    /// end of its last child and its closing bracket, as a leaf of the
    /// container. A comma there can only be the trailing comma.
    fn trailing_comma(&mut self, last: Option<usize>, end: usize) {
        // sokf-implements: FMT-3_AC-4
        if !self.strict {
            return;
        }
        let Some(last) = last else { return };
        let at = self.commas.partition_point(|comma| *comma < last);
        if let Some(comma) = self.commas.get(at).filter(|comma| **comma < end) {
            self.stream.leaf(&[TRAILING_COMMA], *comma..*comma + 1);
        }
    }

    // sokf-implements: FMT-3_AC-3
    /// The value of a string after its escapes, which the parser decodes,
    /// behind the byte of its kind. A raw control character, which RFC 8259
    /// refuses and the parser takes, fails.
    fn string(&self, string: &StringLit<'_>, kind: u8) -> Result<Vec<u8>, ParseFailure> {
        let raw = &self.text.as_bytes()[string.range.start..string.range.end];
        if let Some(at) = raw.iter().position(|byte| *byte < 0x20) {
            return Err(failure(
                self.text,
                string.range.start + at,
                "a control character in a string that isn't escaped",
            ));
        }
        let mut value = Vec::with_capacity(string.value.len() + 1);
        value.push(kind);
        value.extend_from_slice(string.value.as_bytes());
        Ok(value)
    }
}

/// Why a number doesn't parse.
const GRAMMAR: &str = "a number that JSON's grammar refuses";
const EXPONENT: &str = "a number whose exponent is beyond 64 bits";

// sokf-implements: FMT-3_AC-7
/// The value of a number: whether it is written as a whole number, with no
/// fraction and no exponent, its sign, its decimal exponent, and its digits
/// without leading or trailing zeros, so that two numbers have one value
/// exactly where their exact decimal values, their signs and their wholeness
/// are equal. It fails for a text outside RFC 8259's grammar of a number, and
/// for a number other than zero whose exponent is beyond 64 bits.
fn number(text: &str) -> Result<Vec<u8>, &'static str> {
    let bytes = text.as_bytes();
    let digits_from = |at: usize| {
        at + bytes
            .get(at..)
            .unwrap_or_default()
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let negative = bytes.first() == Some(&b'-');
    let mut at = usize::from(negative);
    let integer = &text[at..digits_from(at)];
    if integer.is_empty() || (integer.len() > 1 && integer.starts_with('0')) {
        return Err(GRAMMAR);
    }
    at += integer.len();
    let mut fraction = "";
    if bytes.get(at) == Some(&b'.') {
        fraction = &text[at + 1..digits_from(at + 1)];
        if fraction.is_empty() {
            return Err(GRAMMAR);
        }
        at += 1 + fraction.len();
    }
    let written = matches!(bytes.get(at), Some(b'e' | b'E'));
    let mut exponent = String::new();
    if written {
        at += 1;
        if bytes.get(at) == Some(&b'-') {
            exponent.push('-');
        }
        if matches!(bytes.get(at), Some(b'-' | b'+')) {
            at += 1;
        }
        let digits = &text[at..digits_from(at)];
        if digits.is_empty() {
            return Err(GRAMMAR);
        }
        at += digits.len();
        exponent.push_str(digits);
    }
    if at != bytes.len() {
        return Err(GRAMMAR);
    }
    let whole = fraction.is_empty() && !written;
    let mut digits = String::with_capacity(integer.len() + fraction.len());
    digits.push_str(integer);
    digits.push_str(fraction);
    let significant = digits.trim_start_matches('0');
    let trimmed = significant.trim_end_matches('0');
    // A zero has the exponent 0, whatever its spelling.
    let exponent: i64 = if trimmed.is_empty() {
        0
    } else {
        let written: i64 = if exponent.is_empty() {
            0
        } else {
            exponent.parse().map_err(|_| EXPONENT)?
        };
        let fraction = i64::try_from(fraction.len()).map_err(|_| EXPONENT)?;
        let zeros = i64::try_from(significant.len() - trimmed.len()).map_err(|_| EXPONENT)?;
        written
            .checked_sub(fraction)
            .and_then(|exponent| exponent.checked_add(zeros))
            .ok_or(EXPONENT)?
    };
    let mut value = Vec::with_capacity(11 + trimmed.len());
    value.extend_from_slice(&[NUMBER, u8::from(whole), u8::from(negative)]);
    value.extend_from_slice(&exponent.to_le_bytes());
    value.extend_from_slice(trimmed.as_bytes());
    Ok(value)
}

// sokf-implements: FMT-1_AC-5
// sokf-implements: FMT-1_AC-6
// sokf-implements: FMT-3_AC-10
// sokf-implements: FMT-3_AC-11
// sokf-implements: FMT-3_AC-15
/// Adds each comment of the text, anchored to the token that it trails, or
/// else to the next token of its container, or else to the container's
/// `Close`, or at the top level to the end of the text. A comment trails the
/// token before it where that token lies in its container, ends on the line
/// where the comment starts, and no token of the container starts on the
/// line where the comment ends.
fn comments(stream: &mut Stream, text: &str, lexemes: &[TokenAndRange<'_>]) {
    // For each container that holds the sweep, the last token that ended in
    // it; the first is the top level.
    let lines = Lines::new(text, true);
    let mut ended: Vec<Option<usize>> = vec![None];
    let mut next = 0;
    let mut anchored = Vec::new();
    for lexeme in lexemes {
        let comment = match lexeme.token {
            Lexeme::CommentLine(inner) => format!("// {inner}"),
            Lexeme::CommentBlock(inner) => format!("/* {}", block(inner)),
            _ => continue,
        };
        let range = span(lexeme.range);
        while let Some(token) = stream.tokens.get(next)
            && token.span.start < range.start
        {
            if token.kind == Kind::Open {
                ended.push(None);
            } else if !is_trailing_comma(token) {
                if token.kind == Kind::Close {
                    ended.pop();
                }
                if let Some(last) = ended.last_mut() {
                    *last = Some(next);
                }
            }
            next += 1;
        }
        // A trailing comma of strict JSON is no node, so a comment before it
        // still trails the value before it, or anchors to the `Close`.
        let mut following = next;
        while stream.tokens.get(following).is_some_and(is_trailing_comma) {
            following += 1;
        }
        let in_container = stream
            .tokens
            .get(following)
            .filter(|token| token.kind != Kind::Close);
        let trails = ended.last().copied().flatten().filter(|before| {
            lines.of(stream.tokens[*before].span.end) == lines.of(range.start)
                && in_container.is_none_or(|token| lines.of(token.span.start) > lines.of(range.end))
        });
        anchored.push((comment, trails, following, range));
    }
    for (comment, trails, following, range) in anchored {
        match trails {
            Some(before) => stream.trailing_comment(&comment, before, range),
            None => stream.comment(&comment, following, range),
        }
    }
}

/// Whether a token is the trailing comma of a container of strict JSON.
fn is_trailing_comma(token: &Token) -> bool {
    token.kind == Kind::Leaf && *token.value == [TRAILING_COMMA]
}

// sokf-implements: FMT-1_AC-7
/// The text of a block comment between its markers, with the leading `*` of
/// each line after the first, past its spaces and tabs, dropped; the stream
/// reads each run of spaces, tabs and line breaks as one space. The first
/// line keeps its `*`, which a person wrote after the `/*`, such as that of
/// `/** a */`.
fn block(inner: &str) -> String {
    inner
        .split(['\n', '\r'])
        .enumerate()
        .map(|(index, line)| {
            let line = line.trim_start_matches([' ', '\t']);
            match index {
                0 => line,
                _ => line.strip_prefix('*').unwrap_or(line),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The offsets of the ends of the lines of a text, at each line feed and,
/// where `returns` says so, at each carriage return, which ends a line
/// comment as a line feed does.
struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str, returns: bool) -> Lines {
        Lines(
            text.bytes()
                .enumerate()
                .filter(|(_, byte)| *byte == b'\n' || (returns && *byte == b'\r'))
                .map(|(at, _)| at)
                .collect(),
        )
    }

    /// The line, from 1, that holds an offset of the text.
    fn of(&self, offset: usize) -> usize {
        self.0.partition_point(|feed| *feed < offset) + 1
    }
}

/// The failure of a text at an offset.
fn failure(text: &str, offset: usize, message: impl Into<String>) -> ParseFailure {
    ParseFailure {
        line: u32::try_from(Lines::new(text, false).of(offset)).unwrap_or(u32::MAX),
        message: message.into(),
    }
}

fn span(range: common::Range) -> Range<usize> {
    range.start..range.end
}

#[cfg(test)]
mod tests;
