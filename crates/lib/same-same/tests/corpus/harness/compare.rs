//! The run of every pair of a corpus through the library's public interface:
//! each re-layout against its original, each mutant against its original and
//! against each re-layout, with the properties that each answer must hold.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

use same_same::{
    Answer, Comparer, Detail, Fingerprint, Format, Input, Method, Named, NamedSet, Verdict,
};

mod fences;
mod place;
mod range;
mod written;

use crate::harness::{
    cached,
    checks::comparer,
    corpus::{Corpus, Family, NAMED, Original},
    fragment,
    mutate::{self, Expect, Mutant},
    yaml11::{self, PyYaml},
};

/// How `PyYAML` reads each text of YAML, and the front matter of each text of
/// Markdown, that the corpus compares, by the text's bytes.
type Readings = HashMap<Vec<u8>, String>;

/// What a pair must answer.
enum Want<'a> {
    /// A re-layout by a run, which may differ in the run's named things.
    Layout { allow: &'a [String] },
    /// A pair that a limit lists: a false difference, which may read as
    /// different, or as the same apart from the run's named things.
    Limit { allow: &'a [String] },
    /// A real change: neither `Same` nor `SameApartFrom`.
    Changed,
    /// `SameApartFrom` exactly these named things.
    Exactly(&'a [&'static str]),
    /// Two fragments that differ only in their common indentation: `Same`.
    Indented,
    /// Two fragments as written, which must read as the two whole texts
    /// read, and, where `changed`, not as the same.
    Written { changed: bool },
    /// The code of a fence and the same fence in a re-layout, which may
    /// differ in the run's named things, by any method, and may read as
    /// different where `limits.tsv` lists the re-layout as a limit.
    Fence { allow: &'a [String], limited: bool },
}

pub(super) struct Pair<'a> {
    pub(super) a: &'a [u8],
    pub(super) b: &'a [u8],
    /// What the pair is, for the report: the run, or the mutation's kind and
    /// line, and the re-layout that it stands against.
    what: String,
    /// The column of the tally.
    source: String,
    want: Want<'a>,
    /// The line of a mutant's change, for a mutant of a real change against
    /// its original, whose first place the run checks.
    line: Option<usize>,
    /// How both texts are marked.
    pub(super) mark: Mark,
}

/// How the texts of a pair are marked: whole texts, fragments, or fragments
/// as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Whole,
    Fragment,
    Written,
}

#[derive(Default)]
struct Tally {
    counts: BTreeMap<(String, String), [usize; 5]>,
    failures: Vec<String>,
    notes: Vec<String>,
    /// The mutants that equal a re-layout of their original by bytes.
    dropped: usize,
    /// The pairs of a mutant and a re-layout whose formatter changed the meaning.
    skipped: usize,
    /// For each format, the mutants of a real change that read as different
    /// by meaning, and those whose first place holds the line of the change.
    places: BTreeMap<String, [usize; 2]>,
    /// The mutants whose first place doesn't hold the line of the change.
    misses: Vec<String>,
    /// For each format, the regions that are whole as ranges, and the
    /// others by why they aren't.
    ranges: BTreeMap<(String, String), usize>,
}

const COLUMNS: [&str; 5] = ["Same", "SameApartFrom", "Different", "Unknown", "other"];

fn family_of(format: Format) -> Option<Family> {
    match format {
        Format::Markdown => Some(Family::Markdown),
        Format::Json | Format::Jsonc => Some(Family::Json),
        Format::Toml => Some(Family::Toml),
        Format::Yaml => Some(Family::Yaml),
        Format::JavaScript
        | Format::Jsx
        | Format::TypeScript
        | Format::Tsx
        | Format::TypeScriptDeclaration => Some(Family::Script),
        _ => None,
    }
}

pub(super) fn formats(on: &[Family]) -> Vec<Format> {
    Format::ALL
        .iter()
        .copied()
        .filter(|format| family_of(*format).is_some_and(|family| on.contains(&family)))
        .collect()
}

fn named_set(names: &[&str]) -> NamedSet {
    names
        .iter()
        .map(|name| Named::from_name(name).expect("a stable name"))
        .collect()
}

fn names_of(set: NamedSet) -> Vec<&'static str> {
    set.iter().map(Named::name).collect()
}

