//! The pairs of an original of a corpus through a folder cache.

use same_same::Format;
#[cfg(feature = "cache")]
use same_same::{Comparer, Input};

use crate::harness::compare::Pair;
#[cfg(feature = "cache")]
use crate::harness::compare::input;

// sokf-tests: CACHE_P-1
/// Adds the failure of the pairs of one original through a folder cache,
/// written and then read back, which must give the answers and the
/// fingerprints of the library without it, where they fail.
#[cfg(feature = "cache")]
pub(super) fn through_a_folder(
    failures: &mut Vec<String>,
    corpus: &str,
    name: &str,
    formats: &[Format],
    pairs: &[Pair<'_>],
) {
    let inputs: Vec<(Input<'_>, Input<'_>)> = pairs
        .iter()
        .map(|pair| {
            (
                input(pair.a, name, pair.mark),
                input(pair.b, name, pair.mark),
            )
        })
        .collect();
    let builder = || Comparer::builder().formats(formats.iter().copied());
    // The cache answers a verdict alone, and the property tests check the
    // first place through it.
    let details = [same_same::Detail::Verdict];
    if let Err(why) = crate::harness::cache::cache_agrees(builder, &inputs, &details) {
        failures.push(format!("CACHE_P-1 {corpus}/{name}: {why}"));
    }
}

/// Nothing, where the build has no folder cache.
#[cfg(not(feature = "cache"))]
pub(super) fn through_a_folder(
    _: &mut Vec<String>,
    _: &str,
    _: &str,
    _: &[Format],
    _: &[Pair<'_>],
) {
}
