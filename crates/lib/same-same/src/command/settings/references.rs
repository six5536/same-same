//! The keys of a run's settings that name another file, which take their
//! absolute paths from the configuration's folder, because the settings
//! file lies in the run's folder, where a relative path resolves to nothing.

use std::{collections::BTreeMap, path::Path};

use super::Value;
use crate::command::preset::Preset;

// sokf-implements: NORM-11_AC-7
/// Writes each key of the settings that names another file with its
/// absolute path from the configuration's folder: Biome's `extends`, dprint's `extends` and its plugins by a path, and oxfmt's
/// Tailwind configuration and stylesheet; gives whether none was there,
/// or why one can't be resolved.
pub(super) fn references(
    preset: &Preset,
    value: &mut Value,
    folder: &Path,
) -> Result<bool, String> {
    let Some(object) = value.object_mut() else {
        return Ok(true);
    };
    let mut none = true;
    match preset.program {
        "biome" => {
            if let Some(item) = object.get_mut("extends") {
                none = false;
                // A package, or `//` for the configuration of a folder
                // above, is no file beside the configuration.
                resolve_paths(item, folder, |text| {
                    (is_url(text) || !folder.join(text).is_file()).then(|| {
                        format!("Biome's `extends` names `{text}`, which isn't a file beside the configuration; a package or the configuration of a folder above doesn't resolve from the run's folder")
                    })
                })?;
            }
        }
        "dprint" => {
            if let Some(item) = object.get_mut("extends") {
                none = false;
                resolve_paths(item, folder, missing(folder, "extends"))?;
            }
            if let Some(item) = object.get_mut("plugins") {
                if item.strings().iter().any(|plugin| !is_url(plugin)) {
                    none = false;
                }
                resolve_paths(item, folder, missing(folder, "plugins"))?;
            }
        }
        "prettier" => {
            // A plugin's option names a file as Prettier's own options never
            // do: the Tailwind plugin's by name, and any by a relative path.
            if !resolve_options(object, folder)? {
                none = false;
            }
            if let Some(Value::Array(entries)) = object.get_mut("overrides") {
                for entry in entries {
                    if let Some(options) = entry
                        .object_mut()
                        .and_then(|entry| entry.get_mut("options"))
                        .and_then(Value::object_mut)
                        && !resolve_options(options, folder)?
                    {
                        none = false;
                    }
                }
            }
        }
        "oxfmt" => {
            let mut tailwinds: Vec<&mut Value> = Vec::new();
            let (top, overrides) = split_overrides(object);
            tailwinds.extend(top);
            for entry in overrides {
                if let Some(options) = entry
                    .object_mut()
                    .and_then(|entry| entry.get_mut("options"))
                    .and_then(Value::object_mut)
                    && let Some(tailwind) = options.get_mut("sortTailwindcss")
                {
                    tailwinds.push(tailwind);
                }
            }
            for tailwind in tailwinds {
                let Some(tailwind) = tailwind.object_mut() else {
                    continue;
                };
                for key in ["config", "stylesheet"] {
                    if let Some(item) = tailwind.get_mut(key) {
                        none = false;
                        resolve_paths(item, folder, missing(folder, key))?;
                    }
                }
            }
        }
        _ => {}
    }
    Ok(none)
}

/// The options of Prettier's plugins that name a file.
const PRETTIER_FILES: &[&str] = &["tailwindConfig", "tailwindStylesheet", "tailwindEntryPoint"];

/// Writes each of Prettier's options of `options` that names a file, one of
/// `PRETTIER_FILES` or a string that starts with `./` or `../`, and on
/// Windows `.\\` or `..\\`, but `$schema`, with its
/// absolute path from `folder`; gives whether none was there, or why one
/// names no file.
fn resolve_options(options: &mut BTreeMap<String, Value>, folder: &Path) -> Result<bool, String> {
    let mut none = true;
    for (key, value) in options.iter_mut() {
        // Prettier's own `$schema` and `filepath` name no file of the run.
        if ["overrides", "$schema", "filepath"].contains(&key.as_str()) {
            continue;
        }
        let Value::String(text) = value else {
            continue;
        };
        if PRETTIER_FILES.contains(&key.as_str()) || is_relative(text) {
            none = false;
            resolve_paths(value, folder, missing(folder, key))?;
        }
    }
    Ok(none)
}

/// The top-level `sortTailwindcss` of oxfmt's settings and the entries of
/// its `overrides`.
fn split_overrides(object: &mut BTreeMap<String, Value>) -> (Option<&mut Value>, Vec<&mut Value>) {
    let mut top = None;
    let mut overrides = Vec::new();
    for (key, value) in object.iter_mut() {
        match (key.as_str(), value) {
            ("sortTailwindcss", value) => top = Some(value),
            ("overrides", Value::Array(entries)) => overrides.extend(entries.iter_mut()),
            _ => {}
        }
    }
    (top, overrides)
}

/// Why a path of `key` that names no file from `folder` can't be taken.
fn missing<'a>(folder: &'a Path, key: &'a str) -> impl Fn(&str) -> Option<String> + 'a {
    move |text: &str| {
        (!is_url(text) && !folder.join(text).exists()).then(|| {
            format!(
                "`{key}` names `{text}`, which the library doesn't find beside the configuration"
            )
        })
    }
}

/// Whether a reference is a URL or a package of a scheme, such as dprint's
/// `npm:@dprint/json@0.26.0`, which stays as written, and not a path.
fn is_url(text: &str) -> bool {
    text.contains(':') && !Path::new(text).is_absolute()
}

/// Writes each string of a value that is a path with its absolute path
/// from `folder`, in the platform's own form; a URL stays as written;
/// `refused` gives why a string can't be taken.
fn resolve_paths(
    item: &mut Value,
    folder: &Path,
    refused: impl Fn(&str) -> Option<String>,
) -> Result<(), String> {
    let one = |text: &mut String| -> Result<(), String> {
        if let Some(why) = refused(text) {
            return Err(why);
        }
        if !is_url(text) {
            *text = super::written_path(&folder.join(&*text));
        }
        Ok(())
    };
    match item {
        Value::String(text) => one(text),
        Value::Array(items) => {
            for item in items {
                if let Value::String(text) = item {
                    one(text)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Whether a text is a relative path that starts with `./` or `../`, or on
/// Windows with `.\\` or `..\\`.
pub(super) fn is_relative(text: &str) -> bool {
    ["./", "../"]
        .iter()
        .chain(if cfg!(windows) {
            &[".\\", "..\\"][..]
        } else {
            &[]
        })
        .any(|start| text.starts_with(start))
}
