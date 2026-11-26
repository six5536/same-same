//! The comparer: the builder's choices, and the steps of a comparison and of
//! a fingerprint.

use std::{fmt, ops::Range, sync::Arc};

use crate::{
    Answer, Cache, Cut, Fingerprint, Format, Input, Method, Normaliser, NormaliserId,
    NormaliserSource, Note, Place, Rules, Side, Verdict,
    bytes::{self, Prepared},
    cache::Key,
    canonical::{self, Canonical},
    input::Mark,
    range::{self, End},
    reader::{self, FenceFormats, FormatSet, ParseFailure, Reader},
    step::Normalisers,
    stream::Stream,
};

mod batch;

// sokf:begin builder
/// Compares two texts in the steps of the library, and fingerprints one. It
/// is `Send` and `Sync`, so that one comparer serves a whole command.
pub struct Comparer {
    formats: FormatSet,
    fences: FenceFormats,
    /// The reader and the rules of each format that the caller turned on,
    /// by the format's index.
    readers: [Option<Turned<'static>>; Format::COUNT],
    normalisers: Normalisers,
    cache: Cache,
}

/// Builds a comparer with the formats that the caller compares by meaning.
pub struct Builder {
    formats: FormatSet,
    fences: Option<FormatSet>,
    normaliser: Option<Arc<dyn Normaliser>>,
    #[cfg(feature = "command")]
    commands: Vec<crate::command::Configuration>,
    #[cfg(feature = "detect")]
    detect: Option<crate::Detect>,
    cache: Option<Cache>,
    #[cfg(test)]
    readers: Vec<(Format, &'static dyn Reader)>,
}

impl Comparer {
    /// A builder with no format, no normaliser, and the cache in memory.
    pub fn builder() -> Builder {
        Builder::new()
    }
}

impl Builder {
    /// The formats that this caller compares by meaning; none by default.
    #[must_use]
    pub fn formats(mut self, formats: impl IntoIterator<Item = Format>) -> Self {
        self.formats = formats.into_iter().collect();
        self
    }

    /// The formats that a Markdown fence is read in, by its tag; by default
    /// the formats of `formats`.
    #[must_use]
    pub fn fences(mut self, formats: impl IntoIterator<Item = Format>) -> Self {
        self.fences = Some(formats.into_iter().collect());
        self
    }

