//! The normaliser step: which normaliser serves a pair or a text, one call of
//! each normaliser for the texts of a round, and the answers and notes that
//! its results give.

use std::{collections::HashMap, sync::Arc};

use crate::{
    Answer, Detail, Fingerprint, Method, Normalised, Normaliser, NormaliserId, NormaliserSource,
    Note, Request, Side, Unavailable, Verdict, bytes::Prepared, cache::Identity,
    canonical::Canonical,
};

mod place;

/// The normalisers that a comparer holds: the configured commands and
/// formatters in the caller's order, the normaliser that the caller passed
/// in, and the formatter that detection found.
#[derive(Default)]
pub(crate) struct Normalisers {
    passed: Option<Arc<dyn Normaliser>>,
    #[cfg(feature = "command")]
    commands: Vec<crate::command::Configured>,
    #[cfg(feature = "detect")]
    detected: Option<crate::command::Formatter>,
}

/// One normaliser of a comparer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Choice {
    /// The configured command or formatter at this place in the caller's
    /// order.
    #[cfg_attr(
        not(feature = "command"),
        expect(dead_code, reason = "no command is compiled")
    )]
    Command(usize),
    /// The normaliser that the caller passed in.
    Passed,
    /// The formatter that detection found.
    #[cfg_attr(
        not(feature = "detect"),
        expect(dead_code, reason = "no detection is compiled")
    )]
    Detected,
}

/// The texts that one item of a round gives one normaliser.
pub(crate) struct Job<'a> {
    pub choice: Choice,
    pub requests: Vec<Request<'a>>,
}

/// What a normaliser gave the texts of one job.
pub(crate) struct Ran {
    pub id: NormaliserId,
    pub source: NormaliserSource,
    pub results: Vec<Normalised>,
}

impl Normalisers {
    /// The normalisers of a builder, with the comparer's cache, which keeps
    /// the failures and the hangs of the normalisers that the library runs.
    pub(crate) fn new(
        passed: Option<Arc<dyn Normaliser>>,
        #[cfg(feature = "command")] commands: Vec<crate::command::Configuration>,
        #[cfg(feature = "detect")] detect: Option<&crate::Detect>,
        cache: &crate::Cache,
    ) -> Normalisers {
        let _ = cache;
        Normalisers {
            passed,
            #[cfg(feature = "command")]
            commands: commands
                .into_iter()
                .map(|command| crate::command::Configured::new(command, cache.clone()))
                .collect(),
            // sokf-implements: NORM-4_AC-3
            #[cfg(feature = "detect")]
            detected: detect.and_then(|detect| crate::detect::formatter(detect, cache.clone())),
        }
    }

