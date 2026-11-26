//! The steps of a batch of comparisons or of fingerprints, in rounds: the
//! configured commands that override, the meaning, the configured commands,
//! the passed normaliser, the detected formatter, and the bytes, so that each normaliser runs once
//! in a round for all the texts that the round gives it.

use super::{Comparer, Detail, Pair, as_given, by_bytes, cache_failed, key};
use crate::{
    Answer, Fingerprint, Input, Method, Normalised, Note, Request, Side, Verdict,
    bytes::{Prepared, TextKind},
    cache::{Entry, Identity, Key},
    canonical,
    step::{self, Choice, Job, Ran},
};

/// A pair that no step has answered yet.
struct Open<'i, 'p> {
    /// The pair's place in the batch.
    index: usize,
    pair: Pair<'i, 'p>,
    notes: Vec<Note>,
    /// The configured command that came before the meaning, if one did.
    tried: Option<Choice>,
}

/// A text of `fingerprint_all` that no step has fingerprinted yet.
struct OpenText<'i, 'p> {
    index: usize,
    input: &'i Input<'i>,
    raw: &'p [u8],
    prepared: &'p Prepared<'p>,
    tried: Option<Choice>,
}

impl Comparer {
    // sokf-implements: CMP-4_AC-2
    // sokf-implements: CMP-6_AC-4
    // sokf-implements: CMP-17_AC-1
    // sokf-implements: NORM-2_AC-1
    // sokf-implements: NORM-2_AC-5
    /// The steps of a batch of pairs: equal bytes, the rules for bytes, the
    /// configured commands that override, the meaning, the normalisers, and
    /// the bytes, with one result for each pair in its order.
    pub(super) fn compare_batch(
        &self,
        pairs: &[(&Input<'_>, &Input<'_>)],
        detail: Detail,
    ) -> Vec<Answer> {
        let prepared: Vec<[Prepared<'_>; 2]> = pairs
            .iter()
            .map(|(a, b)| {
                [
                    super::prepare(a, a.text_bytes()),
                    super::prepare(b, b.text_bytes()),
                ]
            })
            .collect();
        let mut answers: Vec<Option<Answer>> = pairs.iter().map(|_| None).collect();
        let mut open = Vec::new();
        for (index, ((a, b), prepared)) in pairs.iter().zip(&prepared).enumerate() {
            let pair = Pair {
                inputs: [*a, *b],
                raw: [a.text_bytes(), b.text_bytes()],
                prepared,
            };
            match before_the_steps(&pair, detail) {
                Ok(answer) => answers[index] = Some(answer),
                Err(mut notes) => {
                    let format = self.meaning_format(&pair, &mut notes);
                    open.push((
                        format,
                        Open {
                            index,
                            pair,
                            notes,
                            tried: None,
                        },
                    ));
                }
            }
        }
        // The configured commands that come before the comparison by
        // meaning.
        let overriding = |open: &Open<'_, '_>| self.normalisers.overriding(&open.pair.names());
        self.pair_round(&mut open, &mut answers, detail, overriding, true);
        // sokf-implements: CMP-4_AC-3
        let mut rest = Vec::new();
        for (format, mut open) in open {
            let answer = format
                .and_then(|format| self.by_meaning(format, &open.pair, detail, &mut open.notes));
            match answer {
                Some(answer) => answers[open.index] = Some(answer),
                None => rest.push(((), open)),
            }
        }
        // Both texts go on together, where the library doesn't compare
        // their format by meaning and where either doesn't parse.
        let configured = |open: &Open<'_, '_>| {
            self.normalisers
                .configured(&open.pair.names())
                .filter(|choice| open.tried != Some(*choice))
        };
        self.pair_round(&mut rest, &mut answers, detail, configured, false);
        let passed = |open: &Open<'_, '_>| self.normalisers.passed(&open.pair.file_names());
        self.pair_round(&mut rest, &mut answers, detail, passed, false);
        // sokf-implements: NORM-2_AC-1
        let detected = |open: &Open<'_, '_>| self.normalisers.detected(&open.pair.file_names());
        self.pair_round(&mut rest, &mut answers, detail, detected, false);
        for ((), open) in rest {
            answers[open.index] = Some(by_bytes(open.pair.prepared, detail, open.notes));
        }
        answers
            .into_iter()
            .map(|answer| answer.expect("each pair has an answer"))
            .collect()
    }
}

/// The answer of a pair before the steps, from equal bytes or from the rules
/// for bytes, or the notes of the rules for bytes.
fn before_the_steps(pair: &Pair<'_, '_>, detail: Detail) -> Result<Answer, Vec<Note>> {
    // sokf-implements: CMP-4_AC-1
    // Two inputs of equal bytes and of two marks go through the steps, as
    // their fingerprints do, because each mark reads the bytes otherwise.
    if pair.raw[0] == pair.raw[1] && pair.inputs[0].reading() == pair.inputs[1].reading() {
        return Ok(Answer::new(Verdict::Same, Method::Bytes));
    }
    let mut notes = Vec::new();
    for (side, prepared) in [Side::A, Side::B].into_iter().zip(pair.prepared) {
        match prepared.kind() {
            // sokf-implements: CMP-10_AC-6
            TextKind::Binary => notes.push(Note::Binary { side }),
            // sokf-implements: CMP-10_AC-8
            TextKind::NotUtf8 => notes.push(Note::NotUtf8 { side }),
            TextKind::Text => {}
        }
    }
    if pair
        .prepared
        .iter()
        .any(|prepared| prepared.kind() == TextKind::Binary)
    {
        let as_given = [
            as_given(pair.inputs[0], pair.raw[0]),
            as_given(pair.inputs[1], pair.raw[1]),
        ];
        return Ok(by_bytes(&as_given, detail, notes));
    }
    if notes.is_empty() {
        Err(notes)
    } else {
        Ok(by_bytes(pair.prepared, detail, notes))
    }
}

impl Comparer {
    /// One round of the normaliser step: each pair that `choose` gives a
    /// normaliser gives it both its texts, each normaliser runs once, and a
    /// pair whose two texts it normalised has its answer. A round before the
    /// meaning records the normaliser that each pair tried.
    fn pair_round<'i: 'p, 'p, T>(
        &self,
        open: &mut Vec<(T, Open<'i, 'p>)>,
        answers: &mut [Option<Answer>],
        detail: Detail,
        choose: impl Fn(&Open<'i, 'p>) -> Option<Choice>,
        before_meaning: bool,
    ) {
        if self.normalisers.is_empty() {
            return;
        }
        let mut identities = Identities::default();
        let mut members = Vec::new();
        let mut jobs = Vec::new();
        let mut answered = Vec::new();
        for (place, (_, open)) in open.iter_mut().enumerate() {
            let Some(choice) = choose(open) else {
                continue;
            };
            let identity = identities.of(self, choice);
            // sokf-implements: CACHE-3_AC-5
            if detail == Detail::Verdict
                && let Some(identity) = identity
                && let Some(values) = self.normalised_pair(identity, &open.pair, &mut open.notes)
            {
                if before_meaning {
                    open.tried = Some(choice);
                }
                let mut answer =
                    step::answer_of_values(identity, values, open.pair.prepared, &mut open.notes);
                self.normalisers.add_note(choice, &mut answer);
                answers[open.index] = Some(answer);
                answered.push(place);
                continue;
            }
            members.push(place);
            jobs.push(Job {
                choice,
                requests: open.pair.requests(),
            });
        }
        if !jobs.is_empty() {
            let ran = self.normalisers.run(&jobs);
            for ((place, ran), job) in members.into_iter().zip(ran).zip(&jobs) {
                let (_, open) = &mut open[place];
                if before_meaning {
                    open.tried = Some(job.choice);
                }
                if let Some(identity) = identities.of(self, job.choice) {
                    let texts = open.pair.inputs.into_iter().zip(open.pair.raw);
                    self.keep_normalised(identity, texts, &ran, &mut open.notes);
                }
                if let Some(mut answer) =
                    step::answer(&ran, open.pair.prepared, detail, &mut open.notes)
                {
                    self.normalisers.add_note(job.choice, &mut answer);
                    answers[open.index] = Some(answer);
                    answered.push(place);
                }
            }
        }
        answered.sort_unstable();
        for place in answered.into_iter().rev() {
            open.remove(place);
        }
    }