    /// The cache; by default `Cache::memory`, for the comparer's life, with
    /// at most 50,000 entries; `Cache::none` turns it off.
    #[must_use]
    pub fn cache(mut self, cache: Cache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Fails where a format or a fence format that the caller names isn't
    /// compiled.
    pub fn build(self) -> Result<Comparer, BuildError> {
        self.build_comparer()
    }
}

/// A format or a fence format that the caller named and that the build
/// doesn't compile, with the cargo feature that compiles it.
#[derive(Debug)]
pub struct BuildError {
    format: Format,
}

impl BuildError {
    /// The format that the build doesn't compile.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The cargo feature that compiles the format.
    pub fn feature(&self) -> &'static str {
        self.format.feature()
    }
}
// sokf:end builder

// sokf:begin builder-normaliser
impl Builder {
    /// A normaliser that the tool passes in, for the texts that the library
    /// doesn't compare by meaning, after the configured commands and
    /// formatters: where none serves the texts, or it gave no answer.
    #[must_use]
    pub fn normaliser(mut self, normaliser: Arc<dyn Normaliser>) -> Self {
        self.normaliser = Some(normaliser);
        self
    }
}
// sokf:end builder-normaliser

// sokf:begin builder-command
impl Builder {
    /// A configured command, which runs as written; the caller gives its
    /// commands and formatters in order, and the last whose patterns match
    /// a name, and whose preset lists it where it has one, serves it.
    #[cfg(feature = "command")]
    #[must_use]
    pub fn command(mut self, command: crate::Command) -> Self {
        self.commands
            .push(crate::command::Configuration::Command(command));
        self
    }
}
// sokf:end builder-command

// sokf:begin builder-formatter
impl Builder {
    /// A configured formatter, which runs a formatter that the library
    /// knows with the library's settings and the project's configuration
    /// as its `settings` say, in the caller's order among the commands.
    #[cfg(feature = "command")]
    #[must_use]
    pub fn formatter(mut self, formatter: crate::ConfiguredFormatter) -> Self {
        self.commands
            .push(crate::command::Configuration::Formatter(formatter));
        self
    }
}
// sokf:end builder-formatter

// sokf:begin builder-detect
impl Builder {
    /// The detection of the formatter of a project's root, for the texts
    /// that no earlier step answers; none by default.
    #[cfg(feature = "detect")]
    #[must_use]
    pub fn detect(mut self, detect: crate::Detect) -> Self {
        self.detect = Some(detect);
        self
    }
}
// sokf:end builder-detect

// sokf:begin compare
impl Comparer {
    /// Compares two inputs. `Detail::Verdict` lets two cached fingerprints
    /// answer without a parse.
    pub fn compare(&self, a: &Input<'_>, b: &Input<'_>, detail: Detail) -> Answer {
        // sokf-implements: CMP-4_AC-7
        let mut answers = self.compare_batch(&[(a, b)], detail);
        answers.pop().expect("one answer for one pair")
    }
}

/// How much of an answer the caller asks for.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Detail {
    /// The answer without a place.
    #[default]
    Verdict,
    /// The answer with the first place of a difference.
    FirstPlace,
}
// sokf:end compare

// sokf:begin batch
impl Comparer {
    /// Compares each pair, with one result for each pair in the order of the
    /// call.
    pub fn compare_all(&self, pairs: &[(Input<'_>, Input<'_>)], detail: Detail) -> Vec<Answer> {
        // sokf-implements: CMP-5_AC-1
        // sokf-implements: CMP-5_AC-2
        let pairs: Vec<(&Input<'_>, &Input<'_>)> = pairs.iter().map(|(a, b)| (a, b)).collect();
        self.compare_batch(&pairs, detail)
    }

    /// The fingerprint of each input, with one result for each input in the
    /// order of the call.
    pub fn fingerprint_all(&self, inputs: &[Input<'_>]) -> Vec<Fingerprint> {
        let inputs: Vec<&Input<'_>> = inputs.iter().collect();
        self.fingerprint_batch(&inputs)
    }
}
// sokf:end batch

// sokf:begin fingerprint
impl Comparer {
    /// The fingerprint of one text, by the method that the text reaches.
    pub fn fingerprint(&self, input: &Input<'_>) -> Fingerprint {
        let mut fingerprints = self.fingerprint_batch(&[input]);
        fingerprints.pop().expect("one fingerprint for one input")
    }
}
// sokf:end fingerprint

// sokf:begin rules
impl Comparer {
    /// The rules that this comparer applies to `format`, or none for a format
    /// that the caller didn't turn on.
    pub fn rules(&self, format: Format) -> Option<Rules> {
        self.turned(format).map(|turned| turned.rules.clone())
    }
}
// sokf:end rules

// sokf:begin normalisers
impl Comparer {
    /// The identity and the source of each normaliser that the comparer
    /// builds from the caller's rules: each configured command and formatter
    /// in the caller's order, and then the formatter that detection found;
    /// not a normaliser that the caller passed in, which is the caller's
    /// own. It starts no program: a formatter's version is the one that the
    /// `package.json` of its npm package gives, and none where only a run of
    /// the program tells it, as for every command, or where the rule can't
    /// run, such as for a configuration that doesn't merge. The first call
    /// finds each program for the comparer's life, as the first comparison
    /// would, so a program installed after it reaches the next comparer.
    ///
    /// Each identity holds the name and the settings that every answer and
    /// fingerprint through its normaliser name, and their version or none,
    /// so where it holds a version, its text is the method of each such
    /// fingerprint. A tool that keeps results of its own until a formatter
    /// changes keys them on the texts of these identities; a program
    /// upgraded in place whose version only a run tells leaves its identity
    /// as it was.
    pub fn normalisers(&self) -> Vec<(NormaliserId, NormaliserSource)> {
        self.normalisers.identities()
    }
}
// sokf:end normalisers

/// A format that the caller turned on: its reader and its rules, with their
/// tag.
#[derive(Clone)]
struct Turned<'r> {
    reader: &'r dyn Reader,
    rules: Rules,
    tag: String,
}

/// The stream of one text and its canonical form.
struct Reading {
    stream: Stream,
    canonical: Canonical,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the format `{}` isn't compiled; its cargo feature is `{}`",
            self.format.tag(),
            self.feature()
        )
    }
}

