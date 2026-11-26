//! The trait of a format's reader, and the registry that finds the reader of
//! each format that the build compiles.

use crate::{Format, Rules, stream::Stream};

// sokf:begin reader
/// A format's reader, which turns a prepared text into its stream of
/// meaning. The comparer calls a reader only for a format that the caller
/// turned on, and a text that the reader can't parse goes on to the bytes.
pub(crate) trait Reader: Send + Sync {
    /// The rules that this reader applies, with their version, and for
    /// Markdown those of its front matter and of each fence format.
    fn rules(&self, fences: FenceFormats) -> Rules;

    /// The stream of a prepared text, which holds no CRLF and no byte order
    /// mark; a fragment is read as a whole document, without front matter.
    fn read(
        &self,
        text: &str,
        fragment: bool,
        fences: FenceFormats,
    ) -> Result<Stream, ParseFailure>;

    /// Whether a node of the `Open` of this value reads its meaning from how
    /// its children join, as a list of Markdown reads its tightness from the
    /// blank lines between its items, so that a range of a whole file inside
    /// it isn't whole; none by default.
    fn joins(&self, _open: &[u8]) -> bool {
        false
    }
}

/// Why a text doesn't parse: the line, from 1, of the prepared text, and the
/// parser's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParseFailure {
    pub line: u32,
    pub message: String,
}

/// The formats in which a reader of Markdown reads the code of a fence, and
/// how deep in fences of Markdown the text lies, 0 for a whole text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FenceFormats {
    pub formats: FormatSet,
    pub depth: u8,
}

/// A set of formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct FormatSet(u32);
// sokf:end reader

impl FormatSet {
    pub(crate) fn insert(&mut self, format: Format) {
        self.0 |= 1 << format.index();
    }

    pub(crate) fn contains(self, format: Format) -> bool {
        self.0 & (1 << format.index()) != 0
    }

    /// The formats of the set, in the order of `Format`.
    pub(crate) fn iter(self) -> impl Iterator<Item = Format> {
        Format::ALL
            .iter()
            .copied()
            .filter(move |format| self.contains(*format))
    }
}

impl FromIterator<Format> for FormatSet {
    fn from_iter<I: IntoIterator<Item = Format>>(iter: I) -> FormatSet {
        let mut set = FormatSet::default();
        for format in iter {
            set.insert(format);
        }
        set
    }
}

// sokf:begin registry
/// The reader of a format, where the build compiles one. Each format's
/// module gives its reader behind the format's feature, and a format whose
/// module gives none is not compiled.
pub(crate) fn reader(format: Format) -> Option<&'static dyn Reader> {
    match format {
        #[cfg(feature = "markdown")]
        Format::Markdown => crate::formats::markdown::reader(),
        #[cfg(feature = "json")]
        Format::Json | Format::Jsonc => crate::formats::json::reader(format),
        #[cfg(feature = "toml")]
        Format::Toml => crate::formats::toml::reader(),
        #[cfg(feature = "yaml")]
        Format::Yaml => crate::formats::yaml::reader(),
        #[cfg(feature = "javascript")]
        Format::JavaScript
        | Format::Jsx
        | Format::TypeScript
        | Format::Tsx
        | Format::TypeScriptDeclaration => crate::formats::script::reader(format),
        #[cfg(not(all(
            feature = "markdown",
            feature = "json",
            feature = "toml",
            feature = "yaml",
            feature = "javascript"
        )))]
        _ => None,
    }
}
// sokf:end registry
