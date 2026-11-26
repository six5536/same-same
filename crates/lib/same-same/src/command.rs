//! The configured rules: a command line that a tool's user configured, run
//! as written, and a formatter that the library knows, named with the
//! project's configuration, each turned into a normaliser for the files of
//! its patterns.

use std::{
    ffi::OsString,
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::{Cache, Normaliser, NormaliserId, NormaliserSource, Note};

pub(crate) mod formatter;
pub(crate) mod json;
pub(crate) mod known;
pub(crate) mod preset;
pub(crate) mod program;
mod run;
mod sample;
pub(crate) mod settings;
mod split;
mod tree;

pub(crate) use formatter::{Find, Formatter, Line};
pub use known::{ConfiguredFormatter, KnownFormatter};
pub(crate) use preset::Preset;
use run::SettingsFile;
#[cfg(feature = "detect")]
pub(crate) use run::environment;

// sokf:begin command
/// A command line that a tool's user configured, which the library runs as
/// a normaliser on the files of its patterns, exactly as written, whatever
/// its program: the library writes a copy of each text under its real file
/// name in a temporary folder outside the project, runs the program there
/// with `{file}`, `{files}` and `{settings}` filled in, and compares what it
/// gives back. The program finds no configuration file of the project
/// unless the command names one by an absolute path, and its own search
/// can find one above the temporary folder, in the user's configuration
/// folder, or through a variable such as `BIOME_CONFIG_PATH`. The cache
/// keeps none of its results, because the program can read any file. The
/// program runs with its arguments as a list and no shell, so a program
/// that is itself a shell, such as `sh -c`, reads the paths of the texts as
/// its own code would.
///
/// `stylelint --fix {files}` runs as written. So does
/// `prettier --write {files}`, which fails on a text that is formatted
/// already, because Prettier then leaves its file as it was and prints a
/// line, as a program does that writes its output elsewhere; a formatter
/// that the library knows runs with the library's settings and the
/// project's configuration as a [`ConfiguredFormatter`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// The program and its arguments, with `{file}`, `{files}` and `{settings}`.
    pub argv: Vec<String>,
    /// The file names that it serves, in the syntax of `.gitignore`.
    pub files: Vec<String>,
    /// Whether it comes before the library's own comparison for those files.
    pub overrides: bool,
    /// The time that one run of the program takes at most.
    pub timeout: Duration,
    /// The arguments that print its version, for its identity.
    pub version_argv: Option<Vec<String>>,
    /// A settings file to write beside the texts, which `{settings}`
    /// names: its name and content.
    pub settings: Option<(String, String)>,
}
// sokf:end command

/// A rule that a caller gives the builder: a command or a configured
/// formatter, which the comparer keeps in the caller's order.
#[derive(Clone, Debug)]
pub(crate) enum Configuration {
    Command(Command),
    Formatter(ConfiguredFormatter),
}

/// A configured command or formatter of a comparer: the files that it
/// serves, and the normaliser that runs it.
pub(crate) struct Configured {
    overrides: bool,
    /// Where its answers say that it came from.
    source: NormaliserSource,
    /// The patterns, or why they don't parse, in which case the rule
    /// serves every file and runs on none.
    patterns: Result<Gitignore, String>,
    normaliser: Arc<Formatter>,
    /// The keys of a formatter's configuration that the library set aside.
    ignored: Vec<String>,
}

impl Configured {
    /// The configured rule, with the comparer's cache.
    pub(crate) fn new(configuration: Configuration, cache: Cache) -> Configured {
        match configuration {
            Configuration::Command(command) => Configured::command(command, cache),
            Configuration::Formatter(formatter) => Configured::formatter(&formatter, cache),
        }
    }

    // sokf-implements: NORM-3_AC-2
    /// A command, which runs its line as written.
    fn command(command: Command, cache: Cache) -> Configured {
        let patterns = patterns(&command.files);
        let line = match &patterns {
            // A command whose patterns don't parse runs on no file.
            Err(why) => Err(why.clone()),
            Ok(_) => line(&command),
        };
        let settings = command.settings.as_ref();
        let hash = formatter::settings_hash(
            None,
            &command.argv,
            &settings.map_or_else(Vec::new, |(name, content)| {
                vec![name.as_str(), content.as_str()]
            }),
        );
        Configured {
            overrides: command.overrides,
            source: NormaliserSource::Command,
            patterns,
            normaliser: Arc::new(Formatter {
                line,
                settings: command
                    .settings
                    .map(|(name, content)| SettingsFile::Write { name, content }),
                timeout: command.timeout,
                samples: None,
                endings: None,
                preset: None,
                keeps: false,
                cache,
                hash,
                find: Find::Command {
                    name: command.argv.first().cloned().unwrap_or_default(),
                    version_argv: command.version_argv,
                },
                located: OnceLock::new(),
                found: OnceLock::new(),
                reasons: std::sync::Mutex::default(),
            }),
            ignored: Vec::new(),
        }
    }