impl std::error::Error for BuildError {}

impl fmt::Debug for Comparer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Comparer")
            .field("formats", &self.formats.iter().collect::<Vec<_>>())
            .field("fences", &self.fences.formats.iter().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Builder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder")
            .field("formats", &self.formats.iter().collect::<Vec<_>>())
            .field(
                "fences",
                &self.fences.map(|fences| fences.iter().collect::<Vec<_>>()),
            )
            .finish_non_exhaustive()
    }
}

impl Builder {
    fn new() -> Builder {
        Builder {
            formats: FormatSet::default(),
            fences: None,
            normaliser: None,
            #[cfg(feature = "command")]
            commands: Vec::new(),
            #[cfg(feature = "detect")]
            detect: None,
            cache: None,
            #[cfg(test)]
            readers: Vec::new(),
        }
    }

    /// The same builder, with a reader of the tests' own for a format.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn reader(mut self, format: Format, reader: &'static dyn Reader) -> Builder {
        self.readers.push((format, reader));
        self
    }

    #[cfg_attr(
        not(test),
        expect(clippy::unused_self, reason = "the tests' readers are in it")
    )]
    fn compiled(&self, format: Format) -> Option<&'static dyn Reader> {
        #[cfg(test)]
        if let Some((_, reader)) = self.readers.iter().rev().find(|(of, _)| *of == format) {
            return Some(*reader);
        }
        reader::reader(format)
    }

    fn build_comparer(self) -> Result<Comparer, BuildError> {
        // sokf-implements: CMP-3_AC-2
        // sokf-implements: CMP-3_AC-4
        let fences = self.fences.unwrap_or(self.formats);
        for format in self.formats.iter().chain(fences.iter()) {
            if self.compiled(format).is_none() {
                return Err(BuildError { format });
            }
        }
        let fences = FenceFormats {
            formats: fences,
            depth: 0,
        };
        // sokf-implements: CMP-3_AC-1
        let mut readers: [Option<Turned<'static>>; Format::COUNT] = std::array::from_fn(|_| None);
        for format in self.formats.iter() {
            if let Some(reader) = self.compiled(format) {
                let rules = reader.rules(fences);
                let tag = rules.tag();
                readers[format.index()] = Some(Turned { reader, rules, tag });
            }
        }
        // sokf-implements: CMP-15_AC-1
        let cache = self.cache.unwrap_or_else(Cache::memory);
        Ok(Comparer {
            formats: self.formats,
            fences,
            readers,
            normalisers: Normalisers::new(
                self.normaliser,
                #[cfg(feature = "command")]
                self.commands,
                #[cfg(feature = "detect")]
                self.detect.as_ref(),
                &cache,
            ),
            cache,
        })
    }
}

