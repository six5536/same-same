//! The configured formatter: a formatter that the library knows, named by
//! a tool's user with an optional configuration file of the project's, and
//! the normaliser of the runner that it and detection build from a preset.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};

use super::{
    Find, Formatter, Line, Preset, formatter, json,
    preset::{self, dprint},
    settings::{self, Inputs},
};
use crate::{Cache, Settings};

// sokf:begin configured-formatter
/// A formatter that the library knows, oxfmt, Prettier, Biome or dprint,
/// which a tool's user names for the files of its patterns, with an
/// optional configuration file of the project's. The library writes a copy
/// of each text under its real file name in a temporary folder outside the
/// project, writes the formatter's settings file at the top of that folder,
/// runs the formatter there with its own flags, which name that settings
/// file, and compares what it gives back, so the formatter finds no other
/// configuration file, of the project or above the folder.
///
/// `settings` says whose settings the formatter runs with, as [`Settings`]
/// describes: with `config` naming the project's `.prettierrc.json` that
/// sets `"printWidth": 100`, `InternalWithOverrides`, the default, runs
/// Prettier with the library's settings and a width of 100, `AsWritten`
/// with the project's file alone and Prettier's defaults for the rest, and
/// `InternalOnly` with the library's settings alone. The library reads the
/// configuration when the comparer is built, and merges a file of JSON or
/// JSON with comments key by key; any other form, such as JavaScript or
/// YAML, runs only under `AsWritten`.
///
/// A key that the run itself needs stays the library's in every way, and
/// each answer through the formatter then carries the note `ConfigIgnored`
/// with the keys of the configuration that it set aside. A configuration
/// that can't be read or merged starts no program, and each answer gets
/// the note `NormaliserUnavailable` with `DoesntStart` and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfiguredFormatter {
    /// The formatter.
    pub formatter: KnownFormatter,
    /// The file names that it serves, in the syntax of `.gitignore`.
    pub files: Vec<String>,
    /// Whether it comes before the library's own comparison for those files.
    pub overrides: bool,
    /// The project's root: the formatter's program is found in its
    /// `node_modules/.bin` and else on the path, and Prettier's plugins in
    /// its `node_modules`.
    pub root: PathBuf,
    /// The formatter's program, for a project that pins its own, from
    /// `root` where it is relative; none to find it as `root` says.
    pub program: Option<PathBuf>,
    /// The formatter's configuration file, from `root` where it is
    /// relative, such as `.prettierrc.json`; none for none.
    pub config: Option<PathBuf>,
    /// Whose settings the formatter runs with.
    pub settings: Settings,
    /// Prettier's plugins, each a package's name, such as
    /// `prettier-plugin-sort-json`, which the library finds in
    /// `node_modules` from `root`, or a path from `root`; none for the
    /// other three formatters, which take no plugins of a list.
    pub plugins: Vec<String>,
    /// The time that one run of the formatter takes at most.
    pub timeout: Duration,
}

/// A formatter that the library knows and holds settings of its own for,
/// its preset, which sort as much as the formatter can.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnownFormatter {
    /// oxfmt.
    Oxfmt,
    /// Prettier.
    Prettier,
    /// Biome.
    Biome,
    /// dprint.
    Dprint,
}
// sokf:end configured-formatter

impl KnownFormatter {
    /// The four formatters, in the order in which detection looks for them.
    pub const ALL: &'static [KnownFormatter] = &[
        KnownFormatter::Oxfmt,
        KnownFormatter::Prettier,
        KnownFormatter::Biome,
        KnownFormatter::Dprint,
    ];

    // sokf-implements: NORM-11_AC-14
    /// The formatter's name, its program's, such as `prettier`.
    pub fn name(self) -> &'static str {
        self.preset().program
    }

    /// The formatter of a name, or none for any other text.
    pub fn from_name(name: &str) -> Option<KnownFormatter> {
        KnownFormatter::ALL
            .iter()
            .copied()
            .find(|formatter| formatter.name() == name)
    }

    /// The formatter's preset.
    pub(crate) fn preset(self) -> &'static Preset {
        let index = KnownFormatter::ALL
            .iter()
            .position(|of| *of == self)
            .expect("each formatter is in the list");
        preset::PRESETS[index]
    }
}

