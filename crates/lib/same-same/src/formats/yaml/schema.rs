//! The values of YAML's scalars: how the core schema of YAML 1.2 resolves a
//! scalar, and the exact values of numbers, which the table of YAML 1.1
//! shares.

use std::fmt::Write;

// sokf:begin value
/// A scalar's value as one reader of YAML takes it. YAML 1.2 gives the first
/// six kinds; the readers of YAML 1.1 give the others too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Value {
    Null,
    Bool(bool),
    Int(Number),
    Float(Float),
    Str(String),
    /// A scalar of a tag outside the core schema, by its tag and its text.
    Tagged(String, String),
    /// A timestamp of YAML 1.1, by its text.
    Timestamp(String),
    /// The merge key `<<` of YAML 1.1.
    Merge,
    /// The key `=` of YAML 1.1, which names a mapping's default value.
    DefaultKey,
    /// A text that matches a type's expression but that the type's
    /// constructor can't read, such as `0x_`.
    Error,
    /// A scalar of a core tag that the table doesn't read as that tag, by its
    /// tag and its text as written.
    AsWritten(String, String),
}

/// A float: a finite number, an infinity or not-a-number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Float {
    Finite(Number),
    Infinity { negative: bool },
    NotANumber,
}

/// The exact value of a number: its sign, its decimal digits without leading
/// or trailing zeros, none for zero, and its decimal exponent. The sign of a
/// zero counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Number {
    negative: bool,
    digits: Vec<u8>,
    exponent: i64,
}
// sokf:end value

/// The key of a value that can equal any key.
pub(super) const WILD: &[u8] = b"*";

/// The tag of the core schema's types, before the type's name.
const CORE: &str = "tag:yaml.org,2002:";

/// Why a scalar has no value under the core schema.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Invalid(pub String);

// sokf-implements: FMT-5_AC-2
// sokf-implements: FMT-5_AC-14
/// The value of a plain scalar without a tag, as the core schema of YAML 1.2
/// resolves it.
pub(super) fn plain(text: &str) -> Result<Value, Invalid> {
    let resolved = null(text)
        .or_else(|| boolean(text))
        .map(Ok)
        .or_else(|| integer(text))
        .or_else(|| float(text));
    resolved.unwrap_or_else(|| Ok(Value::Str(text.to_owned())))
}

// sokf-implements: FMT-5_AC-1
/// The value of a scalar with a tag, the tag written in full, such as
/// `tag:yaml.org,2002:int`. `!` and `!!str` give a string, a core tag
/// reads the text by its type's forms, and any other tag keeps its text.
pub(super) fn tagged(text: &str, tag: &str) -> Result<Value, Invalid> {
    let invalid = || Invalid(format!("`{text}` is no value of the tag `{tag}`"));
    match tag.strip_prefix(CORE) {
        _ if tag == "!" => Ok(Value::Str(text.to_owned())),
        Some("str") => Ok(Value::Str(text.to_owned())),
        Some("null") => null(text).ok_or_else(invalid),
        Some("bool") => boolean(text).ok_or_else(invalid),
        Some("int") => integer(text).unwrap_or_else(|| Err(invalid())),
        Some("float") => match decimal(text, true) {
            Some(value) => value.map(|number| Value::Float(Float::Finite(number))),
            None => float(text).unwrap_or_else(|| Err(invalid())),
        },
        _ => Ok(Value::Tagged(tag.to_owned(), text.to_owned())),
    }
}

/// The core tag of a value of the core schema, such as `int`, or none.
pub(super) fn core_tag(tag: &str) -> Option<&str> {
    tag.strip_prefix(CORE)
        .filter(|name| ["null", "bool", "int", "float"].contains(name))
}

fn null(text: &str) -> Option<Value> {
    matches!(text, "" | "~" | "null" | "Null" | "NULL").then_some(Value::Null)
}

fn boolean(text: &str) -> Option<Value> {
    match text {
        "true" | "True" | "TRUE" => Some(Value::Bool(true)),
        "false" | "False" | "FALSE" => Some(Value::Bool(false)),
        _ => None,
    }
}