impl Comparer {
    fn turned(&self, format: Format) -> Option<&Turned<'static>> {
        self.readers[format.index()].as_ref()
    }

    /// The answer by meaning in one format, or none where either text
    /// doesn't parse, with the note of each that doesn't.
    fn by_meaning(
        &self,
        format: Format,
        pair: &Pair<'_, '_>,
        detail: Detail,
        notes: &mut Vec<Note>,
    ) -> Option<Answer> {
        let turned = self.turned(format)?;
        // sokf-implements: CMP-4_AC-8
        // sokf-implements: CMP-8_AC-5
        if detail == Detail::Verdict
            && let Some(answer) = self.cached(turned, pair, notes)
        {
            return Some(answer);
        }
        let a = self.read(turned, format, pair, Side::A, notes);
        let b = self.read(turned, format, pair, Side::B, notes);
        // sokf-implements: CMP-4_AC-4
        // sokf-implements: CMP-4_AC-6
        let (a, b) = (a?, b?);
        let verdict = match a.canonical.differences(&b.canonical) {
            Some(named) => Verdict::same_apart_from(named),
            None => Verdict::Different,
        };
        // sokf-implements: CMP-8_AC-6
        // sokf-implements: CMP_P-7
        // The place comes after the verdict, from the two readings, and
        // changes nothing of the answer.
        let place = match (&verdict, detail) {
            (Verdict::Different, Detail::FirstPlace) => {
                place_by_meaning(turned, [&a, &b], pair.prepared)
            }
            _ => None,
        };
        let method = Method::Meaning {
            rules: turned.rules.clone(),
        };
        Some(Answer {
            verdict,
            method,
            place,
            notes: std::mem::take(notes),
        })
    }

    /// The format in which both texts compare by meaning, or none, with the
    /// note of each reason why there is none.
    fn meaning_format(&self, pair: &Pair<'_, '_>, notes: &mut Vec<Note>) -> Option<Format> {
        let formats = pair.inputs.map(Input::format);
        for (input, format) in pair.inputs.into_iter().zip(formats) {
            let note = match format {
                // sokf-implements: CMP-9_AC-2
                None => Note::FormatUnknown {
                    name: input.name().to_owned(),
                },
                // sokf-implements: CMP-3_AC-3
                // sokf-implements: CMP-9_AC-3
                Some(format) if self.turned(format).is_none() => Note::FormatOff { format },
                Some(_) => continue,
            };
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        match formats {
            [Some(a), Some(b)] if self.turned(a).is_some() && self.turned(b).is_some() => {
                if a == b {
                    Some(a)
                } else {
                    // sokf-implements: CMP-9_AC-4
                    notes.push(Note::FormatsDiffer { a, b });
                    None
                }
            }
            _ => None,
        }
    }

    /// The answer of two fingerprints that the cache holds, or none.
    fn cached(
        &self,
        turned: &Turned<'_>,
        pair: &Pair<'_, '_>,
        notes: &mut Vec<Note>,
    ) -> Option<Answer> {
        let mut fingerprints = Vec::new();
        for side in [Side::A, Side::B] {
            let index = side_index(side);
            let key = key(turned, pair.inputs[index]);
            match self.cache.get(&key) {
                Ok(Some(entry)) => fingerprints.push(Fingerprint::from_entry(
                    &turned.rules,
                    entry.by_meaning(&turned.rules)?,
                    &pair.prepared[index],
                )),
                Ok(None) => return None,
                Err(why) => {
                    cache_failed(notes, why);
                    return None;
                }
            }
        }
        let verdict = fingerprints[0].compare(&fingerprints[1]);
        let method = Method::Meaning {
            rules: turned.rules.clone(),
        };
        Some(Answer {
            verdict,
            method,
            place: None,
            notes: std::mem::take(notes),
        })
    }

    /// The reading of one side of a pair, which the cache keeps as a
    /// fingerprint, or none with the note of why the side has none.
    fn read(
        &self,
        turned: &Turned<'_>,
        format: Format,
        pair: &Pair<'_, '_>,
        side: Side,
        notes: &mut Vec<Note>,
    ) -> Option<Reading> {
        let index = side_index(side);
        let (input, prepared) = (pair.inputs[index], &pair.prepared[index]);
        match self.stream_of(turned, format, input, prepared, side) {
            Ok(stream) => {
                let canonical = canonical::canonical(&stream, turned.rules.named(), prepared);
                let fingerprint = Fingerprint::by_meaning(&turned.rules, &canonical);
                if let Err(why) = self
                    .cache
                    .put(key(turned, input), fingerprint.entry(&turned.rules))
                {
                    cache_failed(notes, why);
                }
                Some(Reading { stream, canonical })
            }
            Err(note) => {
                notes.extend(note);
                None
            }
        }
    }

    // sokf-implements: CMP-11_AC-2
    // sokf-implements: CMP-11_AC-3
    /// The stream of the meaning of one input, or the note of why it has
    /// none: none for a text that isn't UTF-8. A range is read through its
    /// whole file, and its region's lines alone, where the range is whole.
    fn stream_of(
        &self,
        turned: &Turned<'_>,
        format: Format,
        input: &Input<'_>,
        prepared: &Prepared<'_>,
        side: Side,
    ) -> Result<Stream, Option<Note>> {
        let text = prepared.text().ok_or(None)?;
        // sokf-implements: CMP-11_AC-4
        // sokf-implements: CMP-11_AC-11
        let parse_error = |failure: ParseFailure, fragment: bool, prepared: &Prepared<'_>| {
            Some(Note::ParseError {
                side,
                format,
                fragment,
                line: prepared.line_in_input(failure.line),
                message: failure.message,
            })
        };
        let Some(lines) = input.range() else {
            return turned
                .reader
                .read(text, input.is_fragment(), self.fences)
                .map_err(|failure| parse_error(failure, input.is_fragment(), prepared));
        };
        // sokf-implements: CMP-11_AC-10
        let file = Prepared::new(input.raw());
        let Some(whole) = file.text() else {
            return Err(Some(not_text(&file, side, format)));
        };
        let stream = turned
            .reader
            .read(whole, false, self.fences)
            .map_err(|failure| parse_error(failure, false, &file))?;
        let first = lines.start.max(1);
        let region = bytes::line_span(file.bytes(), first..lines.end.max(first));
        // sokf-implements: CMP-9_AC-5
        // sokf-implements: CMP-11_AC-9
        let not_whole = |cut: Cut, end: End| {
            Some(Note::RangeNotWhole {
                side,
                line: line_of(prepared, end),
                cut,
            })
        };
        let run = range::whole(&stream, file.bytes(), &region, turned.reader)
            .map_err(|cutting| not_whole(cutting.cut, cutting.end))?;
        // sokf-implements: CMP-11_AC-7
        let alone = turned
            .reader
            .read(text, true, self.fences)
            .map_err(|failure| parse_error(failure, true, prepared))?;
        if !range::agrees(&stream, &region, &run, &alone) {
            return Err(not_whole(Cut::Context, End::Start));
        }
        Ok(alone)
    }
}

