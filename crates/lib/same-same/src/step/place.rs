//! The first place of a difference through a normaliser: the first token
//! where the two outputs differ, mapped back to the line of each input
//! through an alignment of the tokens of the input and of its output.

use std::time::{Duration, Instant};

use similar::{Algorithm, DiffOp};

use crate::{Place, Span, bytes::Prepared};

/// The punctuation that formatters add and remove, which no token holds.
const DROPPED: &[char] = &[';', ',', '(', ')', '"', '\'', '`'];

/// The time that one alignment takes at most, after which it aligns less.
const DEADLINE: Duration = Duration::from_millis(500);

/// The first place where two outputs differ, as the line of each input that
/// holds it, or none where an input's tokens don't align with its output's.
pub(crate) fn first_place(prepared: &[Prepared<'_>; 2], outputs: [&str; 2]) -> Option<Place> {
    let [a, b] = first_difference(outputs[0], outputs[1]);
    Some(Place {
        a: line_in_input(&prepared[0], outputs[0], a)?,
        b: line_in_input(&prepared[1], outputs[1], b)?,
    })
}

/// The offset in each output of the start of the token where they first
/// differ.
fn first_difference(a: &str, b: &str) -> [usize; 2] {
    let mut common = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    while !a.is_char_boundary(common) || !b.is_char_boundary(common) {
        common -= 1;
    }
    // Back to the start of the word that holds the first difference, which
    // starts at the same offset in both outputs.
    let start = a[..common]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(common, |(at, _)| at);
    [start, start]
}

/// The span of the line of the input that holds the token of `output` at
/// `offset`, through the alignment of their tokens; the empty span at the
/// input's end where the output ends before `offset`.
fn line_in_input(prepared: &Prepared<'_>, output: &str, offset: usize) -> Option<Span> {
    let input = prepared.text()?;
    if offset >= output.len() {
        return Some(prepared.span(input.len()..input.len()));
    }
    let of_input = tokens(input);
    let of_output = tokens(output);
    let words_input: Vec<&str> = of_input.iter().map(|(token, _)| *token).collect();
    let words_output: Vec<&str> = of_output.iter().map(|(token, _)| *token).collect();
    let ops = similar::capture_diff_slices_deadline(
        Algorithm::Myers,
        &words_input,
        &words_output,
        Some(Instant::now() + DEADLINE),
    );
    let mut aligned: Vec<Option<usize>> = vec![None; of_output.len()];
    for op in ops {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for step in 0..len {
                aligned[new_index + step] = Some(old_index + step);
            }
        }
    }
    // The token at or before the offset, else the first after it, that
    // stands in the input too.
    let at = of_output.partition_point(|(_, start)| *start <= offset);
    let before = aligned[..at].iter().rev().find_map(|index| *index);
    let after = || aligned[at..].iter().find_map(|index| *index);
    let token = before.or_else(after)?;
    Some(prepared.span(line(input, of_input[token].1)))
}

/// The range of the line that holds an offset, with its LF.
fn line(text: &str, offset: usize) -> std::ops::Range<usize> {
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |at| offset + at + 1);
    start..end
}

/// The tokens of a text with their offsets: runs of word characters, and
/// each other character that isn't whitespace or dropped punctuation.
fn tokens(text: &str) -> Vec<(&str, usize)> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_whitespace() || DROPPED.contains(&c) {
            continue;
        }
        let mut end = start + c.len_utf8();
        if is_word(c) {
            while let Some((at, next)) = chars.peek().copied() {
                if !is_word(next) {
                    break;
                }
                end = at + next.len_utf8();
                chars.next();
            }
        }
        tokens.push((&text[start..end], start));
    }
    tokens
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}
