//! The table of YAML 1.1's implicit types, under each of three references:
//! the type repository of YAML 1.1, `PyYAML` and `ruamel.yaml` in its mode for
//! YAML 1.1. A reader of YAML 1.1 resolves a plain scalar by these types,
//! where YAML 1.2's core schema reads many of the same texts as strings.

use crate::formats::yaml::schema::{self, Big, Float, Number, Value};

// sokf:begin references
/// A reference of how a reader of YAML 1.1 takes a plain scalar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reference {
    /// The type repository of YAML 1.1, at <https://yaml.org/type/>.
    Repository,
    /// `PyYAML`'s resolver and safe constructor.
    PyYaml,
    /// `ruamel.yaml`'s resolver and safe constructor for YAML 1.1.
    Ruamel,
}

/// Every reference, in the order of the readings of a mark.
pub(super) const REFERENCES: [Reference; 3] =
    [Reference::Repository, Reference::PyYaml, Reference::Ruamel];
// sokf:end references

/// Whether any reference can read a plain scalar otherwise than as a
/// string: whether it is empty or starts as one of the types' expressions
/// does.
pub(super) fn can_match(text: &str) -> bool {
    text.bytes()
        .next()
        .is_none_or(|first| b"-+.0123456789<=~yYnNtTfFoO".contains(&first))
}

// sokf-implements: FMT-5_AC-15
/// The value that a reference reads for a plain scalar without a tag.
pub(super) fn plain(reference: Reference, text: &str) -> Value {
    let s = text.as_bytes();
    if is_bool(reference, s) {
        let value = matches!(
            text.to_ascii_lowercase().as_str(),
            "yes" | "true" | "on" | "y"
        );
        return Value::Bool(value);
    }
    if is_float(reference, s) {
        return float(s);
    }
    if is_int(reference, s) {
        return integer(s);
    }
    match s {
        b"<<" => Value::Merge,
        b"" | b"~" | b"null" | b"Null" | b"NULL" => Value::Null,
        _ if is_timestamp(reference, s) => Value::Timestamp(text.to_owned()),
        b"=" => Value::DefaultKey,
        _ => Value::Str(text.to_owned()),
    }
}

/// The value that a reference reads for a scalar of a core tag, such as
/// `int`. The type repository takes only a text that the table reads as
/// that tag; `PyYAML` and `ruamel.yaml` run the tag's constructor on any
/// text. A text that the reference doesn't read as the tag reads as its tag
/// and text as written, so that every change of it counts.
pub(super) fn tagged(reference: Reference, text: &str, core: &str) -> Value {
    let value = if reference == Reference::Repository {
        plain(reference, text)
    } else {
        construct(reference, text, core)
    };
    let same_tag = matches!(
        (core, &value),
        ("null", Value::Null)
            | ("bool", Value::Bool(_))
            | ("int", Value::Int(_))
            | ("float", Value::Float(_))
    );
    if same_tag {
        value
    } else {
        Value::AsWritten(core.to_owned(), text.to_owned())
    }
}

/// The value of a reader's constructor of a core tag for any text.
fn construct(reference: Reference, text: &str, core: &str) -> Value {
    let s = text.as_bytes();
    match core {
        "null" => Value::Null,
        "bool" if is_bool(reference, s) => plain(reference, text),
        "int" => {
            let cleaned: Vec<u8> = s.iter().copied().filter(|b| *b != b'_').collect();
            let (negative, unsigned) = schema::sign(&cleaned);
            // Python's `int(text, 8)` takes a prefix `0o` or `0O`.
            match unsigned
                .strip_prefix(b"0o")
                .or_else(|| unsigned.strip_prefix(b"0O"))
            {
                Some(octal) if schema::digits(octal, 8) => {
                    let number = Number::integer(false, 8, octal);
                    Value::Int(if number.is_zero() {
                        number
                    } else {
                        number.with_sign(negative)
                    })
                }
                _ => integer(s),
            }
        }
        "float" => float(s),
        _ => Value::Error,
    }
}

// --- The expressions of each type.

fn is_bool(reference: Reference, s: &[u8]) -> bool {
    let both = matches!(
        s,
        b"yes"
            | b"Yes"
            | b"YES"
            | b"no"
            | b"No"
            | b"NO"
            | b"true"
            | b"True"
            | b"TRUE"
            | b"false"
            | b"False"
            | b"FALSE"
            | b"on"
            | b"On"
            | b"ON"
            | b"off"
            | b"Off"
            | b"OFF"
    );
    both || (reference != Reference::PyYaml && matches!(s, b"y" | b"Y" | b"n" | b"N"))
}

