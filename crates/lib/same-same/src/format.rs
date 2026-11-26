//! The formats that the library compares by meaning, and the file names of
//! each.

use crate::{Named, NamedSet};

// sokf:begin format
/// A format that the library compares by meaning, when its cargo feature is
/// compiled and the caller names it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    /// Markdown, with its front matter and its fences.
    Markdown,
    /// JSON.
    Json,
    /// JSON with comments.
    Jsonc,
    /// TOML.
    Toml,
    /// YAML.
    Yaml,
    /// JavaScript.
    JavaScript,
    /// JavaScript with JSX.
    Jsx,
    /// TypeScript.
    TypeScript,
    /// TypeScript with JSX.
    Tsx,
    /// A TypeScript declaration, such as `index.d.ts`.
    TypeScriptDeclaration,
}

impl Format {
    /// Every format, in the order of the type.
    pub const ALL: &'static [Format] = &[
        Format::Markdown,
        Format::Json,
        Format::Jsonc,
        Format::Toml,
        Format::Yaml,
        Format::JavaScript,
        Format::Jsx,
        Format::TypeScript,
        Format::Tsx,
        Format::TypeScriptDeclaration,
    ];

    /// The format that a file name stands for, or none. The name can be a
    /// path, whose last components the patterns match.
    pub fn from_name(name: &str) -> Option<Format> {
        names::format(name)
    }

    /// The stable short tag, such as `md`, `jsonc` or `d.ts`.
    pub fn tag(self) -> &'static str {
        // sokf-implements: CMP-2_AC-3
        match self {
            Format::Markdown => "md",
            Format::Json => "json",
            Format::Jsonc => "jsonc",
            Format::Toml => "toml",
            Format::Yaml => "yaml",
            Format::JavaScript => "js",
            Format::Jsx => "jsx",
            Format::TypeScript => "ts",
            Format::Tsx => "tsx",
            Format::TypeScriptDeclaration => "d.ts",
        }
    }

    /// The cargo feature that compiles the format.
    pub fn feature(self) -> &'static str {
        match self {
            Format::Markdown => "markdown",
            Format::Json | Format::Jsonc => "json",
            Format::Toml => "toml",
            Format::Yaml => "yaml",
            Format::JavaScript
            | Format::Jsx
            | Format::TypeScript
            | Format::Tsx
            | Format::TypeScriptDeclaration => "javascript",
        }
    }
}
// sokf:end format

impl Format {
    /// The number of formats, which the arrays indexed by a format hold.
    pub(crate) const COUNT: usize = Format::ALL.len();

    /// The index of the format in the order of the type.
    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    // sokf-implements: FMT-1_AC-8
    /// The named things that the format's own reader reports, beside
    /// `line-endings` and `byte-order-mark`, which every text has. Markdown
    /// reports those of its front matter and its fences, which its rules add.
    /// `region-indent`, which only a range of a whole file holds, is listed
    /// where the format reads indentation as structure, so that a whole
    /// range's indentation can carry meaning: in Markdown and YAML.
    pub(crate) fn named(self) -> NamedSet {
        let named: &[Named] = match self {
            Format::Markdown => &[Named::RegionIndent],
            Format::Json | Format::Jsonc | Format::Toml => &[Named::KeyOrder, Named::CommentPlace],
            Format::Yaml => &[
                Named::KeyOrder,
                Named::CommentPlace,
                Named::Yaml11Value,
                Named::RegionIndent,
            ],
            Format::JavaScript | Format::TypeScript | Format::TypeScriptDeclaration => {
                &[Named::ImportOrder, Named::CommentPlace]
            }
            Format::Jsx | Format::Tsx => {
                &[Named::ImportOrder, Named::CommentPlace, Named::ClassOrder]
            }
        };
        named.iter().copied().collect()
    }
}

/// The file names of each format.
mod names {
    use crate::Format;

    /// The patterns of the file names, the first that matches deciding. A
    /// pattern of two components, such as `.vscode/*.json`, matches the last
    /// two components of a name, and one of one component the last.
    const PATTERNS: &[(&str, Format)] = &[
        // Declarations before the scripts, whose patterns also match them.
        ("*.d.ts", Format::TypeScriptDeclaration),
        ("*.d.mts", Format::TypeScriptDeclaration),
        ("*.d.cts", Format::TypeScriptDeclaration),
        ("*.ts", Format::TypeScript),
        ("*.mts", Format::TypeScript),
        ("*.cts", Format::TypeScript),
        ("*.tsx", Format::Tsx),
        ("*.js", Format::JavaScript),
        ("*.mjs", Format::JavaScript),
        ("*.cjs", Format::JavaScript),
        ("*.jsx", Format::Jsx),
        // The names that tools read as JSON with comments, before `*.json`.
        // sokf-implements: FMT-3_AC-1
        ("*.jsonc", Format::Jsonc),
        ("tsconfig*.json", Format::Jsonc),
        ("jsconfig*.json", Format::Jsonc),
        (".vscode/*.json", Format::Jsonc),
        ("devcontainer.json", Format::Jsonc),
        (".devcontainer.json", Format::Jsonc),
        ("biome.json", Format::Jsonc),
        (".oxfmtrc.json", Format::Jsonc),
        ("deno.json", Format::Jsonc),
        (".eslintrc.json", Format::Jsonc),
        ("*.json", Format::Json),
        ("*.toml", Format::Toml),
        ("Cargo.lock", Format::Toml),
        ("*.yaml", Format::Yaml),
        ("*.yml", Format::Yaml),
        ("*.md", Format::Markdown),
        ("*.markdown", Format::Markdown),
    ];

    // sokf-implements: CMP-2_AC-1
    // sokf-implements: CMP-2_AC-4
    /// The format of the first pattern that matches the name. The table
    /// holds every format's names whichever features are compiled.
    pub(super) fn format(name: &str) -> Option<Format> {
        // A name splits at both separators on every platform, so that it
        // has one format everywhere.
        let components: Vec<&str> = name.split(['/', '\\']).collect();
        PATTERNS
            .iter()
            .find(|(pattern, _)| matches_name(pattern, &components))
            .map(|(_, format)| *format)
    }

    // sokf-implements: CMP-2_AC-2
    /// Whether a pattern matches the last components of a name, one for
    /// each component of the pattern.
    fn matches_name(pattern: &str, components: &[&str]) -> bool {
        let parts: Vec<&str> = pattern.split('/').collect();
        if parts.len() > components.len() {
            return false;
        }
        let last = &components[components.len() - parts.len()..];
        parts
            .iter()
            .zip(last)
            .all(|(part, component)| matches_component(part, component))
    }

    /// Whether a pattern with at most one `*`, which matches any run of
    /// characters, matches one component exactly, case and all.
    fn matches_component(pattern: &str, component: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == component,
            Some((prefix, suffix)) => {
                component.len() >= prefix.len() + suffix.len()
                    && component.starts_with(prefix)
                    && component.ends_with(suffix)
            }
        }
    }
}
