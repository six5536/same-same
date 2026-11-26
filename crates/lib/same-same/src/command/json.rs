//! The little JSON that the presets read and write: the name and version of
//! an npm package, a top-level key of a `package.json`, the plugins of
//! dprint's configuration, and a string written as JSON.

use std::fmt::Write as _;

use jsonc_parser::{JsonValue, ParseOptions, parse_to_value};

/// The top-level object of a text of JSON or JSON with comments, or none.
fn object(text: &str) -> Option<jsonc_parser::JsonObject<'_>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match parse_to_value(text, &ParseOptions::default()).ok()?? {
        JsonValue::Object(object) => Some(object),
        _ => None,
    }
}

/// The version of a `package.json`, where its name is `package`.
pub(crate) fn package_version(text: &str, package: &str) -> Option<String> {
    let object = object(text)?;
    (object.get_string("name")?.as_ref() == package)
        .then(|| object.get_string("version").map(ToString::to_string))
        .flatten()
}

/// Whether a text's top-level object holds the key `key`.
#[cfg_attr(
    not(feature = "detect"),
    expect(dead_code, reason = "detection reads Prettier's key")
)]
pub(crate) fn has_key(text: &str, key: &str) -> bool {
    object(text).is_some_and(|object| object.get(key).is_some())
}

/// The plugins of a configuration of dprint, as its `plugins` gives them.
pub(crate) fn plugins(text: &str) -> Vec<String> {
    let Some(object) = object(text) else {
        return Vec::new();
    };
    object
        .get_array("plugins")
        .map(|plugins| {
            plugins
                .iter()
                .filter_map(|plugin| match plugin {
                    JsonValue::String(plugin) => Some(plugin.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A text as a string of JSON, in quotation marks.
pub(crate) fn string(text: &str) -> String {
    let mut written = String::from("\"");
    for char in text.chars() {
        match char {
            '"' => written.push_str("\\\""),
            '\\' => written.push_str("\\\\"),
            '\n' => written.push_str("\\n"),
            '\r' => written.push_str("\\r"),
            '\t' => written.push_str("\\t"),
            char if char < ' ' => {
                let _ = write!(written, "\\u{:04x}", u32::from(char));
            }
            char => written.push(char),
        }
    }
    written.push('"');
    written
}