impl fmt::Display for KnownFormatter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What the normaliser of a known formatter is built from.
pub(crate) struct Setup<'a> {
    pub preset: &'static Preset,
    pub root: &'a Path,
    pub program: Option<&'a Path>,
    pub config: Option<&'a Path>,
    pub settings: Settings,
    pub plugins: &'a [String],
    pub timeout: Duration,
    /// The settings that the identity hashes, or none for the detected
    /// formatter.
    pub hashed_settings: Option<Settings>,
}

/// The normaliser of a known formatter, with the keys of its configuration
/// that the library set aside.
pub(crate) fn normaliser(setup: &Setup<'_>, cache: Cache) -> (Formatter, Vec<String>) {
    let preset = setup.preset;
    let root = std::path::absolute(setup.root).unwrap_or_else(|_| setup.root.to_path_buf());
    let config = setup.config.map(|config| root.join(config));
    let built = if setup.timeout.is_zero() {
        Err("the limit of a run is zero".to_owned())
    } else {
        settings::settings(&Inputs {
            preset,
            settings: setup.settings,
            config: config.as_deref(),
            root: &root,
            plugins: setup.plugins,
        })
    };
    let argv: Vec<String> = std::iter::once(preset.program)
        .chain(preset.args.iter().copied())
        .map(str::to_owned)
        .collect();
    let line = Line {
        program: preset.program.to_owned(),
        args: argv[1..].to_vec(),
    };
    let way = setup.hashed_settings.map(Settings::name);
    let (line, file, keeps, endings, ignored, hash) = match built {
        Ok(settings) => {
            let hash = formatter::settings_hash(way, &argv, &[&settings.hashed]);
            (
                Ok(line),
                Some(settings.file),
                settings.self_contained,
                settings.endings,
                settings.ignored,
                hash,
            )
        }
        // A formatter that can't run still serves only the names of its
        // preset, so that it takes no name from another rule.
        Err(why) => (
            Err(why),
            None,
            false,
            endings_of(preset, config.as_deref()),
            Vec::new(),
            formatter::settings_hash(way, &argv, &[]),
        ),
    };
    let formatter = Formatter {
        line,
        settings: file,
        timeout: setup.timeout,
        samples: Some(preset.samples),
        endings: Some(endings),
        preset: Some(preset),
        keeps,
        cache,
        hash,
        find: Find::Known {
            root,
            program: setup.program.map(Path::to_path_buf),
            preset,
        },
        located: OnceLock::new(),
        found: OnceLock::new(),
        reasons: Mutex::default(),
    };
    (formatter, ignored)
}

/// The endings that a preset's formatter serves: dprint's those of the
/// plugins that the configuration names and the library knows.
pub(crate) fn endings_of(preset: &Preset, config: Option<&Path>) -> Vec<&'static str> {
    if !preset.is_dprint() {
        return preset.samples.endings().collect();
    }
    let plugins = config
        .and_then(|config| fs::read_to_string(config).ok())
        .map(|text| json::plugins(&text))
        .unwrap_or_default();
    dprint::known(&plugins)
        .iter()
        .flat_map(|(_, plugin)| plugin.samples.endings())
        .collect()
}

/// The settings file of a run, as the tests of the presets read it.
#[cfg(test)]
pub(crate) fn written(formatter: &Formatter) -> Option<&str> {
    match &formatter.settings {
        Some(super::run::SettingsFile::Write { content, .. }) => Some(content),
        _ => None,
    }
}

// sokf-implements: NORM-4_AC-6
/// The version in the `package.json` of the npm package `package`: the one
/// in the folders above the program once its links are followed, as npm
/// installs it, or else the one in `node_modules/<package>` at the root, as
/// pnpm, whose programs are scripts, and npm on Windows install it.
pub(crate) fn package_version(root: &Path, program: &Path, package: &str) -> Option<String> {
    let named = |file: &Path| {
        fs::read_to_string(file)
            .ok()
            .and_then(|text| json::package_version(&text, package))
    };
    let real = fs::canonicalize(program).ok();
    real.iter()
        .flat_map(|real| real.ancestors().skip(1).take(5))
        .find_map(|folder| named(&folder.join("package.json")))
        // The root's package names the version of the program only where
        // the program is the root's own.
        .or_else(|| {
            if !program.starts_with(root.join("node_modules")) {
                return None;
            }
            let mut file = root.join("node_modules");
            for part in package.split('/') {
                file.push(part);
            }
            named(&file.join("package.json"))
        })
}

#[cfg(test)]
mod tests;