    /// The values of the normalised texts of both texts of a pair, where the
    /// cache holds both; a fault of the cache adds its note.
    fn normalised_pair(
        &self,
        identity: &Identity,
        pair: &Pair<'_, '_>,
        notes: &mut Vec<Note>,
    ) -> Option<[[u8; 16]; 2]> {
        let mut values = [[0; 16]; 2];
        for (value, (input, raw)) in values.iter_mut().zip(pair.inputs.into_iter().zip(pair.raw)) {
            *value = self.normalised_text(identity, input, raw, notes)?;
        }
        Some(values)
    }

    /// The value of the normalised text of one text in the cache, or none;
    /// a fault of the cache adds its note.
    fn normalised_text(
        &self,
        identity: &Identity,
        input: &Input<'_>,
        raw: &[u8],
        notes: &mut Vec<Note>,
    ) -> Option<[u8; 16]> {
        let key = Key::normaliser(identity, input.file_name(), input.reading(), raw);
        match self.cache.get(&key) {
            Ok(entry) => entry.and_then(|entry| entry.normalised()),
            Err(why) => {
                cache_failed(notes, why);
                None
            }
        }
    }

    /// Keeps the value of each text that a normaliser normalised; a fault of
    /// the cache adds its note.
    fn keep_normalised<'a>(
        &self,
        identity: &Identity,
        texts: impl Iterator<Item = (&'a Input<'a>, &'a [u8])>,
        ran: &Ran,
        notes: &mut Vec<Note>,
    ) {
        for ((input, raw), result) in texts.zip(&ran.results) {
            // sokf-implements: CACHE-6_AC-2
            // Only a normalised text is kept here: a fault of the environment
            // never is, and a lasting failure only by the runner that tells
            // it from such a fault.
            let Normalised::Text(text) = result else {
                continue;
            };
            let key = Key::normaliser(identity, input.file_name(), input.reading(), raw);
            let entry = Entry::Normalised {
                value: Fingerprint::normalised_value(text),
            };
            if let Err(why) = self.cache.put(key, entry) {
                cache_failed(notes, why);
            }
        }
    }