/// An integer of the core schema: decimal with a sign, `0o` octal or `0x`
/// hexadecimal.
fn integer(text: &str) -> Option<Result<Value, Invalid>> {
    let bytes = text.as_bytes();
    let (negative, unsigned) = sign(bytes);
    let number = if digits(unsigned, 10) {
        Number::decimal(negative, unsigned, b"", 0)
    } else if let Some(octal) = bytes.strip_prefix(b"0o").filter(|rest| digits(rest, 8)) {
        Some(Number::integer(false, 8, octal))
    } else {
        let hex = bytes.strip_prefix(b"0x").filter(|rest| digits(rest, 16))?;
        Some(Number::integer(false, 16, hex))
    };
    Some(number.map(Value::Int).ok_or_else(|| too_large(text)))
}

/// A float of the core schema: a decimal number with a dot or an exponent,
/// an infinity or not-a-number.
fn float(text: &str) -> Option<Result<Value, Invalid>> {
    let bytes = text.as_bytes();
    let (negative, unsigned) = sign(bytes);
    if matches!(unsigned, b".inf" | b".Inf" | b".INF") {
        return Some(Ok(Value::Float(Float::Infinity { negative })));
    }
    if matches!(bytes, b".nan" | b".NaN" | b".NAN") {
        return Some(Ok(Value::Float(Float::NotANumber)));
    }
    decimal(text, false).map(|number| number.map(|number| Value::Float(Float::Finite(number))))
}

/// A decimal number `[-+]? ( . [0-9]+ | [0-9]+ ( . [0-9]* )? ) ( [eE] [-+]?
/// [0-9]+ )?`, which needs a dot or an exponent unless `whole` allows
/// neither.
fn decimal(text: &str, whole: bool) -> Option<Result<Number, Invalid>> {
    let (negative, unsigned) = sign(text.as_bytes());
    let (mantissa, exponent) = match unsigned.iter().position(|b| matches!(b, b'e' | b'E')) {
        Some(at) => (&unsigned[..at], Some(&unsigned[at + 1..])),
        None => (unsigned, None),
    };
    let (integral, fraction) = match mantissa.iter().position(|b| *b == b'.') {
        Some(at) => (&mantissa[..at], Some(&mantissa[at + 1..])),
        None => (mantissa, None),
    };
    let fraction_ok = fraction.is_none_or(digits_or_none);
    let mantissa_ok = match fraction {
        Some(fraction) => {
            (digits(integral, 10) || integral.is_empty())
                && (!integral.is_empty() || !fraction.is_empty())
        }
        None => digits(integral, 10),
    };
    if !mantissa_ok || !fraction_ok || (!whole && fraction.is_none() && exponent.is_none()) {
        return None;
    }
    let exponent = match exponent {
        None => 0,
        Some(exponent) => {
            let (minus, digits_of) = sign(exponent);
            if !digits(digits_of, 10) {
                return None;
            }
            match exponent_value(minus, digits_of) {
                Some(exponent) => exponent,
                None => return Some(Err(too_large(text))),
            }
        }
    };
    Some(
        Number::decimal(negative, integral, fraction.unwrap_or_default(), exponent)
            .ok_or_else(|| too_large(text)),
    )
}

fn too_large(text: &str) -> Invalid {
    Invalid(format!("the exponent of `{text}` is too large"))
}

/// The value of an exponent's digits, or none beyond 64 bits.
pub(super) fn exponent_value(negative: bool, digits: &[u8]) -> Option<i64> {
    let mut value: i64 = 0;
    for digit in digits {
        value = value
            .checked_mul(10)?
            .checked_add(i64::from(digit - b'0'))?;
    }
    Some(if negative { -value } else { value })
}

/// A leading sign, whether it is `-`, and the rest.
pub(super) fn sign(bytes: &[u8]) -> (bool, &[u8]) {
    match bytes.first() {
        Some(b'-') => (true, &bytes[1..]),
        Some(b'+') => (false, &bytes[1..]),
        _ => (false, bytes),
    }
}

/// Whether `bytes` are one or more digits of `radix`.
pub(super) fn digits(bytes: &[u8], radix: u32) -> bool {
    !bytes.is_empty() && bytes.iter().all(|b| char::from(*b).is_digit(radix))
}

fn digits_or_none(bytes: &[u8]) -> bool {
    bytes.is_empty() || digits(bytes, 10)
}

