//! The first place of each mutant of a real change, and the count of those
//! whose place holds the line of the change.

use same_same::{Answer, Detail, Format, Input, Method, Verdict};

use super::{Pair, Tally, method_text, verdict_text};
use crate::harness::{checks::comparer, corpus::Original};

// sokf-tests: CMP-8_AC-2
// sokf-tests: CMP_P-7
/// Asks for the first place of a mutant of a real change against its
/// original, which reads as different by meaning: the answer must be the
/// same as without the place, hold a place, and not lie before the change in
/// both texts, and the run counts the mutants whose place holds the line of
/// the change in either text.
pub(super) fn check_place(
    pair: &Pair<'_>,
    answer: &Answer,
    formats: &[Format],
    original: &Original,
    local: &mut Tally,
) {
    let Some(line) = pair.line else { return };
    if answer.verdict != Verdict::Different || !matches!(answer.method, Method::Meaning { .. }) {
        return;
    }
    let name = original.path.as_str();
    let first = comparer(formats).compare(
        &Input::bytes(pair.a, name),
        &Input::bytes(pair.b, name),
        Detail::FirstPlace,
    );
    let what = format!("{name} [{}]", pair.what);
    if (&first.verdict, &first.method, &first.notes)
        != (&answer.verdict, &answer.method, &answer.notes)
    {
        local.failures.push(format!(
            "CMP_P-7 {what}: the first place gave {} by {}",
            verdict_text(&first.verdict),
            method_text(&first.method)
        ));
    }
    let Some(place) = first.place else {
        local.failures.push(format!(
            "CMP-8_AC-2 {what}: a difference by meaning without a place"
        ));
        return;
    };
    // The line of the change stands in both texts: in the mutant where the
    // change wrote it, and in the original where the change removed it.
    let line = u32::try_from(line).unwrap_or(u32::MAX);
    let at = |lines: &std::ops::Range<u32>| {
        lines.contains(&line) || (lines.is_empty() && lines.start == line)
    };
    let holds = at(&place.a.lines) || at(&place.b.lines);
    let counts = local
        .places
        .entry(original.family.tag().to_owned())
        .or_default();
    counts[0] += 1;
    // A place that ends before the change in both texts lies in what both
    // hold, which no rule of the design gives.
    let before = |lines: &std::ops::Range<u32>| lines.end <= line && !at(lines);
    if before(&place.a.lines) && before(&place.b.lines) {
        local.failures.push(format!(
            "CMP-8_AC-2 {what}: the first place, at lines {:?} of the mutant and {:?} of the original, lies before the change",
            place.a.lines, place.b.lines
        ));
    }
    if holds {
        counts[1] += 1;
    } else {
        local.misses.push(format!(
            "{what}: the first place is at lines {:?} of the mutant and {:?} of the original",
            place.a.lines, place.b.lines
        ));
    }
}