fn is_float(reference: Reference, s: &[u8]) -> bool {
    if sexagesimal(s, false) || infinity_or_nan(s) {
        return true;
    }
    match reference {
        // [-+]?([0-9][0-9_]*)?\.[0-9.]*([eE][-+][0-9]+)?
        Reference::Repository => {
            let rest = skip_digits_start(unsign(s));
            rest.strip_prefix(b".").is_some_and(|rest| {
                exponent_end(skip(rest, |b| b.is_ascii_digit() || b == b'.'), true)
            })
        }
        // [-+]?[0-9][0-9_]*\.[0-9_]*([eE][-+][0-9]+)?
        // |\.[0-9][0-9_]*([eE][-+][0-9]+)?
        Reference::PyYaml => {
            dotted(unsign(s), true)
                || s.strip_prefix(b".").is_some_and(|rest| {
                    rest.first().is_some_and(u8::is_ascii_digit)
                        && exponent_end(skip(rest, digit_or_underscore), true)
                })
        }
        // [-+]?[0-9][0-9_]*\.[0-9_]*([eE][-+]?[0-9]+)?
        // |[-+]?[0-9][0-9_]*[eE][-+]?[0-9]+
        // |\.[0-9_]+([eE][-+][0-9]+)?
        Reference::Ruamel => {
            let unsigned = unsign(s);
            dotted(unsigned, false)
                || (unsigned.first().is_some_and(u8::is_ascii_digit) && {
                    let rest = skip(unsigned, digit_or_underscore);
                    matches!(rest.first(), Some(b'e' | b'E')) && exponent_end(rest, false)
                })
                || s.strip_prefix(b".").is_some_and(|rest| {
                    !rest.is_empty()
                        && rest.first().is_some_and(|b| digit_or_underscore(*b))
                        && exponent_end(skip(rest, digit_or_underscore), true)
                })
        }
    }
}

/// `[0-9][0-9_]*\.[0-9_]*` and an exponent, whose sign `signed` requires.
fn dotted(s: &[u8], signed: bool) -> bool {
    s.first().is_some_and(u8::is_ascii_digit)
        && skip(s, digit_or_underscore)
            .strip_prefix(b".")
            .is_some_and(|rest| exponent_end(skip(rest, digit_or_underscore), signed))
}

/// `[-+]?\.(inf|Inf|INF)|\.(nan|NaN|NAN)`.
fn infinity_or_nan(s: &[u8]) -> bool {
    matches!(unsign(s), b".inf" | b".Inf" | b".INF") || matches!(s, b".nan" | b".NaN" | b".NAN")
}

fn is_int(reference: Reference, s: &[u8]) -> bool {
    let unsigned = unsign(s);
    if reference == Reference::Ruamel {
        // `ruamel.yaml` tries the expression only on a text that starts with
        // a sign or a digit, and takes `0?[0-7_]+` for octal.
        if !s
            .first()
            .is_some_and(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+'))
        {
            return false;
        }
        let octal = unsigned.strip_prefix(b"0").unwrap_or(unsigned);
        if !octal.is_empty() && octal.iter().all(|b| matches!(b, b'0'..=b'7' | b'_')) {
            return true;
        }
    }
    let prefixed = |prefix: &[u8], ok: fn(&u8) -> bool| {
        unsigned
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && rest.iter().all(ok))
    };
    prefixed(b"0b", |b| matches!(b, b'0' | b'1' | b'_'))
        || prefixed(b"0", |b| matches!(b, b'0'..=b'7' | b'_'))
        || unsigned == b"0"
        || (matches!(unsigned.first(), Some(b'1'..=b'9'))
            && unsigned.iter().all(|b| digit_or_underscore(*b)))
        || prefixed(b"0x", |b| b.is_ascii_hexdigit() || *b == b'_')
        || sexagesimal(s, true)
}

/// `[-+]?[1-9][0-9_]*(:[0-5]?[0-9])+` for an integer, and
/// `[-+]?[0-9][0-9_]*(:[0-5]?[0-9])+\.[0-9_]*` for a float.
fn sexagesimal(s: &[u8], integer: bool) -> bool {
    let unsigned = unsign(s);
    let first = if integer { b'1' } else { b'0' };
    if !unsigned.first().is_some_and(|b| (first..=b'9').contains(b)) {
        return false;
    }
    let mut rest = skip(unsigned, digit_or_underscore);
    let mut parts = 0;
    while let Some(after) = rest.strip_prefix(b":") {
        let two = after.len() >= 2 && matches!(after[0], b'0'..=b'5') && after[1].is_ascii_digit();
        let one = after.first().is_some_and(u8::is_ascii_digit);
        rest = match (two, one) {
            (true, _) => &after[2..],
            (false, true) => &after[1..],
            (false, false) => return false,
        };
        parts += 1;
    }
    if parts == 0 {
        return false;
    }
    if integer {
        rest.is_empty()
    } else {
        rest.strip_prefix(b".")
            .is_some_and(|rest| rest.iter().all(|b| digit_or_underscore(*b)))
    }
}