// sokf-implements: FMT-5_AC-7
impl Number {
    /// The number of a decimal mantissa, as its integral and fractional
    /// digits, and an exponent, or none where the exponent passes 64 bits.
    pub(super) fn decimal(
        negative: bool,
        integral: &[u8],
        fraction: &[u8],
        exponent: i64,
    ) -> Option<Number> {
        let mut digits: Vec<u8> = integral.iter().chain(fraction).copied().collect();
        let mut exponent = exponent.checked_sub(i64::try_from(fraction.len()).ok()?)?;
        let leading = digits.iter().take_while(|b| **b == b'0').count();
        digits.drain(..leading);
        while digits.last() == Some(&b'0') {
            digits.pop();
            exponent = exponent.checked_add(1)?;
        }
        if digits.is_empty() {
            exponent = 0;
        }
        Some(Number {
            negative,
            digits,
            exponent,
        })
    }

    /// The number of an integer's digits in a radix up to 16.
    pub(super) fn integer(negative: bool, radix: u32, digits: &[u8]) -> Number {
        let mut big = Big::default();
        for digit in digits {
            big.mul_add(
                radix,
                char::from(*digit).to_digit(radix).unwrap_or_default(),
            );
        }
        big.number(negative)
    }

    fn encode(&self, out: &mut Vec<u8>) {
        out.push(if self.negative { b'-' } else { b'+' });
        out.extend_from_slice(&self.digits);
        out.push(b'e');
        out.extend_from_slice(self.exponent.to_string().as_bytes());
    }
}

/// An unsigned integer in limbs of nine decimal digits, the lowest first,
/// for integers in other radixes than ten.
#[derive(Default)]
pub(super) struct Big(Vec<u32>);

impl Big {
    const BASE: u64 = 1_000_000_000;

    /// Multiplies by `mul` and adds `add`.
    pub(super) fn mul_add(&mut self, mul: u32, add: u32) {
        let mut carry = u64::from(add);
        for limb in &mut self.0 {
            let value = u64::from(*limb) * u64::from(mul) + carry;
            *limb = u32::try_from(value % Big::BASE).unwrap_or_default();
            carry = value / Big::BASE;
        }
        while carry > 0 {
            self.0
                .push(u32::try_from(carry % Big::BASE).unwrap_or_default());
            carry /= Big::BASE;
        }
    }

    /// Whether the integer is zero.
    pub(super) fn is_zero(&self) -> bool {
        self.0.iter().all(|limb| *limb == 0)
    }

    /// The integer's decimal digits, `0` for zero.
    pub(super) fn digits(&self) -> Vec<u8> {
        let mut text = String::new();
        for (index, limb) in self.0.iter().rev().enumerate() {
            if index == 0 {
                text.push_str(&limb.to_string());
            } else {
                let _ = write!(text, "{limb:09}");
            }
        }
        if text.is_empty() {
            text.push('0');
        }
        text.into_bytes()
    }

    /// The number of the integer, with a sign.
    pub(super) fn number(&self, negative: bool) -> Number {
        Number::decimal(negative, &self.digits(), b"", 0).unwrap_or(Number {
            negative,
            digits: Vec::new(),
            exponent: 0,
        })
    }
}

