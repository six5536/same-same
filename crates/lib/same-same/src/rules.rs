//! The rules by which the library reads a format, with their version.

use crate::{Format, NamedSet};

// sokf:begin rules
/// The rules of one format at one version, with the rules of its front
/// matter and of each format in which it reads a fence.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rules {
    format: Format,
    version: u16,
    front_matter: Option<(Format, u16)>,
    /// Sorted by tag, each format once.
    fences: Vec<(Format, u16)>,
}

impl Rules {
    /// The format that the rules read.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The version of the format's own rules, from 1.
    pub fn version(&self) -> u16 {
        self.version
    }

    /// The stable tag: the format's tag and the version, such as `json.1`,
    /// then for Markdown the rules of its front matter and of its fence
    /// formats, each in a part of its own, such as
    /// `md.1/fm+yaml.1/jsonc.1+yaml.1`.
    pub fn tag(&self) -> String {
        // sokf-implements: CMP-14_AC-1
        let mut tag = part(self.format, self.version);
        // sokf-implements: CMP-14_AC-2
        if let Some((format, version)) = self.front_matter {
            tag.push_str("/fm+");
            tag.push_str(&part(format, version));
        }
        if !self.fences.is_empty() {
            let fences: Vec<String> = self
                .fences
                .iter()
                .map(|(format, version)| part(*format, *version))
                .collect();
            tag.push('/');
            tag.push_str(&fences.join("+"));
        }
        tag
    }
}
// sokf:end rules

impl Rules {
    /// The rules of a format at a version, with no front matter and no
    /// fences.
    #[cfg_attr(
        not(any(
            test,
            feature = "markdown",
            feature = "json",
            feature = "toml",
            feature = "yaml",
            feature = "javascript"
        )),
        expect(dead_code, reason = "the readers of the formats build them")
    )]
    pub(crate) fn new(format: Format, version: u16) -> Rules {
        Rules {
            format,
            version,
            front_matter: None,
            fences: Vec::new(),
        }
    }

    /// The same rules, reading front matter by `rules`.
    #[cfg_attr(
        not(any(test, feature = "markdown")),
        expect(dead_code, reason = "the reader of Markdown calls it")
    )]
    #[must_use]
    pub(crate) fn with_front_matter(mut self, rules: &Rules) -> Rules {
        self.front_matter = Some((rules.format, rules.version));
        self
    }

    /// The same rules, reading fences of the format of `rules` by them.
    #[cfg_attr(
        not(any(test, feature = "markdown")),
        expect(dead_code, reason = "the reader of Markdown calls it")
    )]
    #[must_use]
    pub(crate) fn with_fence(mut self, rules: &Rules) -> Rules {
        let fence = (rules.format, rules.version);
        if !self
            .fences
            .iter()
            .any(|(format, _)| *format == rules.format)
        {
            self.fences.push(fence);
            self.fences.sort_by_key(|(format, _)| format.tag());
        }
        self
    }

    /// The named things that a text read by these rules can report, beside
    /// `line-endings` and `byte-order-mark`.
    pub(crate) fn named(&self) -> NamedSet {
        let mut named = self.format.named();
        for (format, _) in self.front_matter.iter().chain(&self.fences) {
            named = named.union(format.named());
        }
        named
    }
}

/// One part of a tag: a format's tag and a version.
fn part(format: Format, version: u16) -> String {
    format!("{}.{version}", format.tag())
}

#[cfg(test)]
mod tests;