fn verdict_text(verdict: &Verdict) -> String {
    match verdict {
        Verdict::Same => "Same".to_owned(),
        Verdict::SameApartFrom(set) => format!("SameApartFrom({})", names_of(*set).join("+")),
        Verdict::Different => "Different".to_owned(),
        Verdict::Unknown => "Unknown".to_owned(),
        other => format!("{other:?}"),
    }
}

fn method_text(method: &Method) -> String {
    match method {
        Method::Meaning { rules } => format!("Meaning({})", rules.tag()),
        Method::Bytes => "Bytes".to_owned(),
        other => format!("{other:?}"),
    }
}

/// The named things of a verdict that holds the texts the same, or none for a
/// verdict that doesn't.
fn same_apart_from(verdict: &Verdict) -> Option<Vec<&'static str>> {
    match verdict {
        Verdict::Same => Some(Vec::new()),
        Verdict::SameApartFrom(set) => Some(names_of(*set)),
        _ => None,
    }
}

fn crlf(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|w| w == b"\r\n")
}

fn mark(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xef\xbb\xbf")
}

/// The failures of one answer against what its pair must answer, the
/// properties of the formats' contract and of the fingerprints.
fn failures(
    pair: &Pair<'_>,
    answer: &Answer,
    fa: &Fingerprint,
    fb: &Fingerprint,
) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    let same = same_apart_from(&answer.verdict);
    let meaning = matches!(answer.method, Method::Meaning { .. });
    match (&pair.want, &same) {
        // sokf-tests: FMT_P-2
        (Want::Layout { allow } | Want::Limit { allow }, Some(named)) => {
            let extra: Vec<_> = named
                .iter()
                .filter(|n| {
                    !allow.iter().any(|a| a == *n)
                        && !["line-endings", "byte-order-mark"].contains(n)
                })
                .collect();
            if !extra.is_empty() {
                found.push((
                    "FMT_P-2",
                    format!("a named thing that the run doesn't cause: {extra:?}"),
                ));
            }
            if !meaning {
                found.push((
                    "FMT-9",
                    "a re-layout that reads as the same, but not by meaning".to_owned(),
                ));
            }
        }
        (Want::Layout { .. }, None) => {
            found.push((
                "FMT_P-2",
                "a re-layout that doesn't read as the same".to_owned(),
            ));
        }
        // sokf-tests: FMT_P-1
        // sokf-tests: FMT_P-4
        (Want::Changed, Some(_)) => {
            found.push(("FMT_P-1", "a real change that reads as the same".to_owned()));
        }
        // sokf-tests: FMT_P-3
        // sokf-tests: FMT_P-11
        (Want::Exactly(want), _) => {
            let mut want = want.to_vec();
            want.sort_unstable();
            let mut got = same.clone().unwrap_or_default();
            got.sort_unstable();
            if same.is_none() || got != want {
                found.push(("FMT_P-3", format!("a change of {} alone", want.join("+"))));
            } else if !meaning {
                found.push((
                    "FMT-9",
                    "a change of a named thing that reads as the same, but not by meaning"
                        .to_owned(),
                ));
            }
        }
        (Want::Fence { allow, .. }, Some(named)) => {
            let extra: Vec<_> = named
                .iter()
                .filter(|n| {
                    !allow.iter().any(|a| a == *n)
                        && !["line-endings", "byte-order-mark"].contains(n)
                })
                .collect();
            if !extra.is_empty() {
                found.push((
                    "FMT_P-2",
                    format!("a named thing that the run doesn't cause in a fence: {extra:?}"),
                ));
            }
        }
        (Want::Fence { limited: false, .. }, None) => {
            found.push((
                "FMT_P-2",
                "the code of a re-laid fence doesn't read as the same".to_owned(),
            ));
        }
        // sokf-tests: CMP-11_AC-5
        (Want::Indented, _) => {
            if answer.verdict != Verdict::Same {
                found.push((
                    "CMP-11_AC-5",
                    "a fragment that differs only in its indentation isn't the same".to_owned(),
                ));
            }
        }
        (Want::Written { changed: true }, Some(_)) => {
            found.push((
                "FMT_P-1",
                "a real change that reads as the same as written".to_owned(),
            ));
        }
        (
            Want::Changed
            | Want::Limit { .. }
            | Want::Fence { limited: true, .. }
            | Want::Written { changed: true },
            None,
        )
        | (Want::Written { changed: false }, _) => {}
    }
    found.extend(byte_failures(pair, same.as_ref(), &answer.verdict));
    found.extend(fingerprint_failures(same.as_ref(), &answer.verdict, fa, fb));
    found
}

