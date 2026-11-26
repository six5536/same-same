//! The directives of a YAML text, `%YAML`, `%TAG` and reserved ones, which
//! saphyr's parser reads and drops with no event: each line that starts
//! with `%`, by its name and its parameters.

use std::{iter, ops::Range};

use crate::formats::yaml;

/// A directive: its name and its parameters, as written, and its span from
/// its `%` to the end of its last part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Directive {
    pub(super) span: Range<usize>,
    name: String,
    params: Vec<String>,
}

impl Directive {
    /// The value of the directive's leaf: `%`, then its name and each of its
    /// parameters, each after its length, so that no other value of a leaf
    /// of YAML equals it.
    pub(super) fn value(&self) -> Vec<u8> {
        let mut value = vec![b'%'];
        for part in iter::once(&self.name).chain(&self.params) {
            yaml::push_bytes(&mut value, part.as_bytes());
        }
        value
    }

    /// The version that a `%YAML` directive names.
    pub(super) fn version(&self) -> Option<&str> {
        (self.name == "YAML").then(|| self.params.first().map_or("", String::as_str))
    }

    /// The prefix that a `%TAG` directive gives its handle.
    pub(super) fn tag_prefix(&self) -> Option<&str> {
        match (self.name.as_str(), &self.params[..]) {
            ("TAG", [_, prefix, ..]) => Some(prefix),
            _ => None,
        }
    }
}

// sokf-implements: FMT-5_AC-27
/// Each line of a text that starts with `%`, in the order of the text, as a
/// directive: its name and its parameters are the runs of characters other
/// than a space, a tab and a line break, and a `#` after a space or a tab
/// starts the comment that ends the line. Which of the lines lie in a
/// scalar's content, and so are none, the caller tells by the scalars.
pub(super) fn directives(text: &str) -> Vec<Directive> {
    let mut found = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive(['\n', '\r']) {
        let start = at;
        at += line.len();
        let Some(rest) = line.strip_prefix('%') else {
            continue;
        };
        let content = rest.trim_end_matches(['\n', '\r']);
        let mut parts = Vec::new();
        let mut offset = start + 1;
        let mut end = offset;
        for (index, part) in content.split([' ', '\t']).enumerate() {
            let part_start = offset;
            offset += part.len() + 1;
            if part.is_empty() {
                continue;
            }
            // Every part but the name stands after a space or a tab.
            if index > 0 && part.starts_with('#') {
                break;
            }
            parts.push(part.to_owned());
            end = part_start + part.len();
        }
        let mut parts = parts.into_iter();
        found.push(Directive {
            span: start..end,
            name: parts.next().unwrap_or_default(),
            params: parts.collect(),
        });
    }
    found
}

#[cfg(test)]
mod tests;
