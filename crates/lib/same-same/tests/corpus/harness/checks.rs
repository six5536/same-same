//! The checks of a corpus: that its files agree with its lists, that its
//! mutations make the same mutants each time, and the run of every pair
//! through the library.

use std::collections::BTreeMap;

use crate::harness::{
    corpus::{Corpus, Family, NAMED, files},
    mutate::{self, Expect},
};

/// The cargo features whose formats the corpus test compares, by the feature's
/// name. A format's issue adds its feature here when it builds the format's
/// reader, so that the switch of each format's part stands in one place; the
/// corpus test fails where a listed format's reader isn't built, and names each
/// built reader that the list leaves out.
pub const READERS: &[&str] = &["markdown", "json", "toml", "yaml", "javascript"];

/// The families in whose formats the comparers read the fences of Markdown:
/// every family of `READERS` whose reader is built, whichever families a run
/// compares, as a tool that turns every format on reads them.
pub fn fence_families() -> &'static [Family] {
    static FENCES: std::sync::OnceLock<Vec<Family>> = std::sync::OnceLock::new();
    FENCES.get_or_init(|| {
        [
            Family::Markdown,
            Family::Json,
            Family::Toml,
            Family::Yaml,
            Family::Script,
        ]
        .into_iter()
        .filter(|family| {
            READERS.contains(&family.feature()) && crate::harness::compare::built(*family)
        })
        .collect()
    })
}

/// A comparer of the formats, which reads the fences of Markdown in the
/// formats of `fence_families`.
pub fn comparer(formats: &[same_same::Format]) -> same_same::Comparer {
    same_same::Comparer::builder()
        .formats(formats.iter().copied())
        .fences(crate::harness::compare::formats(fence_families()))
        .build()
        .unwrap_or_else(|e| panic!("READERS lists a format whose reader isn't built: {e:?}"))
}

/// The families of formats that the corpus test compares by meaning.
pub fn families_on() -> Vec<Family> {
    let built = [
        ("markdown", cfg!(feature = "markdown")),
        ("json", cfg!(feature = "json")),
        ("toml", cfg!(feature = "toml")),
        ("yaml", cfg!(feature = "yaml")),
        ("javascript", cfg!(feature = "javascript")),
    ];
    let compiled = |feature: &str| built.iter().any(|&(name, on)| name == feature && on);
    [
        Family::Markdown,
        Family::Json,
        Family::Toml,
        Family::Yaml,
        Family::Script,
    ]
    .into_iter()
    .filter(|family| READERS.contains(&family.feature()))
    .inspect(|family| {
        // A format that the list switches on and the build leaves out would
        // pass with no pair compared.
        assert!(
            compiled(family.feature()),
            "READERS lists `{}`, which this build doesn't compile: run with --all-features",
            family.feature()
        );
    })
    .filter(|family| chosen(family.feature()))
    .collect()
}

/// Whether the variable `CORPUS_FORMATS`, a list of features' names split by
/// commas, chooses a feature, as it chooses each where it is unset, so that a
/// run can compare one format's part alone.
fn chosen(feature: &str) -> bool {
    std::env::var("CORPUS_FORMATS").map_or(true, |list| {
        let names: Vec<&str> = list.split(',').map(str::trim).collect();
        for name in &names {
            assert!(
                ["markdown", "json", "toml", "yaml", "javascript"].contains(name),
                "CORPUS_FORMATS names `{name}`, which is no feature of a format"
            );
        }
        names.contains(&feature)
    })
}

/// The problems of a corpus's files against its manifest, its runs and its
/// limits.
pub fn problems(corpus: &Corpus) -> Vec<String> {
    let mut found = Vec::new();
    let listed: Vec<&str> = corpus.originals.iter().map(|o| o.path.as_str()).collect();
    let on_disk = files(&corpus.root.join("orig"));
    for path in &on_disk {
        if !listed.contains(&path.as_str()) {
            found.push(format!("{}/orig/{path}: not in the manifest", corpus.name));
        }
    }
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != listed.len() {
        found.push(format!(
            "{}/manifest.tsv: a path is listed twice",
            corpus.name
        ));
    }
    for run in &corpus.runs {
        for name in &run.allow {
            if !NAMED.contains(&name.as_str()) {
                found.push(format!(
                    "runs.tsv: {} allows the unknown named thing {name}",
                    run.name
                ));
            }
        }
        for family in &run.families {
            if !["md", "json", "toml", "yaml", "js"].contains(&family.as_str()) {
                found.push(format!(
                    "runs.tsv: {} names the unknown format {family}",
                    run.name
                ));
            }
        }
    }
    found.extend(relayout_problems(corpus));
    found
}