/// The note `ParseError` of a whole file of a range that isn't UTF-8, at
/// the line where its valid UTF-8 ends; the region of a file that holds a
/// NUL byte is binary, and no step reads its text.
fn not_text(file: &Prepared<'_>, side: Side, format: Format) -> Note {
    let at = std::str::from_utf8(file.bytes())
        .err()
        .map_or(0, |error| error.valid_up_to());
    Note::ParseError {
        side,
        format,
        fragment: false,
        line: file.span(at..at).lines.start,
        message: "the whole file of the range isn't valid UTF-8".to_owned(),
    }
}

/// The line of the whole file at an end of a range's region: its first line,
/// or the line of its last byte.
fn line_of(prepared: &Prepared<'_>, end: End) -> u32 {
    let lines = prepared.span(0..prepared.bytes().len()).lines;
    match end {
        End::End if !lines.is_empty() => lines.end - 1,
        End::Start | End::End => lines.start,
    }
}

/// The two inputs of a comparison, their bytes as given, and their texts
/// after the rules for bytes.
struct Pair<'i, 'p> {
    inputs: [&'i Input<'i>; 2],
    raw: [&'p [u8]; 2],
    prepared: &'p [Prepared<'p>; 2],
}

fn side_index(side: Side) -> usize {
    match side {
        Side::A => 0,
        Side::B => 1,
    }
}

