//! The code of each fence of the Markdown originals, as a fragment, against
//! the same fence of each re-layout and against its own mutants.

use std::sync::Mutex;

use same_same::{Detail, Format, Input, Verdict};

use super::{
    Mark, Pair, Tally, Want, failures, family_of, method_text, verdict_text, want_is_changed,
};
use crate::harness::{
    checks::comparer,
    corpus::{Corpus, Family},
    fragment,
    mutate::Expect,
};

/// The pairs of the code of one fence: against the same fence of each
/// re-layout, and each mutant against the code and, for a real change,
/// against each re-laid code. A change of a named thing alone counts only
/// where the code `parses`.
pub(super) fn fence_pairs<'a>(
    corpus: &'a Corpus,
    fence: &'a fragment::Fence,
    parses: bool,
) -> Vec<Pair<'a>> {
    let mut pairs = Vec::new();
    for (run, code, limited) in &fence.relaid {
        let r = &corpus.runs[*run];
        let want = Want::Fence {
            allow: &r.allow,
            limited: *limited,
        };
        pairs.push(Pair {
            a: &fence.code,
            b: code,
            what: format!("the fence at line {}, by {}", fence.line, r.name),
            source: "fence re-laid".to_owned(),
            want,
            mark: Mark::Fragment,
            line: None,
        });
    }
    for mutant in &fence.mutants {
        if mutant.expect != Expect::Changed && !parses {
            continue;
        }
        let what = format!(
            "the fence at line {}, its {} at line {} ({:?} to {:?})",
            fence.line, mutant.kind, mutant.line, mutant.before, mutant.after
        );
        let want = match &mutant.expect {
            Expect::Changed => Want::Changed,
            Expect::Named(named) => Want::Exactly(named),
        };
        let changed = want_is_changed(&want);
        pairs.push(Pair {
            a: &mutant.bytes,
            b: &fence.code,
            what: what.clone(),
            source: "fence of a mutant".to_owned(),
            want,
            mark: Mark::Fragment,
            line: None,
        });
        if !changed {
            continue;
        }
        for (run, code, _) in &fence.relaid {
            if *code == mutant.bytes {
                continue;
            }
            pairs.push(Pair {
                a: &mutant.bytes,
                b: code,
                what: format!("{what} against {}", corpus.runs[*run].name),
                source: "fence of a mutant re-laid".to_owned(),
                want: Want::Changed,
                mark: Mark::Fragment,
                line: None,
            });
        }
    }
    pairs
}

/// Compares the code of each fence of the Markdown originals in the
/// families `on`, as a fragment, with the same fence of each re-layout and
/// with its own mutants.
pub(super) fn run_fences(corpus: &Corpus, on: &[Family], formats: &[Format], tally: &Mutex<Tally>) {
    let fences = fragment::fences(corpus, on);
    let mut local = Tally::default();
    for fence in &fences {
        let input = |bytes| Input::bytes(bytes, fence.name).fragment();
        let printer = comparer(formats);
        let fingerprint = |bytes| printer.fingerprint(&input(bytes));
        // A change of a named thing alone reads as `SameApartFrom` by meaning
        // only where the code parses.
        let parses = fingerprint(&fence.code).method() != "bytes";
        let pairs = fence_pairs(corpus, fence, parses);
        for pair in pairs {
            // A comparer of its own, so that no answer comes from the cache.
            let answer = comparer(formats).compare(&input(pair.a), &input(pair.b), Detail::Verdict);
            let column = match answer.verdict {
                Verdict::Same => 0,
                Verdict::SameApartFrom(_) => 1,
                Verdict::Different => 2,
                Verdict::Unknown => 3,
                _ => 4,
            };
            let family = Format::from_name(fence.name)
                .and_then(family_of)
                .map_or("?", Family::tag);
            local
                .counts
                .entry((family.to_owned(), pair.source.clone()))
                .or_default()[column] += 1;
            let (fa, fb) = (fingerprint(pair.a), fingerprint(pair.b));
            for (property, why) in failures(&pair, &answer, &fa, &fb) {
                local.failures.push(format!(
                    "{property} {}/{} [{}]: {why}; the library answered {} by {}, notes {:?}",
                    corpus.name,
                    fence.path,
                    pair.what,
                    verdict_text(&answer.verdict),
                    method_text(&answer.method),
                    answer.notes
                ));
            }
        }
    }
    let mut tally = tally.lock().expect("the tally");
    for (key, counts) in local.counts {
        let entry = tally.counts.entry(key).or_default();
        for (total, count) in entry.iter_mut().zip(counts) {
            *total += count;
        }
    }
    tally.failures.extend(local.failures);
}
