//! The fragments as written: each region and each cut of a mutant indented
//! by 4 spaces, which must read as the two whole texts read.

use same_same::{Answer, Detail, Format};

use super::{Mark, Pair, Tally, Want, input, method_text, verdict_text};
use crate::harness::{
    checks::comparer,
    corpus::{Family, Original},
    fragment,
};

/// The pair of two fragments as written: a region against its copy, or the
/// cut of a mutant, indented by 4 spaces, which must read as the two whole
/// texts read. A Markdown region that starts with `---` is left out, because
/// a whole text reads it as front matter.
pub(super) fn written_pair<'a>(
    fragments: &'a fragment::Fragments,
    original: &Original,
) -> Option<Pair<'a>> {
    if original.family == Family::Markdown && fragments.region.starts_with(b"---") {
        return None;
    }
    let (first, count) = fragments.lines;
    let region = format!(
        "the fragment of lines {first} to {} as written",
        first + count - 1
    );
    let (what, changed) = match &fragments.mutant {
        None => (format!("{region}, indented"), false),
        Some(mutant) => (
            format!(
                "{region}, against the {} at line {} ({:?} to {:?}), indented",
                mutant.kind, mutant.line, mutant.before, mutant.after
            ),
            true,
        ),
    };
    Some(Pair {
        a: &fragments.region,
        b: &fragments.written,
        what,
        source: "fragment as written".to_owned(),
        want: Want::Written { changed },
        mark: Mark::Written,
        line: None,
    })
}

// sokf-tests: CMP-11_AC-6
/// Compares the two texts of a pair of fragments as written as whole texts,
/// whose verdict and method the fragments must give.
pub(super) fn check_written(
    pair: &Pair<'_>,
    answer: &Answer,
    formats: &[Format],
    (corpus, name): (&str, &str),
    local: &mut Tally,
) {
    if pair.mark != Mark::Written {
        return;
    }
    let whole = comparer(formats).compare(
        &input(pair.a, name, Mark::Whole),
        &input(pair.b, name, Mark::Whole),
        Detail::Verdict,
    );
    if (&whole.verdict, &whole.method) != (&answer.verdict, &answer.method) {
        local.failures.push(format!(
            "CMP-11_AC-6 {corpus}/{name} [{}]: as written {} by {}, as whole texts {} by {}",
            pair.what,
            verdict_text(&answer.verdict),
            method_text(&answer.method),
            verdict_text(&whole.verdict),
            method_text(&whole.method),
        ));
    }
}
