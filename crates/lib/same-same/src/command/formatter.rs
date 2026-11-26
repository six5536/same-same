//! The normaliser of the runner, which a configured command and the
//! detected formatter share: it finds its program once, keeps the texts that
//! it fails on for good and the texts that hang alone in the comparer's
//! cache, and runs the rest in one batch.

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::PathBuf,
    sync::{Mutex, OnceLock, PoisonError},
    time::Duration,
};

use super::{Preset, program, run, run::SettingsFile, sample::Samples};
use crate::{
    Cache, Normalised, Normaliser, NormaliserId, Request, Unavailable,
    cache::{Entry, Key},
};

/// The reason of a `Cannot` that the cache kept, whose own reason it
/// doesn't keep.
pub(crate) const KEPT: &str = "a failure on this text that the cache keeps";

/// A program that the library runs as a normaliser on a batch.
pub(crate) struct Formatter {
    /// The program as the command line names it and its arguments, or why
    /// the command line is invalid.
    pub line: Result<Line, String>,
    /// The settings file that the run names.
    pub settings: Option<SettingsFile>,
    /// The time that one run takes at most.
    pub timeout: Duration,
    /// The samples of a preset, or none.
    pub samples: Option<&'static Samples>,
    /// The file endings that it takes, or none for every name.
    pub endings: Option<Vec<&'static str>>,
    /// The preset that it runs with, whose configuration files it never
    /// takes as texts, or none.
    pub preset: Option<&'static Preset>,
    /// Whether the cache keeps its results: its normalised texts, its
    /// failures for good and its hangs, which a run with a preset and
    /// self-contained settings tells apart.
    pub keeps: bool,
    /// The comparer's cache, which keeps its failures and hangs.
    pub cache: Cache,
    /// The hash of its command line and settings, for its identity.
    pub hash: String,
    /// How it finds its program and its version.
    pub find: Find,
    /// The program and the identity as the files tell them.
    pub located: OnceLock<Found>,
    /// The program and the identity, with the version of a run.
    pub found: OnceLock<Found>,
    /// The reason of each failure for good that this comparer kept, so that
    /// a later batch gives the reason that the first gave.
    pub reasons: Mutex<HashMap<Key, String>>,
}

/// The parts of a valid command line.
pub(crate) struct Line {
    /// The program as the command names it.
    pub program: String,
    /// The arguments after the program, with their placeholders.
    pub args: Vec<String>,
}

/// How a formatter finds its program and its version.
pub(crate) enum Find {
    /// A configured command: its program from the caller's path, its name
    /// from its program as the caller wrote it, and its version from its
    /// version arguments.
    Command {
        name: String,
        version_argv: Option<Vec<String>>,
    },
    /// A formatter that the library knows, configured or detected: its
    /// program from the path that the caller gave, from the root where it
    /// is relative, and else from `node_modules/.bin` at the root and else
    /// from the path, and its version from the `package.json` of its npm
    /// package and else from `--version`.
    Known {
        root: PathBuf,
        program: Option<PathBuf>,
        preset: &'static Preset,
    },
}

/// The program of a formatter, with its identity.
pub(crate) struct Found {
    pub id: NormaliserId,
    pub program: Result<PathBuf, Unavailable>,
}

impl Formatter {
    // sokf-implements: NORM_P-3
    /// The program and the identity as the files tell them, without a run:
    /// the version that a `package.json` gives, and none that only a run of
    /// the program tells, found once for the comparer's life, so that the
    /// identity without a run and the first run read the same files.
    pub(crate) fn located(&self) -> &Found {
        self.located.get_or_init(|| self.locate())
    }

    /// The program and the identity, with the version that a run of the
    /// program tells where no file gives one, found once for the comparer's
    /// life.
    pub(crate) fn found(&self) -> &Found {
        self.found.get_or_init(|| self.find())
    }

    // sokf-implements: NORM-12_AC-3
    // sokf-implements: NORM-12_AC-4
    // sokf-implements: NORM-12_AC-5
    /// The identity that no run gives: its name, the version of a
    /// `package.json` and its settings.
    pub(crate) fn identity(&self) -> NormaliserId {
        self.located().id.clone()
    }

