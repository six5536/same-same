//! The check that a folder cache gives the answers that a comparer gives
//! without it, through the public interface, which the corpora and the
//! property tests of TOML share.

use std::{
    fs,
    path::PathBuf,
    process,
    sync::atomic::{AtomicUsize, Ordering},
};

use same_same::{Answer, Builder, Cache, Comparer, Detail, Input};

/// A folder of its own in the system's temporary folder, removed when it is
/// dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "same-same-agree-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&path);
    Scratch(path)
}

/// Whether a folder cache, and a cache in memory of a small limit, give each
/// pair of `pairs` the answer, for each of `details`, and each text the
/// fingerprint, that a comparer gives with no cache: a folder through a
/// comparer with a folder cache, which then flushes, and through a second
/// comparer that opens the folder again; a memory through one comparer that
/// fingerprints the texts and then compares the pairs. The error names the
/// first pair that differs.
// sokf-tests: CMP_P-8
pub fn cache_agrees(
    builder: impl Fn() -> Builder,
    pairs: &[(Input<'_>, Input<'_>)],
    details: &[Detail],
) -> Result<(), String> {
    let build = |cache: Cache| -> Comparer { builder().cache(cache).build().expect("a comparer") };
    let inputs: Vec<Input<'_>> = pairs
        .iter()
        .flat_map(|(a, b)| [a.clone(), b.clone()])
        .collect();
    let fingerprints = |comparer: &Comparer| -> Vec<String> {
        comparer
            .fingerprint_all(&inputs)
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    let differ =
        |what: &str, want: &[Answer], got: &[Answer], detail: Detail| -> Result<(), String> {
            for (index, (want, got)) in want.iter().zip(got).enumerate() {
                if want != got {
                    return Err(format!(
                        "pair {index} for {detail:?}: with no cache {want:?}, {what} {got:?}"
                    ));
                }
            }
            Ok(())
        };
    let without = fingerprints(&build(Cache::none()));
    for &detail in details {
        let folder = scratch();
        let want = build(Cache::none()).compare_all(pairs, detail);
        let cache = Cache::folder(&folder.0);
        let written = build(cache.clone()).compare_all(pairs, detail);
        differ("while writing the folder", &want, &written, detail)?;
        cache
            .flush()
            .map_err(|e| format!("the flush failed: {e}"))?;
        let second = build(Cache::folder(&folder.0));
        differ(
            "from the folder",
            &want,
            &second.compare_all(pairs, detail),
            detail,
        )?;
        let from_folder = fingerprints(&second);
        if from_folder != without {
            return Err(format!(
                "the fingerprints differ: with no cache {without:?}, from the folder {from_folder:?}"
            ));
        }
        // A memory of a small limit, which the fingerprints fill and the
        // comparisons read, so that its generations change on every corpus.
        let comparer = build(Cache::memory_of(64));
        let in_memory = fingerprints(&comparer);
        if in_memory != without {
            return Err(format!(
                "the fingerprints differ: with no cache {without:?}, in memory {in_memory:?}"
            ));
        }
        differ(
            "from memory",
            &want,
            &comparer.compare_all(pairs, detail),
            detail,
        )?;
    }
    Ok(())
}
