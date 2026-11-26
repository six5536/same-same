//! The trait of a normaliser, and the types that name a normaliser in an
//! answer and a note.

use std::{fmt, time::Duration};

use crate::fingerprint;

// sokf:begin trait
/// A normaliser takes texts with their file names and gives each text in a
/// normal form, or says that it can't. The library compares the two normal
/// forms byte for byte, so an answer through a normaliser vouches only that
/// its outputs were equal.
pub trait Normaliser: Send + Sync {
    /// Its name, version and settings, for the answer and the cache's key.
    fn id(&self) -> NormaliserId;
    /// Whether it takes a text of this file name at all. Starts no process.
    fn takes(&self, name: &str) -> bool;
    /// One result for each request, in order; a program runs once for the
    /// batch.
    fn normalise(&self, requests: &[Request<'_>]) -> Vec<Normalised>;
}

/// One text of a batch: its file name, which is the last component of the
/// input's name, its text after the rules for bytes, and whether it is a
/// fragment, a part cut from a larger file, which the text holds without the
/// indentation that all its lines share where the caller marked it with
/// `Input::fragment`, and as written with `Input::fragment_as_written`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Request<'a> {
    /// The file name, such as `site.css`.
    pub name: &'a str,
    /// The text, with each CRLF read as LF, no byte order mark, and for a
    /// fragment of `Input::fragment` no common indentation.
    pub text: &'a str,
    /// Whether the text is a part cut from a larger file.
    pub fragment: bool,
}

/// What a normaliser gives for one text.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Normalised {
    /// The normalised text.
    Text(String),
    /// It can't normalise this text, for good, such as for a syntax error.
    Cannot {
        /// The normaliser's reason.
        why: String,
    },
    /// It couldn't run, so nothing is known of the text.
    Unavailable {
        /// The reason, as data.
        why: Unavailable,
    },
}
// sokf:end trait

// sokf:begin normaliser
/// The identity of a normaliser: its name, version and settings, which an
/// answer and a fingerprint name. Its text, which `Display` gives, is the
/// method of a fingerprint through it, such as `n:prettier@3.3.3#1a2b3c4d`:
/// `n:`, the last component of its name, or `-` for a name of no
/// component, `@` and its version where it has one, each with every byte
/// outside `A-Z`, `a-z`, `0-9`, `.`, `_` and `-` as `%` and two capital
/// hexadecimal digits, and `#` with 32 bits of a hash of its settings where
/// it has any. The text changes in a release only where the text form of a
/// fingerprint does, or with a part of the identity, such as a preset's
/// settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NormaliserId {
    /// Its name, such as a program's name.
    pub name: String,
    /// Its version, where it gives one.
    pub version: Option<String>,
    /// Its settings, where it has any.
    pub settings: Option<String>,
}

/// Where a normaliser came from.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormaliserSource {
    /// A command that the caller configured, which runs as written.
    Command,
    /// A formatter that the caller configured, with the settings that it
    /// ran with.
    Formatter(Settings),
    /// A normaliser that the caller passed in.
    Passed,
    /// The formatter that detection found.
    Detected,
}

/// Why a normaliser gave no text, as plain data.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The program is in neither `node_modules/.bin` nor the path.
    Missing {
        /// The program.
        program: String,
    },
    /// It doesn't start, or gives no version.
    DoesntStart {
        /// The reason.
        why: String,
    },
    /// It failed on its own sample, so its environment is at fault.
    SampleFailed,
    /// It failed on a text for which it has no sample, such as any text of
    /// a configured command, so nothing tells a fault of the text from one
    /// of its environment.
    NoSample,
    /// It ran longer than its limit on the text alone, or on a run that
    /// held it where the normaliser runs no text alone after such a run.
    Hung {
        /// The limit.
        limit: Duration,
    },
    /// It couldn't be run again after a first run, or its files couldn't
    /// be written or read back.
    Broken {
        /// The reason.
        why: String,
    },
}
// sokf:end normaliser

// sokf-implements: NORM-12_AC-6
impl fmt::Display for NormaliserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&fingerprint::normaliser_method(self))
    }
}

// sokf-implements: NORM-11_AC-12
// sokf:begin settings
/// Whose settings a configured formatter runs with, of the library's for
/// the formatter, its preset, which sort as much as the formatter can, and
/// the keys of the project's configuration file. Whatever the way, the
/// formatter works on copies of the texts in a temporary folder outside the
/// project, with the settings file that the library writes there, so it
/// finds no other configuration file, and the keys that the run itself
/// needs, such as Biome's `files` or dprint's `includes`, stay the
/// library's.
///
/// A tool's settings file spells the option `settings` and its three ways
/// `as-written`, `internal-with-overrides` and `internal-only`, the names
/// that
/// [`Settings::name`] gives and [`Settings::from_name`] reads, beside the
/// keys `formatter` and `config`.
///
/// The cache keeps the formatter's results in each way where its settings
/// are self-contained: the library merged the configuration, and no key of
/// it names another file, such as Biome's `extends`, no Prettier plugin
/// runs, and each plugin of dprint's is named by a URL or a package, not by a path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Settings {
    /// The configuration alone: each key of the configuration file as
    /// written, and the formatter's own default for each key that it leaves
    /// out, or the formatter's defaults alone without a configuration. The
    /// formatter sorts only as the configuration or its defaults say.
    /// Biome runs without its linter. A configuration that isn't JSON or
    /// JSON with comments, such as `prettier.config.js`, is named to the
    /// formatter where it lies, with the library's keys left to it, and the
    /// cache keeps nothing of it.
    AsWritten,
    /// The default: the preset, with each key of the configuration on top.
    /// A key of the configuration replaces the preset's at the same place,
    /// two objects at one place merge key by key, and a list, such as
    /// `overrides`, follows the preset's, so that a configuration that sets
    /// `"semi": false` keeps every sorting option of the preset, and one
    /// that switches a sort off switches it off. The configuration has to
    /// be JSON or JSON with comments.
    #[default]
    InternalWithOverrides,
    /// The preset alone: the configuration is ignored, but for the plugins
    /// that dprint's names, without which dprint formats nothing. The
    /// formatter sorts as the preset does.
    InternalOnly,
}
// sokf:end settings

impl Settings {
    /// The three ways, in the order of the type.
    pub const ALL: &'static [Settings] = &[
        Settings::AsWritten,
        Settings::InternalWithOverrides,
        Settings::InternalOnly,
    ];

    // sokf-implements: NORM-11_AC-13
    /// The name of the way as a tool's settings file spells it, such as
    /// `internal-with-overrides`.
    pub fn name(self) -> &'static str {
        match self {
            Settings::AsWritten => "as-written",
            Settings::InternalWithOverrides => "internal-with-overrides",
            Settings::InternalOnly => "internal-only",
        }
    }

    /// The way of a name, or none for any other text.
    pub fn from_name(name: &str) -> Option<Settings> {
        Settings::ALL.iter().copied().find(|way| way.name() == name)
    }
}

impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