/// The failures of the named things of the rules for bytes, by the texts' own
/// line endings and byte order marks.
fn byte_failures(
    pair: &Pair<'_>,
    same: Option<&Vec<&'static str>>,
    verdict: &Verdict,
) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    if let Some(named) = same {
        // sokf-tests: FMT_P-9
        let endings = crlf(pair.a) || crlf(pair.b);
        if named.contains(&"line-endings") && !endings {
            found.push((
                "FMT_P-9",
                "line-endings for two texts without a CRLF".to_owned(),
            ));
        }
        if crlf(pair.a) != crlf(pair.b) && !named.contains(&"line-endings") {
            found.push((
                "FMT_P-9",
                "no line-endings where one text alone holds a CRLF".to_owned(),
            ));
        }
        // sokf-tests: FMT_P-10
        if named.contains(&"byte-order-mark") != (mark(pair.a) != mark(pair.b)) {
            found.push((
                "FMT_P-10",
                "byte-order-mark where one text alone doesn't start with the mark".to_owned(),
            ));
        }
        if matches!(verdict, Verdict::SameApartFrom(set) if set.is_empty()) {
            found.push(("CMP-6_AC-3", "SameApartFrom an empty set".to_owned()));
        }
    }
    found
}

/// The failures of the fingerprints of a pair against the answer of `compare`.
fn fingerprint_failures(
    same: Option<&Vec<&'static str>>,
    verdict: &Verdict,
    fa: &Fingerprint,
    fb: &Fingerprint,
) -> Vec<(&'static str, String)> {
    let mut found = Vec::new();
    if fa.method() == fb.method() {
        // sokf-tests: CMP_P-1
        let answer_verdict = verdict;
        let verdict = fa.compare(fb);
        if verdict != *answer_verdict {
            found.push((
                "CMP_P-1",
                format!("the fingerprints give {}", verdict_text(&verdict)),
            ));
        }
        // sokf-tests: CMP_P-2
        for bits in 0_u32..1 << NAMED.len() {
            let fold: Vec<&str> = NAMED
                .iter()
                .enumerate()
                .filter(|(i, _)| bits & (1 << i) != 0)
                .map(|(_, n)| *n)
                .collect();
            let equal = fa
                .folded(named_set(&fold))
                .compare(&fb.folded(named_set(&fold)))
                == Verdict::Same;
            let expected = same
                .as_ref()
                .is_some_and(|named| named.iter().all(|n| fold.contains(n)));
            if equal != expected {
                found.push((
                    "CMP_P-2",
                    format!(
                        "the folded fingerprints of {{{}}} are equal: {equal}",
                        fold.join("+")
                    ),
                ));
                break;
            }
        }
    }
    found
}

/// The pairs of one original: each re-layout against it, each mutant against
/// it, and each mutant of a real change against each re-layout that keeps the
/// meaning, with the number of pairs left out because `limits.tsv` lists the
/// re-layout as `changed`. The list rests on what the formatter does, never on
/// the library's answers, so the library chooses none of its own pairs.
fn pairs<'a>(
    corpus: &'a Corpus,
    original: &'a Original,
    relaid: &'a [(String, Vec<u8>)],
    mutants: &'a [Mutant],
) -> (Vec<Pair<'a>>, usize) {
    let mut found = Vec::new();
    let mut skipped = 0;
    for (run, bytes) in relaid {
        let r = corpus.runs.iter().find(|r| &r.name == run).expect("a run");
        // A re-layout that changed the meaning must itself read as different.
        let want = match corpus.limit(run, &original.path) {
            Some(limit) if limit.changed => Want::Changed,
            Some(_) => Want::Limit { allow: &r.allow },
            None => Want::Layout { allow: &r.allow },
        };
        found.push(Pair {
            a: &original.bytes,
            b: bytes,
            what: run.clone(),
            source: run.clone(),
            want,
            line: None,
            mark: Mark::Whole,
        });
    }
    for mutant in mutants {
        let what = format!(
            "{} at line {} ({:?} to {:?})",
            mutant.kind, mutant.line, mutant.before, mutant.after
        );
        let want = match &mutant.expect {
            Expect::Changed => Want::Changed,
            Expect::Named(named) => Want::Exactly(named),
        };
        let changed = want_is_changed(&want);
        found.push(Pair {
            a: &mutant.bytes,
            b: &original.bytes,
            what: what.clone(),
            source: format!("mutant {}", mutant.kind),
            want,
            line: changed.then_some(mutant.line),
            mark: Mark::Whole,
        });
        if !changed {
            continue;
        }
        for (run, bytes) in relaid {
            if corpus
                .limit(run, &original.path)
                .is_some_and(|limit| limit.changed)
            {
                skipped += 1;
                continue;
            }
            found.push(Pair {
                a: &mutant.bytes,
                b: bytes,
                what: format!("{what} against {run}"),
                source: "mutant against re-layouts".to_owned(),
                want: Want::Changed,
                line: None,
                mark: Mark::Whole,
            });
        }
    }
    (found, skipped)
}