    /// A configured formatter, with its preset.
    fn formatter(formatter: &ConfiguredFormatter, cache: Cache) -> Configured {
        let patterns = patterns(&formatter.files);
        let (mut normaliser, ignored) = known::normaliser(
            &known::Setup {
                preset: formatter.formatter.preset(),
                root: &formatter.root,
                program: formatter.program.as_deref(),
                config: formatter.config.as_deref(),
                settings: formatter.settings,
                plugins: &formatter.plugins,
                timeout: formatter.timeout,
                hashed_settings: Some(formatter.settings),
            },
            cache,
        );
        // A formatter whose patterns don't parse runs on no file, and sets
        // nothing aside.
        let ignored = match &patterns {
            Err(why) => {
                normaliser.line = Err(why.clone());
                Vec::new()
            }
            Ok(_) => ignored,
        };
        Configured {
            overrides: formatter.overrides,
            source: NormaliserSource::Formatter(formatter.settings),
            patterns,
            normaliser: Arc::new(normaliser),
            ignored,
        }
    }

    // sokf-implements: NORM-3_AC-12
    /// Whether the rule serves a file of this name, the input's whole
    /// name: where its patterns match the name or one of its folders, or
    /// where its patterns don't parse.
    pub(crate) fn serves(&self, name: &str) -> bool {
        let Ok(patterns) = &self.patterns else {
            return true;
        };
        let name = relative(name);
        let path = Path::new(&name);
        !name.is_empty()
            && !path.has_root()
            && patterns
                .matched_path_or_any_parents(path, false)
                .is_ignore()
    }

    /// Whether the rule formats a text of this name: every name for a
    /// command, and the names that its preset lists for a formatter.
    pub(crate) fn takes(&self, name: &str) -> bool {
        self.normaliser.takes(name)
    }

    pub(crate) fn overrides(&self) -> bool {
        self.overrides
    }

    pub(crate) fn normaliser(&self) -> &dyn Normaliser {
        &*self.normaliser
    }

    // sokf-implements: CACHE-3_AC-6
    /// Whether the cache keeps the rule's results: a formatter's whose
    /// settings are self-contained, and never a command's, which can read
    /// any file.
    pub(crate) fn keeps_results(&self) -> bool {
        self.normaliser.keeps
    }

    /// Where the rule's answers say that it came from.
    pub(crate) fn source(&self) -> NormaliserSource {
        self.source
    }

    /// The rule's identity that no run gives.
    pub(crate) fn identity(&self) -> NormaliserId {
        self.normaliser.identity()
    }

    // sokf-implements: NORM-11_AC-4
    /// The note of the keys of a formatter's configuration that the library
    /// set aside, or none.
    pub(crate) fn note(&self) -> Option<Note> {
        (!self.ignored.is_empty()).then(|| Note::ConfigIgnored {
            id: self.normaliser.id(),
            keys: self.ignored.clone(),
        })
    }
}

/// The patterns of a command, read as the lines of a `.gitignore`.
fn patterns(files: &[String]) -> Result<Gitignore, String> {
    let mut builder = GitignoreBuilder::new("");
    for pattern in files {
        builder
            .add_line(None, pattern)
            .map_err(|error| format!("the pattern `{pattern}` doesn't parse: {error}"))?;
    }
    builder.build().map_err(|error| error.to_string())
}

/// A name as a path below the root of the patterns: each `\` as `/`, with
/// no drive, no leading `/` and no leading `./`.
fn relative(name: &str) -> String {
    let mut name = name.replace('\\', "/");
    let bytes = name.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/' {
        name.drain(..2);
    }
    let mut rest = name.as_str();
    loop {
        let trimmed = rest.trim_start_matches('/');
        let trimmed = trimmed.strip_prefix("./").unwrap_or(trimmed);
        if trimmed == rest {
            break;
        }
        rest = trimmed;
    }
    rest.to_owned()
}

/// Why a command's settings file can't be written, where `named` says that
/// its line names `{settings}`: it has none, or its name is more than a file
/// name.
fn check_settings(settings: Option<&(String, String)>, named: bool) -> Result<(), String> {
    match settings {
        None if named => Err(format!("`{}` names no settings file", run::SETTINGS)),
        Some((name, _))
            if !program::plain_file_name(name) || name.eq_ignore_ascii_case(run::TEXTS) =>
        {
            Err(format!(
                "the settings file `{name}` isn't a plain file name"
            ))
        }
        _ => Ok(()),
    }
}

// sokf-implements: NORM-3_AC-4
// sokf-implements: NORM-3_AC-5
/// The parts of a command line, or why it is invalid: empty, with
/// `{files}` inside another argument, with both `{file}` and `{files}`,
/// with `{settings}` and no settings, with settings whose name is more
/// than a file name, or with a limit of zero.
fn line(command: &Command) -> Result<Line, String> {
    let (program, args) = command
        .argv
        .split_first()
        .filter(|(program, _)| !program.is_empty())
        .ok_or_else(|| "the command line names no program".to_owned())?;
    if args
        .iter()
        .any(|arg| arg != run::FILES && arg.contains(run::FILES))
    {
        return Err(format!("`{}` stands inside another argument", run::FILES));
    }
    let files = args.iter().any(|arg| arg == run::FILES);
    let file = args.iter().any(|arg| arg.contains(run::FILE));
    if files && file {
        return Err(format!(
            "the command holds both `{}` and `{}`",
            run::FILE,
            run::FILES
        ));
    }
    let names_settings = args.iter().any(|arg| arg.contains(run::SETTINGS));
    check_settings(command.settings.as_ref(), names_settings)?;
    if command.timeout.is_zero() {
        return Err("the limit of a run is zero".to_owned());
    }
    Ok(Line {
        program: program.clone(),
        args: args.to_vec(),
    })
}

/// The environment of the calling process, which a run inherits.
pub(crate) type Environment = Vec<(OsString, OsString)>;

#[cfg(test)]
mod tests;
