//! The samples of the presets: for each file ending that a preset formats,
//! a short text that each preset's formatter leaves as it is, so that a
//! formatter that fails on it fails for a reason of its environment, never
//! of a text.

/// The name of a sample's file, before its ending.
pub(super) const NAME: &str = "sample";

/// The samples of the file endings that one preset formats.
#[derive(Debug)]
pub(crate) struct Samples(pub &'static [(&'static str, &'static str)]);

impl Samples {
    /// The ending and the sample of a file name, by its last ending, or none.
    pub(crate) fn of(&self, name: &str) -> Option<(&'static str, &'static str)> {
        let (_, ending) = name.rsplit_once('.')?;
        self.0.iter().copied().find(|(of, _)| *of == ending)
    }

    /// The endings that have a sample.
    pub(crate) fn endings(&self) -> impl Iterator<Item = &'static str> {
        self.0.iter().map(|(ending, _)| *ending)
    }
}

/// The sample of each file ending, which every preset that formats the
/// ending leaves as it is. Glimmer, which formats Handlebars, removes the
/// final newline.
pub(super) const MARKDOWN: &str = "# Sample\n\nText.\n";
pub(super) const JSON: &str = "{ \"a\": 1 }\n";
pub(super) const JSON5: &str = "{ a: 1 }\n";
pub(super) const YAML: &str = "a: 1\n";
pub(super) const TOML: &str = "a = 1\n";
pub(super) const SCRIPT: &str = "const a = 1;\n";
pub(super) const CSS: &str = "a {\n  color: red;\n}\n";
pub(super) const SASS: &str = "a\n  color: red\n";
pub(super) const HTML: &str = "<p>a</p>\n";
pub(super) const VUE: &str = "<template><p>a</p></template>\n";
pub(super) const GRAPHQL: &str = "type A {\n  a: Int\n}\n";
pub(super) const HANDLEBARS: &str = "<p>{{a}}</p>";