/// The pair of two fragments: a region against its indented copy, which
/// must read as the same, or against the indented cut of a mutant, which
/// must not.
fn fragment_pair(fragments: &fragment::Fragments) -> Pair<'_> {
    let (first, count) = fragments.lines;
    let region = format!("the fragment of lines {first} to {}", first + count - 1);
    let (what, source, want) = match &fragments.mutant {
        None => (
            format!("{region}, indented"),
            "fragment indented".to_owned(),
            Want::Indented,
        ),
        Some(mutant) => (
            format!(
                "{region}, against the {} at line {} ({:?} to {:?}), indented",
                mutant.kind, mutant.line, mutant.before, mutant.after
            ),
            "fragment of a mutant".to_owned(),
            Want::Changed,
        ),
    };
    Pair {
        a: &fragments.region,
        b: &fragments.other,
        what,
        source,
        want,
        mark: Mark::Fragment,
        line: None,
    }
}

/// The pairs of the fragments of an original: each region against its
/// indented copy or a mutant's cut, and the same as fragments as written.
fn fragment_pairs<'a>(fragments: &'a [fragment::Fragments], original: &Original) -> Vec<Pair<'a>> {
    let mut pairs: Vec<Pair<'a>> = fragments.iter().map(fragment_pair).collect();
    pairs.extend(
        fragments
            .iter()
            .filter_map(|f| written::written_pair(f, original)),
    );
    pairs
}

fn want_is_changed(want: &Want<'_>) -> bool {
    matches!(want, Want::Changed)
}

/// Whether the library builds a comparer for each format of a family, which it
/// does only where the format's reader is compiled.
pub fn built(family: Family) -> bool {
    Comparer::builder()
        .formats(formats(&[family]))
        .build()
        .is_ok()
}

/// An input of the bytes of a pair, marked as the pair's texts are.
pub(super) fn input<'a>(bytes: &'a [u8], name: &'a str, mark: Mark) -> Input<'a> {
    let input = Input::bytes(bytes, name);
    match mark {
        Mark::Whole => input,
        Mark::Fragment => input.fragment(),
        Mark::Written => input.fragment_as_written(),
    }
}