    // sokf-implements: CMP-12_AC-1
    /// The steps of a batch of fingerprints: the configured commands that
    /// override, the cache, the meaning, the normalisers, and the bytes, with
    /// one result for each input in its order.
    pub(super) fn fingerprint_batch(&self, inputs: &[&Input<'_>]) -> Vec<Fingerprint> {
        let prepared: Vec<Prepared<'_>> = inputs
            .iter()
            .map(|input| super::prepare(input, input.text_bytes()))
            .collect();
        let mut fingerprints: Vec<Option<Fingerprint>> = inputs.iter().map(|_| None).collect();
        let mut open = Vec::new();
        for (index, (input, prepared)) in inputs.iter().zip(&prepared).enumerate() {
            if prepared.text().is_some() {
                open.push(OpenText {
                    index,
                    input,
                    raw: input.text_bytes(),
                    prepared,
                    tried: None,
                });
            } else {
                fingerprints[index] = Some(Fingerprint::by_bytes(prepared));
            }
        }
        let overriding =
            |open: &OpenText<'_, '_>| self.normalisers.overriding(&[open.input.name()]);
        self.text_round(&mut open, &mut fingerprints, overriding, true);
        open.retain(|open| match self.by_meaning_alone(open) {
            Some(fingerprint) => {
                fingerprints[open.index] = Some(fingerprint);
                false
            }
            None => true,
        });
        // A text that the library doesn't read by meaning, or that doesn't
        // parse, goes on to the normalisers.
        let configured = |open: &OpenText<'_, '_>| {
            self.normalisers
                .configured(&[open.input.name()])
                .filter(|choice| open.tried != Some(*choice))
        };
        self.text_round(&mut open, &mut fingerprints, configured, false);
        let passed = |open: &OpenText<'_, '_>| self.normalisers.passed(&[open.input.file_name()]);
        self.text_round(&mut open, &mut fingerprints, passed, false);
        let detected =
            |open: &OpenText<'_, '_>| self.normalisers.detected(&[open.input.file_name()]);
        self.text_round(&mut open, &mut fingerprints, detected, false);
        for open in open {
            fingerprints[open.index] = Some(Fingerprint::by_bytes(open.prepared));
        }
        fingerprints
            .into_iter()
            .map(|fingerprint| fingerprint.expect("each input has a fingerprint"))
            .collect()
    }

    // sokf-implements: CMP-12_AC-25
    /// The fingerprint by meaning of one text, from the cache or from its
    /// parse, or none where the library doesn't read it by meaning or it
    /// doesn't parse, or where it is a range that isn't whole.
    fn by_meaning_alone(&self, open: &OpenText<'_, '_>) -> Option<Fingerprint> {
        let format = open.input.format()?;
        let turned = self.turned(format)?;
        let key = key(turned, open.input);
        if let Some(meaning) = self
            .cache
            .get(&key)
            .ok()
            .flatten()
            .and_then(|entry| entry.by_meaning(&turned.rules))
        {
            return Some(Fingerprint::from_entry(
                &turned.rules,
                meaning,
                open.prepared,
            ));
        }
        let stream = self
            .stream_of(turned, format, open.input, open.prepared, Side::A)
            .ok()?;
        let canonical = canonical::canonical(&stream, turned.rules.named(), open.prepared);
        let fingerprint = Fingerprint::by_meaning(&turned.rules, &canonical);
        let _ = self.cache.put(key, fingerprint.entry(&turned.rules));
        Some(fingerprint)
    }

    /// One round of the normaliser step for the texts of `fingerprint_all`.
    fn text_round<'i: 'p, 'p>(
        &self,
        open: &mut Vec<OpenText<'i, 'p>>,
        fingerprints: &mut [Option<Fingerprint>],
        choose: impl Fn(&OpenText<'i, 'p>) -> Option<Choice>,
        before_meaning: bool,
    ) {
        if self.normalisers.is_empty() {
            return;
        }
        let mut identities = Identities::default();
        let mut members = Vec::new();
        let mut jobs = Vec::new();
        let mut answered = Vec::new();
        for (place, open) in open.iter_mut().enumerate() {
            let (input, prepared): (&'i Input<'i>, &'p Prepared<'p>) = (open.input, open.prepared);
            let (Some(choice), Some(text)) = (choose(open), prepared.text()) else {
                continue;
            };
            if let Some(identity) = identities.of(self, choice)
                && let Some(value) =
                    self.normalised_text(identity, input, open.raw, &mut Vec::new())
            {
                if before_meaning {
                    open.tried = Some(choice);
                }
                fingerprints[open.index] =
                    Some(Fingerprint::of_normalised(&identity.id, value, prepared));
                answered.push(place);
                continue;
            }
            members.push(place);
            jobs.push(Job {
                choice,
                requests: vec![step::request(input.file_name(), text, input.is_fragment())],
            });
        }
        if !jobs.is_empty() {
            let ran = self.normalisers.run(&jobs);
            for ((place, ran), job) in members.into_iter().zip(ran).zip(&jobs) {
                let open = &mut open[place];
                if before_meaning {
                    open.tried = Some(job.choice);
                }
                if let Some(identity) = identities.of(self, job.choice) {
                    let texts = std::iter::once((open.input, open.raw));
                    self.keep_normalised(identity, texts, &ran, &mut Vec::new());
                }
                if let Some(fingerprint) = step::fingerprint(&ran, open.prepared) {
                    fingerprints[open.index] = Some(fingerprint);
                    answered.push(place);
                }
            }
        }
        answered.sort_unstable();
        for place in answered.into_iter().rev() {
            open.remove(place);
        }
    }
}

