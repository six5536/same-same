//! The ranges of an original: each region that the harness cuts, as a range
//! of the whole original, against the same lines as a fragment indented as
//! a list item indents the code of a fence, which must read as `Same`, and
//! against the same range of each mutant of a real change inside it, which
//! must read neither as `Same` nor as `SameApartFrom`, whatever the region
//! cuts, but as `SameApartFrom` with `region-indent` alone where the mutant
//! changes only the indentation that the region's lines share; the shifted
//! regions of `shift.rs`; and the counts of the regions of each format that
//! are whole.

use std::collections::BTreeMap;

use same_same::{Answer, Detail, Format, Input, Method, Named, NamedSet, Note, Side, Verdict};

use super::{Tally, method_text, verdict_text};
use crate::harness::{
    checks::comparer,
    corpus::Original,
    fragment::Fragments,
    mutate::{Expect, Mutant},
};

mod shift;

/// The mutants of each region whose pair of ranges the cache's check takes,
/// beside the region's pair against its copy.
const CACHED: usize = 1;

/// What a region is as a range of its original, for the counts: whole, or
/// why it isn't.
fn kind_of(answer: &Answer) -> String {
    for note in &answer.notes {
        match note {
            Note::RangeNotWhole {
                side: Side::A, cut, ..
            } => return format!("not whole: {cut:?}"),
            Note::ParseError {
                side: Side::A,
                fragment: false,
                ..
            } => return "file doesn't parse".to_owned(),
            Note::ParseError {
                side: Side::A,
                fragment: true,
                ..
            } => return "whole, lines don't parse alone".to_owned(),
            _ => {}
        }
    }
    match answer.method {
        Method::Meaning { .. } => "whole".to_owned(),
        _ => "not read by meaning".to_owned(),
    }
}

/// The lines of a text from `first`, from 1, without the indentation that
/// they share, by the same rule as the library's: without the file's byte
/// order mark, and without the longest run of spaces and tabs that starts
/// each line that holds anything else, cut from each line as far as it
/// starts with it.
fn dedented(bytes: &[u8], first: usize, count: usize) -> Vec<Vec<u8>> {
    let bytes = bytes.strip_prefix(shift::BOM).unwrap_or(bytes);
    let lines: Vec<&[u8]> = bytes
        .split_inclusive(|byte| *byte == b'\n')
        .skip(first - 1)
        .take(count)
        .collect();
    let lead = |line: &[u8]| {
        line.iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count()
    };
    let mut common: Option<&[u8]> = None;
    for line in lines.iter().filter(|line| !shift::blank(line)) {
        let indent = &line[..lead(line)];
        common = Some(match common {
            None => indent,
            Some(common) => &common[..shared(common, indent)],
        });
    }
    let common = common.unwrap_or_default();
    lines
        .iter()
        .map(|line| line[shared(common, &line[..lead(line)])..].to_vec())
        .collect()
}