/// A timestamp: `yyyy-mm-dd`, or a date and a time with an optional
/// fraction and zone. The repository allows spaces only before `Z`, and the
/// readers before an offset too.
fn is_timestamp(reference: Reference, s: &[u8]) -> bool {
    let date_only = s.len() == 10
        && s.iter().enumerate().all(|(at, b)| {
            if at == 4 || at == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    date_only || date_time(reference, s)
}

fn date_time(reference: Reference, s: &[u8]) -> bool {
    let Some(rest) = fixed_digits(s, 4).and_then(|rest| rest.strip_prefix(b"-")) else {
        return false;
    };
    let Some(rest) = one_or_two_digits(rest).and_then(|rest| rest.strip_prefix(b"-")) else {
        return false;
    };
    let Some(rest) = one_or_two_digits(rest) else {
        return false;
    };
    let rest = match rest.first() {
        Some(b'T' | b't') => &rest[1..],
        Some(b' ' | b'\t') => skip(rest, |b| matches!(b, b' ' | b'\t')),
        _ => return false,
    };
    let Some(rest) = one_or_two_digits(rest)
        .and_then(|rest| rest.strip_prefix(b":"))
        .and_then(|rest| fixed_digits(rest, 2))
        .and_then(|rest| rest.strip_prefix(b":"))
        .and_then(|rest| fixed_digits(rest, 2))
    else {
        return false;
    };
    let rest = match rest.strip_prefix(b".") {
        Some(rest) => skip(rest, |b| b.is_ascii_digit()),
        None => rest,
    };
    let spaced = skip(rest, |b| matches!(b, b' ' | b'\t'));
    if rest.is_empty() || spaced == b"Z" {
        return true;
    }
    let zone = if reference == Reference::Repository {
        rest
    } else {
        spaced
    };
    let Some(after) = zone
        .strip_prefix(b"-")
        .or_else(|| zone.strip_prefix(b"+"))
        .and_then(one_or_two_digits)
    else {
        return false;
    };
    after.is_empty()
        || after
            .strip_prefix(b":")
            .and_then(|minutes| fixed_digits(minutes, 2))
            .is_some_and(<[u8]>::is_empty)
}

// --- The constructors.

// sokf-implements: FMT-5_AC-13
/// The integer that `PyYAML`'s and `ruamel.yaml`'s constructor read: `_`
/// dropped, then a base by the prefix, and no sign on a zero.
fn integer(s: &[u8]) -> Value {
    let cleaned: Vec<u8> = s.iter().copied().filter(|b| *b != b'_').collect();
    let (negative, digits) = schema::sign(&cleaned);
    let mut big = Big::default();
    let (radix, body): (u32, &[u8]) = if digits == b"0" {
        (10, b"0")
    } else if let Some(body) = digits.strip_prefix(b"0b") {
        (2, body)
    } else if let Some(body) = digits.strip_prefix(b"0x") {
        (16, body)
    } else if digits.first() == Some(&b'0') {
        (8, digits)
    } else if digits.contains(&b':') {
        for (index, part) in digits.split(|b| *b == b':').enumerate() {
            if index == 0 && schema::digits(part, 10) {
                for digit in part {
                    big.mul_add(10, u32::from(digit - b'0'));
                }
            } else if let Some(value) = small(part).filter(|_| index > 0) {
                big.mul_add(60, value);
            } else {
                return Value::Error;
            }
        }
        return Value::Int(big.number(negative && !big.is_zero()));
    } else {
        (10, digits)
    };
    if !schema::digits(body, radix) {
        return Value::Error;
    }
    for digit in body {
        big.mul_add(
            radix,
            char::from(*digit).to_digit(radix).unwrap_or_default(),
        );
    }
    Value::Int(big.number(negative && !big.is_zero()))
}

/// The float that `PyYAML`'s and `ruamel.yaml`'s constructor read: `_`
/// dropped, then an infinity, not-a-number, base 60 summed part by part in
/// floating point as Python sums it, or Python's `float`, as the exact value
/// of its text.
fn float(s: &[u8]) -> Value {
    let cleaned: Vec<u8> = s
        .iter()
        .filter(|b| **b != b'_')
        .map(u8::to_ascii_lowercase)
        .collect();
    let (negative, unsigned) = schema::sign(&cleaned);
    match unsigned {
        b".inf" => return Value::Float(Float::Infinity { negative }),
        b".nan" => return Value::Float(Float::NotANumber),
        _ => {}
    }
    let float = if unsigned.contains(&b':') {
        sexagesimal_float(negative, unsigned)
    } else {
        python_float(negative, unsigned)
    };
    float.map_or(Value::Error, Value::Float)
}

/// A float in base 60, as Python reads it: the `float` of each part, the
/// last first, each times its power of 60, an exact integer that Python
/// rounds to `f64` and refuses beyond its range, summed in `f64`.
fn sexagesimal_float(negative: bool, s: &[u8]) -> Option<Float> {
    let mut value = 0.0_f64;
    let mut base = Big::default();
    base.mul_add(1, 1);
    for part in s.split(|b| *b == b':').rev() {
        let part = std::str::from_utf8(part).ok()?;
        if !part.bytes().all(|b| b.is_ascii_digit() || b == b'.') || part.is_empty() {
            return None;
        }
        let power = base.number(false).to_f64();
        if !power.is_finite() {
            return None;
        }
        value += part.parse::<f64>().ok()? * power;
        base.mul_add(60, 0);
    }
    let value = if negative { -value } else { value };
    if value.is_nan() {
        return None;
    }
    Some(if value.is_infinite() {
        Float::Infinity { negative }
    } else {
        Float::Finite(Number::from_f64(value))
    })
}

/// Python's `float` of a decimal text: digits with at most one dot, at least
/// one digit, and an exponent. An exponent beyond 64 bits gives an infinity
/// or a zero, as Python's does.
fn python_float(negative: bool, s: &[u8]) -> Option<Float> {
    let (mantissa, exponent) = match s.iter().position(|b| *b == b'e') {
        Some(at) => (&s[..at], Some(&s[at + 1..])),
        None => (s, None),
    };
    let (integral, fraction) = match mantissa.iter().position(|b| *b == b'.') {
        Some(at) => (&mantissa[..at], &mantissa[at + 1..]),
        None => (mantissa, &b""[..]),
    };
    let all_digits = |part: &[u8]| part.iter().all(u8::is_ascii_digit);
    if !all_digits(integral) || !all_digits(fraction) || integral.len() + fraction.len() == 0 {
        return None;
    }
    let zero = integral.iter().chain(fraction).all(|b| *b == b'0');
    let (exponent, up) = match exponent {
        None => (Some(0), true),
        Some(exponent) => {
            let (minus, digits) = schema::sign(exponent);
            if !schema::digits(digits, 10) {
                return None;
            }
            (schema::exponent_value(minus, digits), !minus)
        }
    };
    match exponent.and_then(|exponent| Number::decimal(negative, integral, fraction, exponent)) {
        Some(number) => Some(Float::Finite(number)),
        None if up && !zero => Some(Float::Infinity { negative }),
        None => Number::decimal(negative, b"0", b"", 0).map(Float::Finite),
    }
}

// --- Helpers of the expressions.

/// A number of one or more digits that fits 32 bits.
fn small(part: &[u8]) -> Option<u32> {
    if !schema::digits(part, 10) || part.len() > 9 {
        return None;
    }
    std::str::from_utf8(part).ok()?.parse().ok()
}

fn unsign(s: &[u8]) -> &[u8] {
    schema::sign(s).1
}

fn digit_or_underscore(b: u8) -> bool {
    b.is_ascii_digit() || b == b'_'
}

fn skip(s: &[u8], keep: impl Fn(u8) -> bool) -> &[u8] {
    let at = s.iter().position(|b| !keep(*b)).unwrap_or(s.len());
    &s[at..]
}

/// `([0-9][0-9_]*)?`.
fn skip_digits_start(s: &[u8]) -> &[u8] {
    if s.first().is_some_and(u8::is_ascii_digit) {
        skip(s, digit_or_underscore)
    } else {
        s
    }
}

/// Whether `s` is empty or an exponent `[eE][-+][0-9]+`, whose sign
/// `signed` requires.
fn exponent_end(s: &[u8], signed: bool) -> bool {
    let Some(rest) = s.strip_prefix(b"e").or_else(|| s.strip_prefix(b"E")) else {
        return s.is_empty();
    };
    let unsigned = unsign(rest);
    (!signed || unsigned.len() < rest.len()) && schema::digits(unsigned, 10)
}

fn fixed_digits(s: &[u8], count: usize) -> Option<&[u8]> {
    (s.len() >= count && s[..count].iter().all(u8::is_ascii_digit)).then(|| &s[count..])
}

fn one_or_two_digits(s: &[u8]) -> Option<&[u8]> {
    fixed_digits(s, 2).or_else(|| fixed_digits(s, 1))
}

#[cfg(test)]
mod tests;