// sokf-implements: CMP-8_AC-2
/// The first place where two readings differ by meaning, as the span in each
/// input of the smallest unit of meaning that holds it, mapped back to the
/// input as given, or none where the streams don't differ. A span that a
/// reader gave beyond its text is cut to the text.
fn place_by_meaning(
    turned: &Turned<'_>,
    readings: [&Reading; 2],
    prepared: &[Prepared<'_>; 2],
) -> Option<Place> {
    let [a, b] = canonical::first_difference(
        &readings[0].stream,
        &readings[1].stream,
        turned.rules.named(),
    )?;
    let span = |prepared: &Prepared<'_>, range: Range<usize>| {
        let end = range.end.min(prepared.bytes().len());
        prepared.span(range.start.min(end)..end)
    };
    Some(Place {
        a: span(&prepared[0], a),
        b: span(&prepared[1], b),
    })
}

// sokf-implements: CMP-11_AC-5
// sokf-implements: CMP-11_AC-6
// sokf-implements: CMP-11_AC-12
// sokf-implements: NORM-1_AC-9
/// The text of an input after the rules for bytes, without its common
/// indentation where the caller marked it with `Input::fragment`, which every
/// step reads: for a range, the text of its region, whose spans map back to
/// its whole file. `raw` holds the bytes that the input stands for.
fn prepare<'p>(input: &Input<'_>, raw: &'p [u8]) -> Prepared<'p> {
    let dedent = input.mark() == Mark::Fragment;
    match input.region() {
        // sokf-implements: CMP-10_AC-5
        // The region of a file that holds a NUL byte is binary too.
        Some(region) => Prepared::region(raw, region, input.raw().contains(&0), dedent),
        None if dedent => Prepared::fragment(raw),
        None => Prepared::new(raw),
    }
}

/// The bytes that an input stands for as given, for a binary text, with the
/// map of a range's region back to its whole file.
fn as_given<'p>(input: &Input<'_>, raw: &'p [u8]) -> Prepared<'p> {
    let prepared = Prepared::as_given(raw);
    match input.region() {
        Some(region) => prepared.of_region(region),
        None => prepared,
    }
}

// sokf-implements: CACHE-3_AC-7
/// The key of a text by meaning in the cache: for a range, its whole file
/// and its lines.
fn key(turned: &Turned<'_>, input: &Input<'_>) -> Key {
    match input.range() {
        Some(lines) => Key::range(
            input.file_name(),
            &turned.tag,
            input.mark(),
            input.raw(),
            lines,
        ),
        None => Key::meaning(input.file_name(), &turned.tag, input.mark(), input.raw()),
    }
}

/// Adds the note `CacheFailed` once to an answer.
fn cache_failed(notes: &mut Vec<Note>, why: String) {
    let note = Note::CacheFailed { why };
    if !notes.contains(&note) {
        notes.push(note);
    }
}

/// The answer by bytes: `Same`, or `SameApartFrom` the named things of the
/// rules for bytes, where the prepared bytes are equal, and `Unknown` with
/// the first line where they differ otherwise.
fn by_bytes(prepared: &[Prepared<'_>; 2], detail: Detail, notes: Vec<Note>) -> Answer {
    let [a, b] = prepared;
    // sokf-implements: CMP-10_AC-2
    // sokf-implements: CMP-10_AC-4
    // sokf-implements: FMT_P-13
    // sokf-implements: CMP-4_AC-5
    let (verdict, place) = match Canonical::of_bytes(a).differences(&Canonical::of_bytes(b)) {
        Some(named) => (Verdict::same_apart_from(named), None),
        None => (
            Verdict::Unknown,
            (detail == Detail::FirstPlace).then(|| bytes::first_line(a, b)),
        ),
    };
    Answer {
        verdict,
        method: Method::Bytes,
        place,
        notes,
    }
}

#[cfg(test)]
mod tests;