/// The length of the run of bytes that starts both `a` and `b`.
fn shared(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

// sokf-tests: CMP_P-10
// sokf-tests: FMT_P-16
// sokf-tests: CMP-8_AC-7
/// Compares each region of an original as a range: against its indented
/// copy, and against the same range of each mutant of a real change inside
/// it, with the first place of each that reads as different by meaning and
/// the fingerprints of both ranges, and counts the regions by what they are.
pub(super) fn check_ranges(
    (corpus, original, mutants): (&str, &Original, &[Mutant]),
    fragments: &[Fragments],
    formats: &[Format],
    local: &mut Tally,
) {
    let name = original.path.as_str();
    let family = original.family.tag().to_owned();
    let printer = comparer(formats);
    let regions: Vec<(usize, usize)> = fragments
        .iter()
        .filter(|f| f.mutant.is_none())
        .map(|f| f.lines)
        .collect();
    let shifted = shift::check_shifts((corpus, original), &regions, formats, local);
    let mut pairs: Vec<(Input<'_>, Input<'_>)> = Vec::new();
    for region in fragments.iter().filter(|f| f.mutant.is_none()) {
        let (first, count) = region.lines;
        let lines = u32::try_from(first).unwrap_or(u32::MAX)
            ..u32::try_from(first + count).unwrap_or(u32::MAX);
        let range = Input::bytes(&original.bytes, name).lines(lines.clone());
        let copy = Input::bytes(&region.other, name).fragment();
        let answer = comparer(formats).compare(&range, &copy, Detail::Verdict);
        let what = format!("the range of lines {first} to {}", first + count - 1);
        *local
            .ranges
            .entry((family.clone(), kind_of(&answer)))
            .or_default() += 1;
        count_answer(local, &family, "range indented", &answer.verdict);
        if answer.verdict != Verdict::Same {
            local.failures.push(format!(
                "CMP_P-10 {corpus}/{name} [{what}, against its lines indented]: the library answered {} by {}, notes {:?}",
                verdict_text(&answer.verdict),
                method_text(&answer.method),
                answer.notes
            ));
        }
        pairs.push((range.clone(), copy));
        let before = dedented(&original.bytes, first, count);
        let mut checked = 0;
        for mutant in mutants {
            let inside = (first..first + count).contains(&mutant.line);
            if mutant.expect != Expect::Changed
                || !inside
                || mutant.bytes.split(|byte| *byte == b'\n').count()
                    != original.bytes.split(|byte| *byte == b'\n').count()
            {
                continue;
            }
            // A change of the indentation that the region's lines share
            // alone reads as `region-indent`.
            let shift = dedented(&mutant.bytes, first, count) == before;
            let other = Input::bytes(&mutant.bytes, name).lines(lines.clone());
            let what = format!(
                "{what}, against the {} at line {} ({:?} to {:?})",
                mutant.kind, mutant.line, mutant.before, mutant.after
            );
            let verdict = check_mutant(
                (corpus, name, &what),
                (&range, &other),
                (first, count, shift),
                formats,
                &printer,
                local,
            );
            count_answer(local, &family, "range of a mutant", &verdict);
            // The cache's check, which runs each pair through four comparers,
            // takes the first mutants of each region alone.
            if checked < CACHED {
                pairs.push((range.clone(), other));
                checked += 1;
            }
        }
    }
    for ((first, count), bytes) in &shifted {
        let lines = u32::try_from(*first).unwrap_or(u32::MAX)
            ..u32::try_from(first + count).unwrap_or(u32::MAX);
        pairs.push((
            Input::bytes(&original.bytes, name).lines(lines.clone()),
            Input::bytes(bytes, name).lines(lines),
        ));
    }
    through_a_cache(corpus, name, formats, &pairs, local);
}

/// Counts an answer in the tally of its format and source.
pub(super) fn count_answer(local: &mut Tally, family: &str, source: &str, verdict: &Verdict) {
    let column = match verdict {
        Verdict::Same => 0,
        Verdict::SameApartFrom(_) => 1,
        Verdict::Different => 2,
        Verdict::Unknown => 3,
        _ => 4,
    };
    local
        .counts
        .entry((family.to_owned(), source.to_owned()))
        .or_default()[column] += 1;
}

/// The checks of a range against the same range of a mutant of a real
/// change inside it: no answer of the same, but `SameApartFrom` with
/// `region-indent` alone for a `shift` of the indentation that the region's
/// lines share, the fingerprints' verdict where both are by one method, and
/// the first place inside the range's lines; it gives the verdict.
fn check_mutant(
    (corpus, name, what): (&str, &str, &str),
    (range, other): (&Input<'_>, &Input<'_>),
    (first, count, shift): (usize, usize, bool),
    formats: &[Format],
    printer: &same_same::Comparer,
    local: &mut Tally,
) -> Verdict {
    let answer = comparer(formats).compare(range, other, Detail::Verdict);
    let fail = |local: &mut Tally, property: &str, why: String| {
        local.failures.push(format!(
            "{property} {corpus}/{name} [{what}]: {why}; the library answered {} by {}, notes {:?}",
            verdict_text(&answer.verdict),
            method_text(&answer.method),
            answer.notes
        ));
    };
    let raised = Verdict::SameApartFrom(NamedSet::of(Named::RegionIndent));
    if matches!(answer.verdict, Verdict::Same | Verdict::SameApartFrom(_))
        && !(shift && answer.verdict == raised)
    {
        fail(
            local,
            "FMT_P-16",
            "a real change inside the range reads as the same".to_owned(),
        );
    }
    let (fa, fb) = (printer.fingerprint(range), printer.fingerprint(other));
    if fa.method() == fb.method() && fa.compare(&fb) != answer.verdict {
        fail(
            local,
            "CMP_P-1",
            format!("the fingerprints give {}", verdict_text(&fa.compare(&fb))),
        );
    }
    if answer.verdict == Verdict::Different && matches!(answer.method, Method::Meaning { .. }) {
        let placed = comparer(formats).compare(range, other, Detail::FirstPlace);
        let lines = u32::try_from(first).unwrap_or(u32::MAX)
            ..u32::try_from(first + count).unwrap_or(u32::MAX);
        let within = |span: &same_same::Span| {
            lines.start <= span.lines.start && span.lines.end <= lines.end.max(span.lines.start)
        };
        match &placed.place {
            Some(place) if within(&place.a) && within(&place.b) => {}
            place => fail(
                local,
                "CMP-8_AC-7",
                format!("the first place {place:?} lies outside the range's lines"),
            ),
        }
    }
    answer.verdict
}

// sokf-tests: CACHE_P-1
/// The pairs of ranges of one original through a folder cache and a small
/// memory, which must give the answers and the fingerprints without them.
#[cfg(feature = "cache")]
fn through_a_cache(
    corpus: &str,
    name: &str,
    formats: &[Format],
    pairs: &[(Input<'_>, Input<'_>)],
    local: &mut Tally,
) {
    let builder = || same_same::Comparer::builder().formats(formats.iter().copied());
    if let Err(why) = crate::harness::cache::cache_agrees(builder, pairs, &[Detail::Verdict]) {
        local
            .failures
            .push(format!("CACHE_P-1 {corpus}/{name}, ranges: {why}"));
    }
}

/// Nothing, where the build has no folder cache.
#[cfg(not(feature = "cache"))]
fn through_a_cache(_: &str, _: &str, _: &[Format], _: &[(Input<'_>, Input<'_>)], _: &mut Tally) {}

/// Prints, for each format, how many of its regions are whole as ranges of
/// their originals, and why the others aren't.
pub(super) fn print_ranges(corpus: &str, ranges: &BTreeMap<(String, String), usize>) {
    let mut families: BTreeMap<&str, Vec<(&str, usize)>> = BTreeMap::new();
    for ((family, kind), count) in ranges {
        families.entry(family).or_default().push((kind, *count));
    }
    for (family, kinds) in families {
        let total: usize = kinds.iter().map(|(_, count)| count).sum();
        let parts: Vec<String> = kinds
            .iter()
            .map(|(kind, count)| format!("{count} {kind}"))
            .collect();
        println!(
            "{corpus}: ranges of {family}: {total} regions, {}",
            parts.join(", ")
        );
    }
}