    /// The program and the identity as the files tell them; it reads files
    /// and starts no program.
    fn locate(&self) -> Found {
        let mut id = NormaliserId {
            name: match &self.find {
                Find::Command { name, .. } => last_component(name).to_owned(),
                Find::Known { preset, .. } => preset.program.to_owned(),
            },
            version: None,
            settings: Some(self.hash.clone()),
        };
        let Ok(line) = &self.line else {
            let program = Err(Unavailable::DoesntStart {
                why: "the command line is invalid".to_owned(),
            });
            return Found { id, program };
        };
        let env = run::environment();
        // sokf-implements: NORM-11_AC-8
        let found = match &self.find {
            Find::Command { .. } => program::program(&line.program, &env),
            Find::Known {
                program: Some(program),
                root,
                ..
            } => program::program(&root.join(program).to_string_lossy(), &env),
            Find::Known { root, .. } => {
                program::in_folder(&root.join("node_modules").join(".bin"), &line.program)
                    .or_else(|| program::program(&line.program, &env))
            }
        };
        let Some(program) = found else {
            let program = Err(Unavailable::Missing {
                program: line.program.clone(),
            });
            return Found { id, program };
        };
        if let Find::Known { root, preset, .. } = &self.find {
            id.version = super::known::package_version(root, &program, preset.package);
        }
        Found {
            id,
            program: Ok(program),
        }
    }

    /// The located program and identity, with the version that its version
    /// arguments print: a command's, and a known formatter's `--version`
    /// where no `package.json` gave one.
    fn find(&self) -> Found {
        let located = self.located();
        let mut id = located.id.clone();
        let program = match &located.program {
            Ok(program) => program.clone(),
            Err(why) => {
                return Found {
                    id,
                    program: Err(why.clone()),
                };
            }
        };
        let version_argv = match &self.find {
            Find::Command { version_argv, .. } => version_argv.clone(),
            Find::Known { .. } => id.version.is_none().then(|| vec!["--version".to_owned()]),
        };
        if let Some(version_argv) = version_argv {
            match run::version(&program, &version_argv, self.timeout, &run::environment()) {
                Ok(version) => id.version = Some(version),
                Err(why) => {
                    let program = Err(Unavailable::DoesntStart { why });
                    return Found { id, program };
                }
            }
        }
        Found {
            id,
            program: Ok(program),
        }
    }

    // sokf-implements: NORM-6_AC-3
    // sokf-implements: NORM-6_AC-4
    /// The result that the cache keeps of a text, a failure for good, or a
    /// hang alone while the limit is no longer than the one that it hung
    /// at, or none.
    fn kept(&self, key: &Key) -> Option<Normalised> {
        // A fault of the cache costs only the run of the text again; the
        // normaliser gives no note of it.
        match self.cache.get(key).ok()?? {
            Entry::Cannot => Some(Normalised::Cannot {
                why: self
                    .reasons
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| KEPT.to_owned()),
            }),
            Entry::Hung { limit } if limit >= self.timeout => Some(Normalised::Unavailable {
                why: Unavailable::Hung { limit },
            }),
            _ => None,
        }
    }
}

impl Normaliser for Formatter {
    // sokf-implements: NORM-3_AC-10
    fn id(&self) -> NormaliserId {
        self.found().id.clone()
    }

    /// Takes every name where it has no endings: the step chooses a
    /// configured command by its patterns.
    // sokf-implements: NORM-5_AC-4
    // sokf-implements: NORM-11_AC-16
    fn takes(&self, name: &str) -> bool {
        let file_name = last_component(name);
        if self
            .preset
            .is_some_and(|preset| preset.leaves_out(file_name))
        {
            return false;
        }
        match &self.endings {
            None => true,
            Some(endings) => file_name
                .rsplit_once('.')
                .is_some_and(|(_, ending)| endings.contains(&ending)),
        }
    }