/// The identity under which the cache keeps each normaliser's texts, found
/// once in a round.
#[derive(Default)]
struct Identities(Vec<(Choice, Option<Identity>)>);

impl Identities {
    fn of(&mut self, comparer: &Comparer, choice: Choice) -> Option<&Identity> {
        let place = if let Some(place) = self.0.iter().position(|(of, _)| *of == choice) {
            place
        } else {
            self.0.push((choice, comparer.normalisers.identity(choice)));
            self.0.len() - 1
        };
        self.0[place].1.as_ref()
    }
}

impl<'i: 'p, 'p> Pair<'i, 'p> {
    /// The input's whole names of both texts, which a command's patterns
    /// match.
    fn names(&self) -> [&str; 2] {
        self.inputs.map(Input::name)
    }

    /// The file names of both texts, which a normaliser takes.
    fn file_names(&self) -> [&str; 2] {
        self.inputs.map(Input::file_name)
    }

    // sokf-implements: NORM-1_AC-4
    /// The requests of both texts: each after the rules for bytes, with its
    /// file name and its fragment mark.
    fn requests(&self) -> Vec<Request<'p>> {
        let inputs: [&'i Input<'i>; 2] = self.inputs;
        let prepared: &'p [Prepared<'p>; 2] = self.prepared;
        inputs
            .into_iter()
            .zip(prepared)
            .map(|(input, prepared)| {
                step::request(
                    input.file_name(),
                    prepared.text().unwrap_or_default(),
                    input.is_fragment(),
                )
            })
            .collect()
    }
}