/// The problems of a corpus's re-layouts and limits against its originals and
/// runs.
fn relayout_problems(corpus: &Corpus) -> Vec<String> {
    let mut found = Vec::new();
    let relaid = files(&corpus.root.join("relaid"));
    let mut read = 0;
    for original in &corpus.originals {
        for relayout in corpus.relayouts(original) {
            read += 1;
            if relayout.bytes == original.bytes {
                let run = &corpus.runs[relayout.run].name;
                found.push(format!(
                    "{}/relaid/{run}/{}: the same as its original",
                    corpus.name, original.path
                ));
            }
        }
    }
    if read != relaid.len() {
        found.push(format!(
            "{}: {} re-layouts belong to no original and run",
            corpus.name,
            relaid.len() - read
        ));
    }
    for path in &relaid {
        let (run, original) = path.split_once('/').unwrap_or((path, ""));
        let Some(r) = corpus.runs.iter().find(|r| r.name == run) else {
            found.push(format!(
                "{}/relaid/{path}: no run is named {run}",
                corpus.name
            ));
            continue;
        };
        match corpus.originals.iter().find(|o| o.path == original) {
            None => found.push(format!(
                "{}/relaid/{path}: no original has this path",
                corpus.name
            )),
            Some(o) if !r.families.iter().any(|f| f == o.family.tag()) => {
                found.push(format!(
                    "{}/relaid/{path}: {run} doesn't re-lay this format",
                    corpus.name
                ));
            }
            Some(_) => {}
        }
    }
    for limit in &corpus.limits {
        let used = relaid.iter().any(|path| {
            path.split_once('/').is_some_and(|(run, original)| {
                run == limit.run
                    && corpus
                        .limit(run, original)
                        .is_some_and(|l| l.pattern == limit.pattern)
            })
        });
        let what = format!("{} {}", limit.run, limit.pattern);
        if !used {
            found.push(format!(
                "{}/limits.tsv: {what} matches no re-layout",
                corpus.name
            ));
        }
        if limit.reason.len() < 12 {
            found.push(format!(
                "{}/limits.tsv: {what} gives no reason",
                corpus.name
            ));
        }
    }
    let changed = corpus.limits.iter().filter(|l| l.changed).count();
    println!(
        "{}: {} limits, {changed} of them where the formatter changed the meaning",
        corpus.name,
        corpus.limits.len()
    );
    found
}

/// Fails where a corpus's files disagree with its lists.
pub fn check_files(name: &str) {
    let corpus = Corpus::load(name);
    let found = problems(&corpus);
    assert!(found.is_empty(), "{found:#?}");
}

/// The kinds of real change of FMT_P-1 that each family must make on its
/// corpus, by the names of the mutations; `name` and `key` stand for each other.
const SAFETY_KINDS: [&[&str]; 7] = [
    &["value"],
    &["name", "key"],
    &["word"],
    &["operator"],
    &["order"],
    &["comment"],
    &["removal"],
];

/// Fails where a mutation changes nothing, makes another mutant on a second
/// run, or where a family makes no mutant of a kind of the safety property.
pub fn check_mutants(name: &str) {
    let corpus = Corpus::load(name);
    let mut counts: BTreeMap<(Family, &str), usize> = BTreeMap::new();
    let mut found = Vec::new();
    let mut equal = 0;
    for original in &corpus.originals {
        let first = mutate::mutants(original);
        let second = mutate::mutants(original);
        let relaid = corpus.relayouts(original);
        equal += first
            .iter()
            .filter(|m| relaid.iter().any(|r| r.bytes == m.bytes))
            .count();
        for (a, b) in first.iter().zip(&second) {
            if a.bytes != b.bytes || a.kind != b.kind {
                found.push(format!(
                    "{}: {} made another mutant on its second run",
                    original.path, a.kind
                ));
            }
        }
        if first.len() != second.len() {
            found.push(format!(
                "{}: the mutations made another number of mutants",
                original.path
            ));
        }
        for mutant in &first {
            if mutant.bytes == original.bytes {
                found.push(format!(
                    "{}: {} at line {} ({:?} to {:?}) changed nothing",
                    original.path, mutant.kind, mutant.line, mutant.before, mutant.after
                ));
            }
            if let Expect::Named(named) = &mutant.expect
                && named.iter().any(|n| !NAMED.contains(n))
            {
                found.push(format!(
                    "{}: {} names an unknown named thing",
                    original.path, mutant.kind
                ));
            }
            *counts.entry((original.family, mutant.kind)).or_default() += 1;
        }
    }
    let families: Vec<Family> = {
        let mut all: Vec<Family> = corpus.originals.iter().map(|o| o.family).collect();
        all.sort();
        all.dedup();
        all
    };
    for family in families {
        for kinds in SAFETY_KINDS {
            if !kinds
                .iter()
                .any(|kind| counts.contains_key(&(family, *kind)))
            {
                found.push(format!(
                    "{}: no {} mutant of {}",
                    corpus.name,
                    kinds.join(" or "),
                    family.tag()
                ));
            }
        }
    }
    for ((family, kind), count) in &counts {
        println!("{} {:<5} {kind:<16} {count}", corpus.name, family.tag());
    }
    println!(
        "{}: {equal} mutants equal a re-layout of their original, which the run leaves out",
        corpus.name
    );
    assert!(found.is_empty(), "{found:#?}");
}

/// Runs every pair of a corpus through the library, for the formats whose
/// reader is built, and fails on any answer that breaks a property.
pub fn run(name: &str) {
    let on = families_on();
    for family in [
        Family::Markdown,
        Family::Json,
        Family::Toml,
        Family::Yaml,
        Family::Script,
    ] {
        if !READERS.contains(&family.feature()) && crate::harness::compare::built(family) {
            println!(
                "{name}: the reader of {} is built; add `{}` to READERS",
                family.tag(),
                family.feature()
            );
        }
    }
    if on.is_empty() {
        println!("{name}: READERS lists no format, so no pair is compared");
    }
    if !on.is_empty() {
        crate::harness::compare::run(&Corpus::load(name), &on);
    }
}