    // sokf-implements: NORM-6_AC-2
    fn normalise(&self, requests: &[Request<'_>]) -> Vec<Normalised> {
        let unavailable = |why: Unavailable| vec![Normalised::Unavailable { why }; requests.len()];
        let line = match &self.line {
            Ok(line) => line,
            Err(why) => return unavailable(Unavailable::DoesntStart { why: why.clone() }),
        };
        let found = self.found();
        let program = match &found.program {
            Ok(program) => program,
            Err(why) => return unavailable(why.clone()),
        };
        // Only a run with samples tells a fault of a text from one of its
        // environment, so only it keeps a failure or a hang, and only where
        // its settings name no file that no key covers.
        let keys: Vec<Option<Key>> = requests
            .iter()
            .map(|request| {
                self.samples
                    .filter(|_| self.keeps)
                    .map(|_| Key::request(&found.id, request.name, request.fragment, request.text))
            })
            .collect();
        let mut results: Vec<Option<Normalised>> = keys
            .iter()
            .map(|key| key.as_ref().and_then(|key| self.kept(key)))
            .collect();
        let todo: Vec<usize> = (0..requests.len())
            .filter(|index| results[*index].is_none())
            .collect();
        if !todo.is_empty() {
            let run = run::Run {
                program,
                args: &line.args,
                settings: self.settings.as_ref(),
                timeout: self.timeout,
                env: run::environment(),
                samples: self.samples,
                preset: self.preset.is_some(),
            };
            let batch: Vec<Request<'_>> = todo.iter().map(|index| requests[*index]).collect();
            for (index, outcome) in todo.into_iter().zip(run::run(&run, &batch)) {
                let keep = |entry: Entry| {
                    if let Some(key) = keys[index] {
                        // A cache that fails to keep the entry costs only
                        // the run of the text again.
                        let _ = self.cache.put(key, entry);
                    }
                };
                results[index] = Some(match outcome {
                    run::Outcome::Formed(text) => Normalised::Text(text),
                    run::Outcome::Failed { why, sampled: true } => {
                        keep(Entry::Cannot);
                        if let Some(key) = keys[index] {
                            self.reasons
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .insert(key, why.clone());
                        }
                        Normalised::Cannot { why }
                    }
                    // No sample told a fault of the text from one of its
                    // environment, so the failure isn't for good.
                    run::Outcome::Failed { sampled: false, .. } => Normalised::Unavailable {
                        why: Unavailable::NoSample,
                    },
                    run::Outcome::Hung { limit, sampled } => {
                        if sampled {
                            keep(Entry::Hung {
                                limit: Duration::from_millis(kept_millis(limit)),
                            });
                        }
                        Normalised::Unavailable {
                            why: Unavailable::Hung { limit },
                        }
                    }
                    run::Outcome::Unavailable(why) => Normalised::Unavailable { why },
                });
            }
        }
        results
            .into_iter()
            .map(|result| result.expect("each text has a result"))
            .collect()
    }
}

/// The limit of a hang as the cache keeps it, in milliseconds rounded up,
/// so that the kept limit is never shorter than the one that the text hung
/// at.
fn kept_millis(limit: Duration) -> u64 {
    u64::try_from(limit.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX)
}

// sokf-implements: NORM-3_AC-10
// sokf-implements: NORM-11_AC-10
/// The hexadecimal BLAKE3 of a configured formatter's way of settings, of
/// a command line and of its settings, each part with its length before
/// it; a command and the detected formatter have no way, and their hash
/// none of its part.
pub(crate) fn settings_hash(way: Option<&str>, argv: &[String], settings: &[&str]) -> String {
    let mut parts: Vec<&[u8]> = vec![b"same-same command settings"];
    if let Some(way) = way {
        parts.push(way.as_bytes());
    }
    let count = (argv.len() as u64).to_le_bytes();
    parts.push(&count);
    for arg in argv {
        parts.push(arg.as_bytes());
    }
    for part in settings {
        parts.push(part.as_bytes());
    }
    let mut hasher = blake3::Hasher::new();
    for part in parts {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    let mut hex = String::new();
    for byte in &hasher.finalize().as_bytes()[..16] {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The last component of a program's name.
pub(crate) fn last_component(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .find(|component| !component.is_empty())
        .unwrap_or(name)
}

#[cfg(test)]
mod tests;