/// Compares the pairs of one original, each with a comparer of its own, so that
/// no answer comes from a fingerprint that the cache kept.
fn run_original(
    corpus: &Corpus,
    original: &Original,
    formats: &[Format],
    readings: &Readings,
    tally: &Mutex<Tally>,
) {
    let relaid: Vec<(String, Vec<u8>)> = corpus
        .relayouts(original)
        .into_iter()
        .map(|r| (corpus.runs[r.run].name.clone(), r.bytes))
        .collect();
    // A mutant that equals a re-layout of its original by bytes is no mutant.
    // A mutant of a real change that equals a re-layout which limits.tsv doesn't
    // list as `changed` says that the formatter changed the meaning unlisted,
    // or that the mutation is no real change: either needs a person.
    let mut mutants = mutate::mutants(original);
    let mut equal = Vec::new();
    for mutant in &mutants {
        for (run, bytes) in &relaid {
            let listed = corpus.limit(run, &original.path).is_some_and(|l| l.changed);
            if *bytes == mutant.bytes && mutant.expect == Expect::Changed && !listed {
                equal.push(format!(
                    "FMT_P-1 {}/{} [{} at line {}]: the mutant equals the re-layout of {run}, which limits.tsv doesn't list as changed",
                    corpus.name, original.path, mutant.kind, mutant.line
                ));
            }
        }
    }
    let made = mutants.len();
    mutants.retain(|m| !relaid.iter().any(|(_, bytes)| *bytes == m.bytes));
    let dropped = made - mutants.len();
    let name = original.path.as_str();
    let printer = comparer(formats);
    let fingerprint = |bytes: &[u8], mark| printer.fingerprint(&input(bytes, name, mark));
    let (mut pairs, skipped) = pairs(corpus, original, &relaid, &mutants);
    let fragments = fragment::fragments(original, &mutants);
    pairs.extend(fragment_pairs(&fragments, original));
    let mut local = Tally::of(dropped, skipped, equal);
    range::check_ranges(
        (&corpus.name, original, &mutants),
        &fragments,
        formats,
        &mut local,
    );
    cached::through_a_folder(&mut local.failures, &corpus.name, name, formats, &pairs);
    for pair in pairs {
        let answer = comparer(formats).compare(
            &input(pair.a, name, pair.mark),
            &input(pair.b, name, pair.mark),
            Detail::Verdict,
        );
        let column = match answer.verdict {
            Verdict::Same => 0,
            Verdict::SameApartFrom(_) => 1,
            Verdict::Different => 2,
            Verdict::Unknown => 3,
            _ => 4,
        };
        let key = (original.family.tag().to_owned(), pair.source.clone());
        local.counts.entry(key).or_default()[column] += 1;
        let (fa, fb) = (
            fingerprint(pair.a, pair.mark),
            fingerprint(pair.b, pair.mark),
        );
        for (property, why) in failures(&pair, &answer, &fa, &fb) {
            local.failures.push(format!(
                "{property} {}/{name} [{}]: {why}; the library answered {} by {}, notes {:?}",
                corpus.name,
                pair.what,
                verdict_text(&answer.verdict),
                method_text(&answer.method),
                answer.notes
            ));
        }
        written::check_written(&pair, &answer, formats, (&corpus.name, name), &mut local);
        place::check_place(&pair, &answer, formats, original, &mut local);
        // sokf-tests: FMT_P-14
        if let (Some(ra), Some(rb)) = (readings.get(pair.a), readings.get(pair.b))
            && yaml11::wrong_same(&answer.verdict, ra, rb)
        {
            local.failures.push(format!(
                "FMT_P-14 {}/{name} [{}]: PyYAML reads {ra} against {rb}, and the library answered {} by {}",
                corpus.name,
                pair.what,
                verdict_text(&answer.verdict),
                method_text(&answer.method),
            ));
        }
        if matches!(pair.want, Want::Limit { .. }) && same_apart_from(&answer.verdict).is_some() {
            local.notes.push(format!(
                "{}/{name} [{}]: the limit no longer holds",
                corpus.name, pair.what
            ));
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
    tally.notes.extend(local.notes);
    tally.dropped += local.dropped;
    tally.skipped += local.skipped;
    tally.add_places(local.places, local.misses, local.ranges);
}

impl Tally {
    /// The tally of one original, with its mutants left out and its first
    /// failures.
    fn of(dropped: usize, skipped: usize, failures: Vec<String>) -> Tally {
        Tally {
            failures,
            dropped,
            skipped,
            ..Tally::default()
        }
    }

    /// Adds the counts of the first places of one original, its misses, and
    /// the counts of its ranges.
    fn add_places(
        &mut self,
        places: BTreeMap<String, [usize; 2]>,
        misses: Vec<String>,
        ranges: BTreeMap<(String, String), usize>,
    ) {
        for (family, counts) in places {
            let entry = self.places.entry(family).or_default();
            for (total, count) in entry.iter_mut().zip(counts) {
                *total += count;
            }
        }
        self.misses.extend(misses);
        for (key, count) in ranges {
            *self.ranges.entry(key).or_default() += count;
        }
    }
}

/// Runs every pair of a corpus for the families `on`, prints the counts of
/// each answer for each format and source and every pair that failed, and
/// fails on any failure.
pub fn run(corpus: &Corpus, on: &[Family]) {
    let started = Instant::now();
    let formats = formats(on);
    let originals: Vec<&Original> = corpus
        .originals
        .iter()
        .filter(|o| on.contains(&o.family))
        .inspect(|o| {
            // The harness chooses the originals by its own reading of their
            // names, and the library must read each in the same family.
            assert_eq!(
                Format::from_name(&o.path).and_then(family_of),
                Some(o.family),
                "{}/{}: the library reads this name in another family",
                corpus.name,
                o.path
            );
        })
        .collect();
    // A comparer for the formats, which fails at once where one isn't built.
    comparer(&formats);
    let readings = pyyaml_readings(corpus, &originals);
    let next = AtomicUsize::new(0);
    let tally = Mutex::new(Tally::default());
    let workers = thread::available_parallelism().map_or(4, usize::from);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while let Some(original) = originals.get(next.fetch_add(1, Ordering::Relaxed)) {
                    run_original(corpus, original, &formats, &readings, &tally);
                }
            });
        }
    });
    fences::run_fences(corpus, on, &formats, &tally);
    let tally = tally.into_inner().expect("the tally");
    println!(
        "{}: {} originals of {:?} in {:.1} s",
        corpus.name,
        originals.len(),
        on.iter().map(|f| f.tag()).collect::<Vec<_>>(),
        started.elapsed().as_secs_f64()
    );
    println!(
        "{:<6} {:<28} {}",
        "format",
        "source",
        COLUMNS.map(|c| format!("{c:>14}")).join("")
    );
    for ((family, source), counts) in &tally.counts {
        println!(
            "{family:<6} {source:<28} {}",
            counts.map(|c| format!("{c:>14}")).join("")
        );
    }
    println!(
        "{}: {} mutants left out for the bytes of a re-layout, {} pairs of a mutant and a re-layout that changed the meaning left out",
        corpus.name, tally.dropped, tally.skipped
    );
    for (family, [count, holding]) in &tally.places {
        let share = if *count == 0 {
            100.0
        } else {
            100.0 * f64::from(u32::try_from(*holding).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(*count).unwrap_or(u32::MAX))
        };
        println!(
            "{}: the first place holds the line of the change for {holding} of {count} mutants of {family} ({share:.1}%)",
            corpus.name
        );
    }
    range::print_ranges(&corpus.name, &tally.ranges);
    for miss in &tally.misses {
        println!("place: {miss}");
    }
    for note in &tally.notes {
        println!("note: {note}");
    }
    for failure in &tally.failures {
        println!("{failure}");
    }
    assert!(
        tally.failures.is_empty(),
        "{} pairs of {} failed; the lines above name each",
        tally.failures.len(),
        corpus.name
    );
}

