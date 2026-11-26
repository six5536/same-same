//! The shifted ranges of an original: each region that the harness cuts,
//! with two spaces added before each of its lines that holds text, or
//! removed from each where every such line starts with them, as the same
//! range of the shifted original against the range of the original, which
//! must read as `SameApartFrom` with `region-indent` alone, or as `Same` by
//! meaning only in a format that reads a whole range's indentation as
//! layout and only where the two whole files mean the same; and the shifted
//! lines as a fragment against the range, which must read as `Same`.

use same_same::{Comparer, Detail, Format, Input, Method, Named, NamedSet, Verdict};

use crate::harness::{
    checks::comparer,
    compare::{Tally, method_text, verdict_text},
    corpus::Original,
};

/// The two spaces of a shift.
const SHIFT: &[u8] = b"  ";

/// The UTF-8 byte order mark, which a shift leaves at the start of a file.
pub(super) const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Whether a line holds only spaces and tabs before its line end, as the
/// library's removal of the shared indentation reads a line.
pub(super) fn blank(line: &[u8]) -> bool {
    let line = line
        .strip_suffix(b"\r\n")
        .or_else(|| line.strip_suffix(b"\n"))
        .unwrap_or(line);
    line.iter().all(|byte| matches!(byte, b' ' | b'\t'))
}

/// The original with the lines `first` to `first + count - 1`, from 1, that
/// hold text shifted by two spaces, to the right where `right` is set, or
/// none where a line can't be shifted to the left.
fn shifted(bytes: &[u8], (first, count): (usize, usize), right: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len() + count * SHIFT.len());
    for (index, mut line) in bytes.split_inclusive(|byte| *byte == b'\n').enumerate() {
        if index == 0
            && let Some(rest) = line.strip_prefix(BOM)
        {
            out.extend_from_slice(BOM);
            line = rest;
        }
        let inside = (first..first + count).contains(&(index + 1));
        if !inside || blank(line) {
            out.extend_from_slice(line);
        } else if right {
            out.extend_from_slice(SHIFT);
            out.extend_from_slice(line);
        } else {
            out.extend_from_slice(line.strip_prefix(SHIFT)?);
        }
    }
    Some(out)
}

/// The lines `first` to `first + count - 1`, from 1, of a text, without the
/// byte order mark of the file, as a range's region holds them.
fn lines_of(bytes: &[u8], (first, count): (usize, usize)) -> Vec<u8> {
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    bytes
        .split_inclusive(|byte| *byte == b'\n')
        .skip(first - 1)
        .take(count)
        .flatten()
        .copied()
        .collect()
}

/// Whether a family reads the indentation of a whole range as layout, so
/// that a shift of it can read as `Same` by meaning.
fn layout(family: &str) -> bool {
    matches!(family, "json" | "toml" | "js")
}

// sokf-tests: CMP_P-11
// sokf-tests: FMT_P-16
// sokf-tests: CMP-11_AC-15
/// Compares each region of an original, shifted in each direction where its
/// lines allow, as a range against the range of the original and as a
/// fragment against it, counts each answer by its format and method, and
/// gives each region with its original shifted to the right, for the
/// cache's check.
pub(super) fn check_shifts(
    (corpus, original): (&str, &Original),
    regions: &[(usize, usize)],
    formats: &[Format],
    local: &mut Tally,
) -> Vec<((usize, usize), Vec<u8>)> {
    let name = original.path.as_str();
    let family = original.family.tag();
    let printer = comparer(formats);
    let raised = Verdict::SameApartFrom(NamedSet::of(Named::RegionIndent));
    let mut cached = Vec::new();
    for &(first, count) in regions {
        let lines = u32::try_from(first).unwrap_or(u32::MAX)
            ..u32::try_from(first + count).unwrap_or(u32::MAX);
        let range = Input::bytes(&original.bytes, name).lines(lines.clone());
        for right in [true, false] {
            let Some(bytes) = shifted(&original.bytes, (first, count), right) else {
                continue;
            };
            if bytes == original.bytes {
                continue;
            }
            let what = format!(
                "the range of lines {first} to {}, shifted {} by two spaces",
                first + count - 1,
                if right { "right" } else { "left" }
            );
            let other = Input::bytes(&bytes, name).lines(lines.clone());
            let answer = comparer(formats).compare(&range, &other, Detail::Verdict);
            let by_meaning = matches!(answer.method, Method::Meaning { .. });
            let source = if by_meaning {
                "range shifted, by meaning"
            } else {
                "range shifted, by bytes"
            };
            super::count_answer(local, family, source, &answer.verdict);
            let fail = |local: &mut Tally, property: &str, why: &str| {
                local.failures.push(format!(
                    "{property} {corpus}/{name} [{what}]: {why}; the library answered {} by {}, notes {:?}",
                    verdict_text(&answer.verdict),
                    method_text(&answer.method),
                    answer.notes
                ));
            };
            let same = answer.verdict == Verdict::Same && by_meaning && layout(family);
            if answer.verdict != raised && !same {
                fail(
                    local,
                    "CMP_P-11",
                    "a shift of the range reads as neither its indentation nor layout",
                );
            }
            if answer.verdict == Verdict::Same && !whole_files_agree(formats, original, &bytes) {
                fail(
                    local,
                    "FMT_P-16",
                    "a shift that changes the file's meaning reads as the same",
                );
            }
            let (fa, fb) = (printer.fingerprint(&range), printer.fingerprint(&other));
            if fa.method() == fb.method() && fa.compare(&fb) != answer.verdict {
                fail(
                    local,
                    "CMP_P-1",
                    &format!("the fingerprints give {}", verdict_text(&fa.compare(&fb))),
                );
            }
            let code = lines_of(&bytes, (first, count));
            let fence = Input::bytes(&code, name).fragment();
            let copy = comparer(formats).compare(&range, &fence, Detail::Verdict);
            if copy.verdict != Verdict::Same {
                local.failures.push(format!(
                    "CMP-11_AC-15 {corpus}/{name} [{what}, against the shifted lines as a fragment]: the library answered {} by {}, notes {:?}",
                    verdict_text(&copy.verdict),
                    method_text(&copy.method),
                    copy.notes
                ));
            }
            if right {
                cached.push(((first, count), bytes));
            }
        }
    }
    cached
}

/// Whether the original and its shifted copy, as whole texts, read as the
/// same or as the same apart from named things.
fn whole_files_agree(formats: &[Format], original: &Original, bytes: &[u8]) -> bool {
    let name = original.path.as_str();
    let comparer: Comparer = comparer(formats);
    let answer = comparer.compare(
        &Input::bytes(&original.bytes, name),
        &Input::bytes(bytes, name),
        Detail::Verdict,
    );
    matches!(answer.verdict, Verdict::Same | Verdict::SameApartFrom(_))
}
