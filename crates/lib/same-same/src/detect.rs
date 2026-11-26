//! Detection: the formatter that a project uses, found by its configuration
//! file at the project's root, and run as a normaliser with its preset.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    Cache, Settings,
    command::{self, Formatter, Preset, known, preset},
};

// sokf:begin detect
/// The detection of a project's formatter, which a caller asks for with
/// `Builder::detect`. The formatter runs with the settings of the library's
/// preset, never with the project's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detect {
    /// The project's root, where the formatter's configuration file and
    /// `node_modules/.bin` lie.
    pub root: PathBuf,
    /// The time that one run of the formatter takes at most.
    pub timeout: Duration,
}

/// The formatter of a project's root, found without running it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedFormatter {
    /// The formatter's program, such as `prettier`, which names it in an
    /// answer.
    pub name: String,
    /// Its program in `node_modules/.bin` at the root or on the path, or
    /// none where it is in neither.
    pub program: Option<PathBuf>,
    /// The configuration file that revealed it.
    pub found_by: PathBuf,
    /// Its version, where the `package.json` of its npm package gives one.
    pub version: Option<String>,
    /// The file names that it formats, as patterns such as `*.css`, apart
    /// from its own configuration files, the lock files of npm and pnpm,
    /// and, for dprint, names with a character of a glob. For dprint, the
    /// names of the plugins that the root's configuration names itself, and
    /// none where it takes its plugins from a configuration that it
    /// extends.
    pub names: Vec<String>,
}
// sokf:end detect

// sokf:begin detected
// sokf-implements: NORM-4_AC-1
// sokf-implements: NORM-4_AC-2
// sokf-implements: NORM-4_AC-9
/// The formatter of a project's root: oxfmt, Prettier, Biome or dprint, the
/// first whose configuration file lies at the root, found without running
/// it, or none.
pub fn detected(root: &Path) -> Option<DetectedFormatter> {
    let root = std::path::absolute(root).ok()?;
    let found = find(&root)?;
    let program = bin(&root, found.preset.program);
    let version = program
        .as_ref()
        .and_then(|program| known::package_version(&root, program, found.preset.package));
    Some(DetectedFormatter {
        name: found.preset.program.to_owned(),
        program,
        found_by: found.file,
        version,
        names: found
            .endings
            .iter()
            .map(|ending| format!("*.{ending}"))
            .collect(),
    })
}
// sokf:end detected

/// What a root's files reveal of its formatter: its preset, the file that
/// revealed it, and the endings that it serves.
struct Found {
    preset: &'static Preset,
    file: PathBuf,
    endings: Vec<&'static str>,
}

/// The formatter that a root's configuration files reveal, or none.
fn find(root: &Path) -> Option<Found> {
    let mut names: Vec<String> = fs::read_dir(root)
        .ok()?
        .flatten()
        // A folder or a broken link of a configuration's name reveals no
        // formatter, because the formatter reads no settings from it.
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    // The order of a folder's entries is the platform's, so the names are
    // sorted, and each formatter takes its files in their order.
    names.sort();
    preset::PRESETS.into_iter().find_map(|preset| {
        let name = preset
            .config_files
            .iter()
            .find_map(|pattern| names.iter().find(|name| preset::matches(pattern, name)))
            .cloned()
            .or_else(|| {
                (preset.program == "prettier" && has_prettier_key(root))
                    .then(|| "package.json".to_owned())
            })?;
        let file = root.join(&name);
        let endings = known::endings_of(preset, Some(&file));
        Some(Found {
            preset,
            file,
            endings,
        })
    })
}

/// Whether the `package.json` at the root has a top-level key `prettier`.
fn has_prettier_key(root: &Path) -> bool {
    fs::read_to_string(root.join("package.json"))
        .is_ok_and(|text| command::json::has_key(&text, "prettier"))
}

/// The program of a formatter in `node_modules/.bin` at the root, and else
/// on the path.
fn bin(root: &Path, name: &str) -> Option<PathBuf> {
    command::program::in_folder(&root.join("node_modules").join(".bin"), name)
        .or_else(|| command::program::program(name, &command::environment()))
}

// sokf-implements: NORM-4_AC-5
/// The normaliser of the formatter that a root reveals: the configured
/// formatter of `internal-only` with the file that revealed it, whose
/// plugins dprint takes, and no program given, and the comparer's cache, or
/// none where the root reveals none.
pub(crate) fn formatter(detect: &Detect, cache: Cache) -> Option<Formatter> {
    let root = std::path::absolute(&detect.root).ok()?;
    let found = find(&root)?;
    let (formatter, _) = known::normaliser(
        &known::Setup {
            preset: found.preset,
            root: &root,
            program: None,
            config: Some(&found.file),
            settings: Settings::InternalOnly,
            plugins: &[],
            timeout: detect.timeout,
            hashed_settings: None,
        },
        cache,
    );
    Some(formatter)
}

#[cfg(test)]
mod tests;