/// How `PyYAML` reads each text of YAML of the originals, their re-layouts and
/// their mutants, and the front matter of each such text of Markdown, through
/// one run of `PyYAML`. Where no `PyYAML` is there, it says so and reads none,
/// as in a clone of the public mirror, which holds no script of the project;
/// the task `pr:check:corpus` names one, so that the check runs there.
fn pyyaml_readings(corpus: &Corpus, originals: &[&Original]) -> Readings {
    let checked: Vec<&&Original> = originals
        .iter()
        .filter(|o| matches!(o.family, Family::Yaml | Family::Markdown))
        .collect();
    if checked.is_empty() {
        return Readings::new();
    }
    let Some(reader) = PyYaml::find() else {
        println!(
            "{}: the check of YAML against PyYAML didn't run, because no PyYAML is there: run `mise run setup`",
            corpus.name
        );
        return Readings::new();
    };
    let mut texts: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for original in checked {
        let mut all: Vec<Vec<u8>> = vec![original.bytes.clone()];
        all.extend(corpus.relayouts(original).into_iter().map(|r| r.bytes));
        all.extend(mutate::mutants(original).into_iter().map(|m| m.bytes));
        for bytes in all {
            let yaml = match original.family {
                Family::Markdown => yaml11::front_matter(&bytes).map(<[u8]>::to_vec),
                _ => Some(bytes.clone()),
            };
            if let Some(yaml) = yaml {
                texts.push((bytes, yaml));
            }
        }
    }
    texts.sort();
    texts.dedup();
    let yaml: Vec<&[u8]> = texts.iter().map(|(_, yaml)| yaml.as_slice()).collect();
    let read = reader.readings(&yaml);
    println!(
        "{}: PyYAML read {} texts of YAML and front matter",
        corpus.name,
        read.len()
    );
    texts
        .into_iter()
        .map(|(bytes, _)| bytes)
        .zip(read)
        .collect()
}