    // sokf-implements: NORM-12_AC-1
    // sokf-implements: NORM-12_AC-2
    /// The identity that no run gives, and the source, of each configured
    /// command and formatter in the caller's order, and then of the
    /// detected formatter; never of the passed normaliser, whose `id` is the
    /// caller's own code.
    #[cfg_attr(
        not(feature = "command"),
        expect(clippy::unused_self, reason = "the commands are in it")
    )]
    pub(crate) fn identities(&self) -> Vec<(NormaliserId, NormaliserSource)> {
        #[cfg(feature = "command")]
        {
            let identities = self
                .commands
                .iter()
                .map(|command| (command.identity(), command.source()));
            #[cfg(feature = "detect")]
            let identities = identities.chain(
                self.detected
                    .iter()
                    .map(|detected| (detected.identity(), NormaliserSource::Detected)),
            );
            identities.collect()
        }
        #[cfg(not(feature = "command"))]
        {
            Vec::new()
        }
    }

    // sokf-implements: NORM-2_AC-2
    /// The configured command that comes before the comparison by meaning
    /// for all of `names`, the input's whole names, or none.
    pub(crate) fn overriding(&self, names: &[&str]) -> Option<Choice> {
        self.configured(names)
            .filter(|choice| self.overrides(*choice))
    }

    // sokf-implements: NORM-3_AC-1
    // sokf-implements: NORM-3_AC-11
    /// The configured command that serves all of `names`, the input's whole
    /// names: the last whose patterns match and, where it has a preset,
    /// whose preset lists the name, where it is the same for each name, or
    /// none.
    #[cfg_attr(
        not(feature = "command"),
        expect(clippy::unused_self, reason = "the commands are in it")
    )]
    pub(crate) fn configured(&self, names: &[&str]) -> Option<Choice> {
        #[cfg(feature = "command")]
        {
            let mut chosen = None;
            for name in names {
                let last = self
                    .commands
                    .iter()
                    .rposition(|command| command.serves(name) && command.takes(name))?;
                if chosen.is_some_and(|chosen| chosen != last) {
                    return None;
                }
                chosen = Some(last);
            }
            chosen.map(Choice::Command)
        }
        #[cfg(not(feature = "command"))]
        {
            let _ = names;
            None
        }
    }

    // sokf-implements: NORM-1_AC-3
    /// The passed normaliser, where it takes each of `file_names`, or none.
    pub(crate) fn passed(&self, file_names: &[&str]) -> Option<Choice> {
        let passed = self.passed.as_ref()?;
        file_names
            .iter()
            .all(|name| passed.takes(name))
            .then_some(Choice::Passed)
    }

    // sokf-implements: NORM-4_AC-4
    /// The detected formatter, where its preset lists each of `file_names`,
    /// or none.
    #[cfg_attr(
        not(feature = "detect"),
        expect(clippy::unused_self, reason = "the detected formatter is in it")
    )]
    pub(crate) fn detected(&self, file_names: &[&str]) -> Option<Choice> {
        #[cfg(feature = "detect")]
        {
            let detected = self.detected.as_ref()?;
            file_names
                .iter()
                .all(|name| detected.takes(name))
                .then_some(Choice::Detected)
        }
        #[cfg(not(feature = "detect"))]
        {
            let _ = file_names;
            None
        }
    }

    /// Whether the comparer holds no normaliser.
    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(feature = "command")]
        if !self.commands.is_empty() {
            return false;
        }
        #[cfg(feature = "detect")]
        if self.detected.is_some() {
            return false;
        }
        self.passed.is_none()
    }

    // sokf-implements: NORM-1_AC-7
    /// Runs each normaliser of the jobs once, for all the texts that the
    /// jobs give it, each text once, and gives each job its results, in the
    /// order of its requests.
    pub(crate) fn run(&self, jobs: &[Job<'_>]) -> Vec<Ran> {
        let mut by_choice: Vec<(Choice, Vec<usize>)> = Vec::new();
        for (index, job) in jobs.iter().enumerate() {
            match by_choice
                .iter_mut()
                .find(|(choice, _)| *choice == job.choice)
            {
                Some((_, members)) => members.push(index),
                None => by_choice.push((job.choice, vec![index])),
            }
        }
        let mut ran: Vec<Option<Ran>> = jobs.iter().map(|_| None).collect();
        for (choice, members) in by_choice {
            let (normaliser, source) = self.normaliser(choice);
            let mut unique: Vec<Request<'_>> = Vec::new();
            let mut seen: HashMap<Request<'_>, usize> = HashMap::new();
            let places: Vec<Vec<usize>> = members
                .iter()
                .map(|member| {
                    jobs[*member]
                        .requests
                        .iter()
                        .map(|request| {
                            *seen.entry(*request).or_insert_with(|| {
                                unique.push(*request);
                                unique.len() - 1
                            })
                        })
                        .collect()
                })
                .collect();
            let mut results = normaliser.normalise(&unique);
            if results.len() != unique.len() {
                let why = Unavailable::Broken {
                    why: format!(
                        "it gave {} results for {} texts",
                        results.len(),
                        unique.len()
                    ),
                };
                results = vec![Normalised::Unavailable { why }; unique.len()];
            }
            let id = normaliser.id();
            for (member, places) in members.into_iter().zip(places) {
                ran[member] = Some(Ran {
                    id: id.clone(),
                    source,
                    results: places.iter().map(|place| results[*place].clone()).collect(),
                });
            }
        }
        ran.into_iter()
            .map(|ran| ran.expect("each job has a normaliser"))
            .collect()
    }

    // sokf-implements: CACHE-3_AC-4
    // sokf-implements: CACHE-3_AC-6
    /// The identity under which the cache keeps the normalised texts of a
    /// normaliser, or none where it keeps none: for a normaliser whose
    /// identity names no version, for a configured command, and for a
    /// formatter whose settings name another file, a plugin of Prettier's or
    /// of dprint's by a path, or come from a file that the library didn't
    /// merge, because each can change its output without a change of the
    /// key, such as through a script of the project that a command runs.
    pub(crate) fn identity(&self, choice: Choice) -> Option<Identity> {
        #[cfg(feature = "command")]
        if let Choice::Command(index) = choice
            && !self.commands[index].keeps_results()
        {
            return None;
        }
        #[cfg(feature = "detect")]
        if choice == Choice::Detected
            && self
                .detected
                .as_ref()
                .is_some_and(|detected| !detected.keeps)
        {
            return None;
        }
        let (normaliser, source) = self.normaliser(choice);
        let id = normaliser.id();
        id.version.as_ref()?;
        Some(Identity { id, source })
    }

    fn normaliser(&self, choice: Choice) -> (&dyn Normaliser, NormaliserSource) {
        match choice {
            #[cfg(feature = "command")]
            // sokf-implements: NORM-3_AC-22
            // sokf-implements: NORM-11_AC-11
            Choice::Command(index) => (
                self.commands[index].normaliser(),
                self.commands[index].source(),
            ),
            #[cfg(not(feature = "command"))]
            Choice::Command(_) => unreachable!("no command is compiled"),
            Choice::Passed => (
                self.passed.as_deref().expect("a passed normaliser"),
                NormaliserSource::Passed,
            ),
            #[cfg(feature = "detect")]
            Choice::Detected => (
                self.detected.as_ref().expect("a detected formatter"),
                NormaliserSource::Detected,
            ),
            #[cfg(not(feature = "detect"))]
            Choice::Detected => unreachable!("no detection is compiled"),
        }
    }

    /// Adds to an answer through a configured formatter the note of the keys
    /// of its configuration that it set aside, where it set any aside.
    #[cfg_attr(
        not(feature = "command"),
        expect(clippy::unused_self, reason = "the commands are in it")
    )]
    pub(crate) fn add_note(&self, choice: Choice, answer: &mut Answer) {
        #[cfg(feature = "command")]
        if let Choice::Command(index) = choice
            && let Some(note) = self.commands[index].note()
            && !answer.notes.contains(&note)
        {
            answer.notes.push(note);
        }
        #[cfg(not(feature = "command"))]
        let _ = (choice, answer);
    }

    #[cfg_attr(
        not(feature = "command"),
        expect(clippy::unused_self, reason = "the commands are in it")
    )]
    fn overrides(&self, choice: Choice) -> bool {
        match choice {
            #[cfg(feature = "command")]
            Choice::Command(index) => self.commands[index].overrides(),
            #[cfg(not(feature = "command"))]
            Choice::Command(_) => false,
            Choice::Passed | Choice::Detected => false,
        }
    }
}