impl Value {
    /// The value's key in a mapping as a reader of YAML 1.1 compares keys,
    /// or none for not-a-number, which equals no key. Python's readers take
    /// `true`, `1` and `1.0` for one key, and `0.0` and `-0.0`, so every
    /// number, and a boolean as 0 or 1, compares by its nearest `f64`, which
    /// joins every two numbers that Python joins; and any two timestamps
    /// count as one, because Python compares the instants that they name.
    /// A scalar of another tag keys as `*`, which can equal any key, because
    /// its reader's constructor decides its value, as `!!value` turns into a
    /// string. A text
    /// that the reader can't read has no key.
    pub(super) fn key(&self) -> Option<Vec<u8>> {
        let number = |value: f64| {
            let value = if value == 0.0 { 0.0 } else { value };
            let mut key = b"n".to_vec();
            key.extend_from_slice(&value.to_bits().to_le_bytes());
            key
        };
        Some(match self {
            Value::Bool(value) => number(if *value { 1.0 } else { 0.0 }),
            Value::Int(value) | Value::Float(Float::Finite(value)) => number(value.to_f64()),
            Value::Float(Float::Infinity { negative }) => number(if *negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }),
            Value::Float(Float::NotANumber) | Value::Error => return None,
            Value::Tagged(..) | Value::AsWritten(..) => WILD.to_vec(),
            Value::Timestamp(_) => b"T".to_vec(),
            other => other.encode(),
        })
    }

    /// Whether the value's key is its encoding.
    pub(super) fn keys_as_its_encoding(&self) -> bool {
        matches!(
            self,
            Value::Null | Value::Str(_) | Value::Merge | Value::DefaultKey
        )
    }

    /// The value's encoding, which no other value shares.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Value::Null => out.push(b'z'),
            Value::Bool(value) => out.extend_from_slice(if *value { b"b1" } else { b"b0" }),
            Value::Int(number) => {
                out.push(b'i');
                number.encode(&mut out);
            }
            Value::Float(float) => {
                out.push(b'f');
                match float {
                    Float::Finite(number) => number.encode(&mut out),
                    Float::Infinity { negative } => {
                        out.extend_from_slice(if *negative { b"-inf" } else { b"+inf" });
                    }
                    Float::NotANumber => out.extend_from_slice(b"nan"),
                }
            }
            Value::Str(text) => {
                out.push(b's');
                out.extend_from_slice(text.as_bytes());
            }
            Value::Tagged(tag, text) => encode_tagged(b't', tag, text, &mut out),
            Value::AsWritten(tag, text) => encode_tagged(b'w', tag, text, &mut out),
            Value::Timestamp(text) => {
                out.push(b'T');
                out.extend_from_slice(text.as_bytes());
            }
            Value::Merge => out.push(b'<'),
            Value::DefaultKey => out.push(b'='),
            Value::Error => out.push(b'!'),
        }
        out
    }
}

fn encode_tagged(kind: u8, tag: &str, text: &str, out: &mut Vec<u8>) {
    out.push(kind);
    out.extend_from_slice(&(tag.len() as u64).to_le_bytes());
    out.extend_from_slice(tag.as_bytes());
    out.extend_from_slice(text.as_bytes());
}

impl Number {
    /// The exact value of an `f64` that is finite, through its shortest
    /// text, which reads back to it.
    pub(super) fn from_f64(value: f64) -> Number {
        let text = format!("{value:e}");
        let (negative, unsigned) = sign(text.as_bytes());
        let (mantissa, exponent) = unsigned
            .iter()
            .position(|b| *b == b'e')
            .map_or((unsigned, &b"0"[..]), |at| {
                (&unsigned[..at], &unsigned[at + 1..])
            });
        let (integral, fraction) = mantissa
            .iter()
            .position(|b| *b == b'.')
            .map_or((mantissa, &b""[..]), |at| {
                (&mantissa[..at], &mantissa[at + 1..])
            });
        let (minus, digits) = sign(exponent);
        let exponent = exponent_value(minus, digits).unwrap_or_default();
        Number::decimal(negative, integral, fraction, exponent).unwrap_or(Number {
            negative,
            digits: Vec::new(),
            exponent: 0,
        })
    }

    /// Whether the number is zero.
    pub(super) fn is_zero(&self) -> bool {
        self.digits.is_empty()
    }

    /// The same number with another sign.
    #[must_use]
    pub(super) fn with_sign(mut self, negative: bool) -> Number {
        self.negative = negative;
        self
    }

    /// The nearest `f64`.
    pub(super) fn to_f64(&self) -> f64 {
        let sign = if self.negative { "-" } else { "" };
        let digits = if self.digits.is_empty() {
            "0"
        } else {
            std::str::from_utf8(&self.digits).unwrap_or("0")
        };
        format!("{sign}{digits}e{}", self.exponent)
            .parse()
            .unwrap_or(f64::NAN)
    }
}

#[cfg(test)]
impl Number {
    /// The decimal text of an integer, such as `-80`.
    pub(super) fn integer_text(&self) -> String {
        let sign = if self.negative { "-" } else { "" };
        if self.digits.is_empty() {
            return format!("{sign}0");
        }
        let zeros = usize::try_from(self.exponent).unwrap_or_default();
        format!(
            "{sign}{}{}",
            String::from_utf8_lossy(&self.digits),
            "0".repeat(zeros)
        )
    }
}

#[cfg(test)]
mod tests;
