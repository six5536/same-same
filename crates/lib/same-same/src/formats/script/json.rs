//! The reader of the JSON that oxc's `ESTree` serialisation writes: a tree of
//! nodes, each with its fields in the order of the serialisation and its
//! span apart.

use std::ops::Range;

/// A value of the serialised tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Value {
    Null,
    Bool(bool),
    /// A number, as the serialisation writes it, which is the ECMAScript
    /// string of its value, such as `1e+21`.
    Number(String),
    Str(Text),
    Array(Vec<Value>),
    Object(Object),
}

/// A string of the serialised tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Text {
    /// The string's value.
    Plain(String),
    /// A string that holds a lone surrogate, which no Rust string holds, by
    /// its escapes as the serialisation writes them.
    Escaped(String),
}

/// An object of the serialised tree: a node where it has a `type`, with the
/// span of its `start` and `end`, which leave its fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Object {
    pub fields: Vec<(String, Value)>,
    pub span: Option<Range<usize>>,
}

impl Object {
    /// The value of a field, or none.
    pub(super) fn get(&self, name: &str) -> Option<&Value> {
        self.fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value)
    }

    /// The value of a field, to change, or none.
    pub(super) fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        self.fields
            .iter_mut()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value)
    }

    /// The node's type, or none for an object that is no node.
    pub(super) fn kind(&self) -> Option<&str> {
        match self.get("type") {
            Some(Value::Str(Text::Plain(kind))) => Some(kind),
            _ => None,
        }
    }
}

impl Value {
    /// The object of a value, or none.
    pub(super) fn object(&self) -> Option<&Object> {
        match self {
            Value::Object(object) => Some(object),
            _ => None,
        }
    }

    /// The node's type, where the value is a node.
    pub(super) fn kind(&self) -> Option<&str> {
        self.object().and_then(Object::kind)
    }
}

/// How deep the reader nests arrays and objects. It bounds the recursion of
/// the reader, of the rules and of the stream that walk its tree, on the
/// reading thread's stack, and no script that formatters meet nests so deep.
const MAX_DEPTH: usize = 1000;

/// The tree of a text of JSON, or none where it isn't one value of JSON or
/// nests deeper than [`MAX_DEPTH`].
pub(super) fn parse(text: &str) -> Option<Value> {
    let mut reader = Reader {
        bytes: text.as_bytes(),
        at: 0,
        depth: 0,
    };
    let value = reader.value()?;
    reader.space();
    (reader.at == reader.bytes.len()).then_some(value)
}

struct Reader<'t> {
    bytes: &'t [u8],
    at: usize,
    depth: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.space();
        if self.bytes.get(self.at) == Some(&byte) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn word(&mut self, word: &str) -> bool {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Option<Value> {
        self.space();
        match self.bytes.get(self.at)? {
            b'{' | b'[' if self.depth == MAX_DEPTH => None,
            b'{' => self.nested(Reader::object),
            b'[' => self.nested(Reader::array),
            b'"' => self.string().map(Value::Str),
            b'n' => self.word("null").then_some(Value::Null),
            b't' => self.word("true").then_some(Value::Bool(true)),
            b'f' => self.word("false").then_some(Value::Bool(false)),
            _ => self.number(),
        }
    }

    fn nested(&mut self, read: fn(&mut Self) -> Option<Value>) -> Option<Value> {
        self.depth += 1;
        let value = read(self);
        self.depth -= 1;
        value
    }

    fn object(&mut self) -> Option<Value> {
        self.at += 1;
        let mut fields = Vec::new();
        let (mut start, mut end) = (None, None);
        if !self.eat(b'}') {
            loop {
                self.space();
                let Text::Plain(name) = self.string()? else {
                    return None;
                };
                if !self.eat(b':') {
                    return None;
                }
                let value = self.value()?;
                match (name.as_str(), &value) {
                    ("start", Value::Number(at)) => start = Some(at.parse().ok()?),
                    ("end", Value::Number(at)) => end = Some(at.parse().ok()?),
                    _ => fields.push((name, value)),
                }
                if self.eat(b'}') {
                    break;
                }
                if !self.eat(b',') {
                    return None;
                }
            }
        }
        let span = match (start, end) {
            (Some(start), Some(end)) => Some(start..end),
            _ => None,
        };
        Some(Value::Object(Object { fields, span }))
    }

    fn array(&mut self) -> Option<Value> {
        self.at += 1;
        let mut items = Vec::new();
        if !self.eat(b']') {
            loop {
                items.push(self.value()?);
                if self.eat(b']') {
                    break;
                }
                if !self.eat(b',') {
                    return None;
                }
            }
        }
        Some(Value::Array(items))
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E')
        }) {
            self.at += 1;
        }
        let number = std::str::from_utf8(&self.bytes[start..self.at]).ok()?;
        (!number.is_empty()).then(|| Value::Number(number.to_owned()))
    }

    /// A string, decoded, or by its escapes where it holds a lone
    /// surrogate.
    fn string(&mut self) -> Option<Text> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        self.at += 1;
        let start = self.at;
        let mut units: Vec<u16> = Vec::new();
        let mut plain = String::new();
        let mut lone = false;
        loop {
            let byte = *self.bytes.get(self.at)?;
            match byte {
                b'"' => break,
                b'\\' => {
                    self.at += 1;
                    let escape = *self.bytes.get(self.at)?;
                    self.at += 1;
                    let unit = match escape {
                        b'"' => u16::from(b'"'),
                        b'\\' => u16::from(b'\\'),
                        b'/' => u16::from(b'/'),
                        b'b' => 0x08,
                        b'f' => 0x0C,
                        b'n' => u16::from(b'\n'),
                        b'r' => u16::from(b'\r'),
                        b't' => u16::from(b'\t'),
                        b'u' => {
                            let hex =
                                std::str::from_utf8(self.bytes.get(self.at..self.at + 4)?).ok()?;
                            self.at += 4;
                            u16::from_str_radix(hex, 16).ok()?
                        }
                        _ => return None,
                    };
                    units.push(unit);
                }
                _ => {
                    // A run of characters up to the next escape or quote.
                    let run = self.at;
                    while self
                        .bytes
                        .get(self.at)
                        .is_some_and(|byte| *byte != b'"' && *byte != b'\\')
                    {
                        self.at += 1;
                    }
                    flush(&mut units, &mut plain, &mut lone);
                    plain.push_str(std::str::from_utf8(&self.bytes[run..self.at]).ok()?);
                }
            }
        }
        flush(&mut units, &mut plain, &mut lone);
        let raw = std::str::from_utf8(&self.bytes[start..self.at]).ok()?;
        self.at += 1;
        Some(if lone {
            Text::Escaped(raw.to_owned())
        } else {
            Text::Plain(plain)
        })
    }
}

/// Decodes the escaped units of a run into the string, and notes a lone
/// surrogate.
fn flush(units: &mut Vec<u16>, plain: &mut String, lone: &mut bool) {
    for decoded in char::decode_utf16(units.drain(..)) {
        match decoded {
            Ok(character) => plain.push(character),
            Err(_) => *lone = true,
        }
    }
}