/// The request of one text.
pub(crate) fn request<'a>(name: &'a str, text: &'a str, fragment: bool) -> Request<'a> {
    Request {
        name,
        text,
        fragment,
    }
}

// sokf-implements: NORM-1_AC-1
// sokf-implements: NORM-1_AC-2
// sokf-implements: NORM-2_AC-3
// sokf-implements: NORM-2_AC-6
// sokf-implements: FMT_P-12
/// The answer of a normaliser that normalised both texts of a pair, with
/// the notes of the steps before it, or none, with its notes, where it
/// didn't normalise both.
pub(crate) fn answer(
    ran: &Ran,
    prepared: &[Prepared<'_>; 2],
    detail: Detail,
    notes: &mut Vec<Note>,
) -> Option<Answer> {
    let [Normalised::Text(a), Normalised::Text(b)] = &ran.results[..] else {
        for (side, result) in [Side::A, Side::B].into_iter().zip(&ran.results) {
            add_note(&ran.id, side, result, notes);
        }
        return None;
    };
    let verdict = if a == b {
        // The named things of the rules for bytes, which the inputs hold
        // and the normaliser never sees.
        let named = Canonical::of_bytes(&prepared[0])
            .arrangements_differ(&Canonical::of_bytes(&prepared[1]));
        Verdict::same_apart_from(named)
    } else {
        Verdict::Different
    };
    // sokf-implements: NORM-1_AC-8
    let place = match (&verdict, detail) {
        (Verdict::Different, Detail::FirstPlace) => place::first_place(prepared, [a, b]),
        _ => None,
    };
    Some(Answer {
        verdict,
        method: Method::Normaliser {
            id: ran.id.clone(),
            source: ran.source,
        },
        place,
        notes: std::mem::take(notes),
    })
}

/// The answer of a pair whose two normalised texts the cache holds by their
/// values, as `answer` gives it for the two texts.
pub(crate) fn answer_of_values(
    identity: &Identity,
    values: [[u8; 16]; 2],
    prepared: &[Prepared<'_>; 2],
    notes: &mut Vec<Note>,
) -> Answer {
    let verdict = if values[0] == values[1] {
        let named = Canonical::of_bytes(&prepared[0])
            .arrangements_differ(&Canonical::of_bytes(&prepared[1]));
        Verdict::same_apart_from(named)
    } else {
        Verdict::Different
    };
    Answer {
        verdict,
        method: Method::Normaliser {
            id: identity.id.clone(),
            source: identity.source,
        },
        place: None,
        notes: std::mem::take(notes),
    }
}

/// The fingerprint of a text that a normaliser normalised, or none.
pub(crate) fn fingerprint(ran: &Ran, prepared: &Prepared<'_>) -> Option<Fingerprint> {
    match &ran.results[..] {
        [Normalised::Text(text)] => Some(Fingerprint::by_normaliser(&ran.id, text, prepared)),
        _ => None,
    }
}

// sokf-implements: NORM-1_AC-5
// sokf-implements: NORM-1_AC-6
// sokf-implements: NORM-6_AC-1
/// Adds the note of a text that a normaliser didn't normalise, once.
fn add_note(id: &NormaliserId, side: Side, result: &Normalised, notes: &mut Vec<Note>) {
    let note = match result {
        Normalised::Text(_) => return,
        Normalised::Cannot { why } => Note::NormaliserCannot {
            id: id.clone(),
            side,
            why: why.clone(),
        },
        Normalised::Unavailable { why } => Note::NormaliserUnavailable {
            id: id.clone(),
            why: why.clone(),
        },
    };
    if !notes.contains(&note) {
        notes.push(note);
    }
}

#[cfg(test)]
mod tests;
