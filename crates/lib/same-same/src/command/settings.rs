//! The settings of a run of a formatter that the library knows: the
//! project's configuration file, read as JSON with comments, merged onto
//! the preset's settings as the formatter's settings say, with the keys that the run needs
//! set by the library, and the keys that name other files resolved.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use jsonc_parser::{JsonValue, ParseOptions, parse_to_value};

use super::{
    json,
    preset::{Preset, dprint},
    run::SettingsFile,
};
use crate::Settings;

mod plugins;
mod references;

use references::references;

/// A value of JSON, whose objects keep their keys in sorted order, so that
/// the settings written for one configuration are always the same text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    /// A number as its text, so that it is written back as it was.
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

impl Value {
    /// The value of a text of JSON or of JSON with comments, which allows
    /// comments and trailing commas and nothing else of JSON5, or why it
    /// doesn't parse.
    pub(crate) fn parse(text: &str) -> Result<Value, String> {
        Value::parse_with(text, false)
    }

    /// The value of a text as `parse` reads it, or, `loose`, as jsonc-parser
    /// reads it by default, as dprint reads its configuration.
    fn parse_with(text: &str, loose: bool) -> Result<Value, String> {
        // An editor can save a configuration with a byte order mark, which
        // the parser takes for a token.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let options = if loose {
            ParseOptions::default()
        } else {
            ParseOptions {
                allow_comments: true,
                allow_trailing_commas: true,
                allow_loose_object_property_names: false,
                allow_missing_commas: false,
                allow_single_quoted_strings: false,
                allow_hexadecimal_numbers: false,
                allow_unary_plus_numbers: false,
                allow_bare_decimal_point_numbers: false,
                allow_non_finite_numbers: false,
                allow_extended_string_escapes: false,
            }
        };
        match parse_to_value(text, &options) {
            Ok(Some(value)) => Ok(Value::of(value)),
            Ok(None) => Err("it holds no value".to_owned()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn of(value: JsonValue<'_>) -> Value {
        match value {
            JsonValue::Null => Value::Null,
            JsonValue::Boolean(value) => Value::Bool(value),
            JsonValue::Number(number) => Value::Number(number.to_owned()),
            JsonValue::String(text) => Value::String(text.into_owned()),
            JsonValue::Array(items) => Value::Array(items.into_iter().map(Value::of).collect()),
            JsonValue::Object(object) => Value::Object(
                object
                    .into_iter()
                    .map(|(key, value)| (key.into_owned(), Value::of(value)))
                    .collect(),
            ),
        }
    }

    /// The value as JSON on one line.
    pub(crate) fn write(&self) -> String {
        let mut out = String::new();
        self.write_into(&mut out);
        out
    }

    fn write_into(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(value) => {
                let _ = write!(out, "{value}");
            }
            Value::Number(number) => out.push_str(number),
            Value::String(text) => out.push_str(&json::string(text)),
            Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    item.write_into(out);
                }
                out.push(']');
            }
            Value::Object(object) => {
                out.push('{');
                for (index, (key, value)) in object.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&json::string(key));
                    out.push_str(": ");
                    value.write_into(out);
                }
                out.push('}');
            }
        }
    }

    /// The object of a value, or none.
    fn object_mut(&mut self) -> Option<&mut BTreeMap<String, Value>> {
        match self {
            Value::Object(object) => Some(object),
            _ => None,
        }
    }

    /// The strings of a value that is a string or a list of strings.
    fn strings(&self) -> Vec<&str> {
        match self {
            Value::String(text) => vec![text.as_str()],
            Value::Array(items) => items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// The settings of a preset as a value.
fn preset_value(text: &str) -> Value {
    Value::parse(text).expect("a preset's settings are JSON")
}

// sokf-implements: NORM-11_AC-1
/// Merges `top` onto `base`: each key of `top` replaces the value of
/// `base` at the same place, two objects at one place merge key by key, and
/// the list `overrides` at the top holds the entries of `base` and then
/// those of `top`, so that a later entry wins.
pub(crate) fn merge(base: &mut Value, top: Value) {
    merge_at(base, top, true);
}

fn merge_at(base: &mut Value, top: Value, at_top: bool) {
    match (base, top) {
        (Value::Object(base), Value::Object(top)) => {
            for (key, value) in top {
                match base.get_mut(&key) {
                    Some(Value::Array(earlier)) if at_top && key == "overrides" => {
                        if let Value::Array(later) = value {
                            earlier.extend(later);
                        } else {
                            base.insert(key, value);
                        }
                    }
                    Some(existing) => merge_at(existing, value, false),
                    None => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, top) => *base = top,
    }
}

/// The configuration file of a run as the library reads it.
pub(crate) enum Read {
    /// A configuration of JSON or JSON with comments, as one object, with
    /// the folder that its relative paths resolve from.
    Merged { value: Value, folder: PathBuf },
    /// A configuration in another form, such as JavaScript or YAML, by its
    /// absolute path and its bytes.
    Unmerged { path: PathBuf, content: Vec<u8> },
}

// sokf-implements: NORM-11_AC-5
/// Reads a configuration file of a preset's formatter at `path`: a file
/// named `*.json` or `*.jsonc`, Prettier's `.prettierrc` where it holds JSON, and the key
/// `prettier` of a `package.json` for Prettier are merged; any other is
/// passed by its path, or why it can't be read.
pub(crate) fn read(preset: &Preset, path: &Path) -> Result<Read, String> {
    let shown = path.display();
    let content = fs::read(path)
        .map_err(|error| format!("the configuration file `{shown}` doesn't read: {error}"))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let prettier = preset.program == "prettier";
    let merged = path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("json") || ending.eq_ignore_ascii_case("jsonc")
    }) || (prettier && name == ".prettierrc");
    if !merged {
        return Ok(Read::Unmerged {
            path: path.to_path_buf(),
            content,
        });
    }
    // Prettier's `.prettierrc` holds JSON or YAML, so one that isn't JSON
    // is passed by its path, as a YAML file is.
    let rc = prettier && name == ".prettierrc";
    let parsed = std::str::from_utf8(&content)
        .map_err(|_| "it isn't UTF-8".to_owned())
        .and_then(|text| Value::parse_with(text, preset.is_dprint()));
    let mut value = match parsed {
        Ok(value) => value,
        Err(_) if rc => {
            return Ok(Read::Unmerged {
                path: path.to_path_buf(),
                content,
            });
        }
        Err(why) => {
            return Err(format!(
                "the configuration file `{shown}` isn't JSON or JSON with comments: {why}"
            ));
        }
    };
    if prettier && name == "package.json" {
        let key = value
            .object_mut()
            .and_then(|object| object.remove("prettier"));
        value = match key {
            Some(Value::String(shared)) => {
                return Err(format!(
                    "the key `prettier` of `{shown}` names the shared configuration `{shared}`, which the library doesn't read; name its file"
                ));
            }
            Some(value) => value,
            None => return Err(format!("`{shown}` holds no key `prettier`")),
        };
    }
    if let (true, Value::String(shared)) = (rc, &value) {
        return Err(format!(
            "`{shown}` names the shared configuration `{shared}`, which the library doesn't read; name its file"
        ));
    }
    if !matches!(value, Value::Object(_)) {
        return Err(format!(
            "the configuration file `{shown}` holds no object of settings"
        ));
    }
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok(Read::Merged { value, folder })
}

/// The settings of one run, as the normaliser of the runner takes them.
#[derive(Debug)]
pub(crate) struct RunSettings {
    /// The settings file that the run names.
    pub file: SettingsFile,
    /// What the identity hashes of the settings: their text before their
    /// paths are resolved, or the content of a file passed by its path,
    /// and the name and version of each of Prettier's plugins.
    pub hashed: String,
    /// Whether the output depends on nothing but the settings and the
    /// formatter's version, so that the cache can keep its results.
    pub self_contained: bool,
    /// The keys of the configuration that the library set aside.
    pub ignored: Vec<String>,
    /// The file endings that the run serves.
    pub endings: Vec<&'static str>,
}

/// What a run of a preset's formatter takes its settings from.
pub(crate) struct Inputs<'a> {
    pub preset: &'static Preset,
    pub settings: Settings,
    /// The configuration file, absolute, or none.
    pub config: Option<&'a Path>,
    /// The project's root, from which Prettier's plugins resolve.
    pub root: &'a Path,
    /// Prettier's plugins, by a package's name or a path.
    pub plugins: &'a [String],
}

// sokf-implements: NORM-11_AC-2
// sokf-implements: NORM-11_AC-3
// sokf-implements: NORM-11_AC-6
/// The settings of a run, or why it can't run.
pub(crate) fn settings(inputs: &Inputs<'_>) -> Result<RunSettings, String> {
    let preset = inputs.preset;
    if !inputs.plugins.is_empty() && preset.program != "prettier" {
        return Err(format!(
            "{} takes no plugins of a list; Prettier alone does",
            preset.program
        ));
    }
    // Under `internal-only` the configuration counts only for dprint's
    // plugins, without which dprint formats nothing.
    let reads = inputs.settings != Settings::InternalOnly || preset.is_dprint();
    let read = match inputs.config {
        Some(path) if reads => Some(read(preset, path)?),
        // A configuration that `internal-only` ignores still has to be
        // there, so that a wrong path doesn't pass unseen.
        Some(path) if !path.is_file() => {
            return Err(format!(
                "the configuration file `{}` doesn't read: it isn't a file",
                path.display()
            ));
        }
        _ => None,
    };
    let (user, folder) = match read {
        None => (None, inputs.root.to_path_buf()),
        Some(Read::Unmerged { path, content }) => return unmerged(inputs, path, &content),
        Some(Read::Merged { value, folder }) => (Some(value), folder),
    };
    let mut ignored = Vec::new();
    // The configuration's own plugins: Prettier's and dprint's, which the
    // library writes itself; Biome's are set aside with its linter.
    let mut user = user;
    let takes_plugins = preset.program == "prettier" || preset.is_dprint();
    let listed = user
        .as_mut()
        .filter(|_| takes_plugins)
        .map(take_plugins)
        .unwrap_or_default();
    let user_plugins: Vec<String> = listed.iter().map(|(_, plugin)| plugin.clone()).collect();
    let known = if preset.is_dprint() {
        dprint::known(&user_plugins)
    } else {
        Vec::new()
    };
    let mut value = match inputs.settings {
        Settings::AsWritten => Value::Object(BTreeMap::new()),
        _ => base(preset, &known),
    };
    if inputs.settings != Settings::InternalOnly
        && let Some(mut user) = user
    {
        set_aside(preset, &known, &mut user, &mut ignored);
        merge(&mut value, user);
        // A plugin of dprint's that the library doesn't know, or a second of
        // one kind, doesn't load.
        for (index, plugin) in &listed {
            if preset.is_dprint() && !known.iter().any(|(name, _)| name == plugin) {
                ignored.push(format!("plugins[{index}]"));
            }
        }
    }
    own_keys(preset, inputs.settings, &known, &mut value);
    let mut hashed = value.clone();
    let mut self_contained = true;
    let mut plugin_hash = String::new();
    if preset.program == "prettier" {
        // The configuration's plugins count where the way reads it.
        let user_plugins = if inputs.settings == Settings::InternalOnly {
            &[][..]
        } else {
            &user_plugins[..]
        };
        let (names, paths, hash) = prettier_plugins(inputs, user_plugins, &folder)?;
        plugin_hash = hash;
        if !paths.is_empty() {
            self_contained = false;
            insert(&mut hashed, "plugins", Value::Array(names));
            insert(&mut value, "plugins", Value::Array(paths));
        }
    }
    if !references(preset, &mut value, &folder)? {
        self_contained = false;
    }
    let endings = if preset.is_dprint() {
        known
            .iter()
            .flat_map(|(_, plugin)| plugin.samples.endings())
            .collect()
    } else {
        preset.samples.endings().collect()
    };
    Ok(RunSettings {
        file: SettingsFile::Write {
            name: preset.settings_file.to_owned(),
            content: value.write(),
        },
        hashed: hashed.write() + &plugin_hash,
        self_contained,
        ignored,
        endings,
    })
}

/// Prettier's plugins, the list's from the root and the configuration's
/// from its folder, each as written and as its module file, with the name
/// and version of each for the identity, or why one isn't found.
fn prettier_plugins(
    inputs: &Inputs<'_>,
    user_plugins: &[String],
    folder: &Path,
) -> Result<(Vec<Value>, Vec<Value>, String), String> {
    let wanted = inputs
        .plugins
        .iter()
        .map(|plugin| (plugin, inputs.root))
        .chain(user_plugins.iter().map(|plugin| (plugin, folder)));
    let mut names = Vec::new();
    let mut paths = Vec::new();
    let mut hash = String::new();
    for (plugin, from) in wanted {
        let found = plugins::resolve(plugin, from, inputs.root)?;
        let _ = write!(
            hash,
            " {}@{}",
            plugin,
            found.version.as_deref().unwrap_or_default()
        );
        names.push(Value::String(plugin.clone()));
        paths.push(Value::String(written_path(&found.module)));
    }
    Ok((names, paths, hash))
}

// sokf-implements: NORM-11_AC-7
/// The text of an absolute path as a run's settings write it: in the
/// platform's own form, with its separator and without a folder `.`, as
/// Node.js's `path.resolve` writes it on Windows, because a plugin of
/// Prettier's, such as the Tailwind plugin, finds another plugin only by
/// that very text. Windows also drops each folder `..`, and Unix keeps it,
/// because a link before it would name another folder.
fn written_path(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// The settings of a configuration that the library doesn't merge: under
/// `as-written`, the file by its path, which keeps nothing in the cache.
fn unmerged(inputs: &Inputs<'_>, path: PathBuf, content: &[u8]) -> Result<RunSettings, String> {
    let shown = path.display();
    if inputs.preset.is_dprint() {
        return Err(format!(
            "the configuration file `{shown}` isn't JSON or JSON with comments, which dprint reads alone"
        ));
    }
    if inputs.settings != Settings::AsWritten {
        return Err(format!(
            "the configuration file `{shown}` isn't JSON or JSON with comments, which the library merges; `{}` runs it as written",
            Settings::AsWritten
        ));
    }
    if !inputs.plugins.is_empty() {
        return Err(format!(
            "the plugins of the list can't be added to `{shown}`, which the library doesn't merge; name them in it"
        ));
    }
    let mut hashed = String::from("file ");
    hashed.push_str(
        &path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    hashed.push(' ');
    hashed.push_str(&String::from_utf8_lossy(content));
    Ok(RunSettings {
        file: SettingsFile::At(path),
        hashed,
        self_contained: false,
        ignored: Vec::new(),
        endings: inputs.preset.samples.endings().collect(),
    })
}

/// Takes the plugins out of a configuration, each string with its place in
/// the configuration's list.
fn take_plugins(user: &mut Value) -> Vec<(usize, String)> {
    let plugins = user
        .object_mut()
        .and_then(|object| object.remove("plugins"));
    match plugins {
        Some(Value::String(plugin)) => vec![(0, plugin)],
        Some(Value::Array(items)) => items
            .into_iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                Value::String(plugin) => Some((index, plugin)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The preset's settings, with dprint's for the plugins that it knows.
fn base(preset: &Preset, known: &[(String, &'static dprint::Plugin)]) -> Value {
    let mut value = preset_value(preset.settings);
    for (_, plugin) in known {
        insert(&mut value, plugin.key, preset_value(plugin.settings));
    }
    value
}

/// Sets `key` at the top of `value`.
fn insert(value: &mut Value, key: &str, item: Value) {
    if let Some(object) = value.object_mut() {
        object.insert(key.to_owned(), item);
    }
}

/// The keys at the top of each formatter's settings that the run needs.
const OXFMT_OWN: &[&str] = &["ignorePatterns"];
const BIOME_OWN: &[&str] = &["root", "vcs", "files", "linter", "plugins"];
const BIOME_NESTED: &[(&str, &str)] = &[("formatter", "includes"), ("assist", "includes")];
const DPRINT_OWN: &[&str] = &["includes", "excludes", "incremental"];

// sokf-implements: NORM-11_AC-4
/// Takes out of a configuration each key that the library sets itself,
/// and records it: oxfmt's ignore patterns; Biome's `root`, `vcs`, `files`,
/// `linter`, `plugins`, which run as lint rules, and the `includes` of its
/// formatter and assist, and the linter of its overrides; dprint's `includes`, `excludes`, `incremental` and the
/// section of each plugin that it doesn't load.
fn set_aside(
    preset: &Preset,
    known: &[(String, &'static dprint::Plugin)],
    user: &mut Value,
    ignored: &mut Vec<String>,
) {
    let Some(object) = user.object_mut() else {
        return;
    };
    let mut take = |object: &mut BTreeMap<String, Value>, key: &str, shown: String| {
        if object.remove(key).is_some() {
            ignored.push(shown);
        }
    };
    match preset.program {
        "oxfmt" => {
            for key in OXFMT_OWN {
                take(object, key, (*key).to_owned());
            }
        }
        "prettier" => {
            // An entry of `overrides` names its plugins as the top does,
            // which the library resolves only at the top.
            if let Some(Value::Array(overrides)) = object.get_mut("overrides") {
                for (index, entry) in overrides.iter_mut().enumerate() {
                    if let Some(Value::Object(options)) = entry
                        .object_mut()
                        .and_then(|entry| entry.get_mut("options"))
                    {
                        take(
                            options,
                            "plugins",
                            format!("overrides[{index}].options.plugins"),
                        );
                    }
                }
            }
        }
        "biome" => {
            for key in BIOME_OWN {
                take(object, key, (*key).to_owned());
            }
            for (outer, inner) in BIOME_NESTED {
                if let Some(Value::Object(section)) = object.get_mut(*outer) {
                    take(section, inner, format!("{outer}.{inner}"));
                }
            }
            if let Some(Value::Array(overrides)) = object.get_mut("overrides") {
                for (index, entry) in overrides.iter_mut().enumerate() {
                    if let Value::Object(entry) = entry {
                        take(entry, "linter", format!("overrides[{index}].linter"));
                        take(entry, "plugins", format!("overrides[{index}].plugins"));
                    }
                }
            }
        }
        "dprint" => {
            for key in DPRINT_OWN {
                take(object, key, (*key).to_owned());
            }
            let sections: Vec<String> = object
                .iter()
                .filter(|(key, value)| {
                    matches!(value, Value::Object(_))
                        && !known.iter().any(|(_, plugin)| plugin.key == key.as_str())
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in sections {
                take(object, &key, key.clone());
            }
        }
        _ => {}
    }
}

/// Sets the keys that the run needs, in each way of settings: oxfmt's empty
/// ignore patterns; Biome's root, version control and files, the preset's,
/// and its linter, the preset's or, under `as-written`, switched off;
/// dprint's plugins that the library knows, and incremental off.
fn own_keys(
    preset: &Preset,
    settings: Settings,
    known: &[(String, &'static dprint::Plugin)],
    value: &mut Value,
) {
    let preset_settings = preset_value(preset.settings);
    let from_preset = |key: &str| match &preset_settings {
        Value::Object(object) => object.get(key).cloned(),
        _ => None,
    };
    match preset.program {
        "oxfmt" => insert(value, "ignorePatterns", Value::Array(Vec::new())),
        "biome" => {
            for key in ["root", "vcs", "files"] {
                if let Some(item) = from_preset(key) {
                    insert(value, key, item);
                }
            }
            // sokf-implements: NORM-11_AC-4
            // A lint rule that reports what it can't fix fails the run, so
            // the linter runs only as the preset sets it.
            let linter = if settings == Settings::AsWritten {
                preset_value(r#"{"enabled": false}"#)
            } else {
                from_preset("linter").unwrap_or(Value::Null)
            };
            insert(value, "linter", linter);
        }
        "dprint" => {
            insert(
                value,
                "plugins",
                Value::Array(
                    known
                        .iter()
                        .map(|(name, _)| Value::String(name.clone()))
                        .collect(),
                ),
            );
            insert(value, "incremental", Value::Bool(false));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
