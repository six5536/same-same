//! The presets: the library's fixed settings for each formatter that it
//! knows, oxfmt, Prettier, Biome and dprint, with every option of the
//! formatter's schema set or listed with the reason why it stays unset,
//! every option that sorts turned on, the file endings that the formatter
//! formats, and a sample of each.

use super::sample::{self, Samples};

pub(crate) mod dprint;

// sokf:begin preset
/// A formatter that the library knows, with the arguments and the settings
/// that it runs it with.
#[derive(Debug)]
pub(crate) struct Preset {
    /// The program, as a command line and `node_modules/.bin` name it.
    pub program: &'static str,
    /// The npm package whose `package.json` gives the formatter's version.
    pub package: &'static str,
    /// The configuration files at a project's root that reveal the
    /// formatter. A name that ends with `*` matches each name that starts
    /// with the rest.
    pub config_files: &'static [&'static str],
    /// The arguments, with `{files}`, `{settings}` and `{empty}`, the path
    /// of an empty file for an ignore file.
    pub args: &'static [&'static str],
    /// The name of the settings file.
    pub settings_file: &'static str,
    /// The settings, as JSON; dprint's without its plugins.
    pub settings: &'static str,
    /// Each option of the formatter's schema that the settings leave unset,
    /// as its path of keys, with the reason. A path that ends with `*`
    /// stands for each option at its place that the settings don't set.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the tests of the presets read it")
    )]
    pub unset: &'static [(&'static str, &'static str)],
    /// The sample of each file ending that the formatter formats, which are
    /// all the endings that it serves.
    pub samples: &'static Samples,
}
// sokf:end preset

// sokf-implements: NORM-5_AC-1
// sokf-implements: NORM-5_AC-2
// sokf-implements: NORM-5_AC-3
/// The presets, in the order in which detection looks for them.
pub(crate) const PRESETS: [&Preset; 4] = [&OXFMT, &PRETTIER, &BIOME, &dprint::DPRINT];

impl Preset {
    /// Whether a preset leaves out a file name that its endings list: one of
    /// the formatter's configuration files, which it would read as a nested
    /// configuration; a lock file of a package manager, which oxfmt and
    /// Biome leave as it is; or, for dprint, a name with a character of a
    /// glob, which dprint can read as a pattern that matches nothing.
    pub(crate) fn leaves_out(&self, file_name: &str) -> bool {
        LOCK_FILES.contains(&file_name)
            || (self.is_dprint() && file_name.contains(['*', '?', '[', ']', '{', '}', '\\', '!']))
            || self
                .config_files
                .iter()
                .any(|pattern| matches(pattern, file_name))
    }

    /// Whether the preset is dprint's, whose settings name its plugins.
    pub(crate) fn is_dprint(&self) -> bool {
        self.program == dprint::DPRINT.program
    }
}

/// The lock files of the package managers, which a formatter leaves as they
/// are, or formats although nobody edits them.
const LOCK_FILES: &[&str] = &["package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml"];

/// Whether a file name matches a pattern, a name that can end with `*`.
pub(crate) fn matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == pattern,
    }
}

/// The reasons why a preset leaves an option unset.
const SCHEMA: &str = "the settings file names no schema";
const PROJECT: &str = "the project's own settings, which the preset never reads";
const BY_NAME: &str = "each file formats by its own name";
const NOT_LISTED: &str = "the preset lists no file that it applies to";
const OWN_ORDER: &str = "the formatter's own order, which it sorts by";
const EVERY_FILE: &str = "every file that the runner gives it";
const DEPRECATED: &str = "the deprecated name of an option that the preset sets";
const GENERAL: &str = "the general option of the formatter sets it";
const ONE_RULE: &str = "the preset runs no lint rule but the one that sorts classes";
const LINTER_ONLY: &str = "only the linter reads it";
const OWN_PARSER: &str = "the formatter reads each file as its name says";
const EXPERIMENTAL: &str = "an experimental part, which the preset doesn't rely on";
const NO_VCS: &str = "version control is off";
const WHOLE_FILE: &str = "the runner formats each file whole";
const NO_OPTION: &str = "an object of options that holds none";
const WORDS: &str = "it rewrites the words of a comment, which are a person's to edit";
const PLUGINS: &str = "the project's plugins, which a configured formatter lists and the library resolves; Prettier loads none where nothing names one";

/// The file endings that oxfmt formats, with their samples.
const OXFMT_SAMPLES: Samples = Samples(&[
    ("md", sample::MARKDOWN),
    ("markdown", sample::MARKDOWN),
    ("mdx", sample::MARKDOWN),
    ("json", sample::JSON),
    ("jsonc", sample::JSON),
    ("json5", sample::JSON5),
    ("yaml", sample::YAML),
    ("yml", sample::YAML),
    ("toml", sample::TOML),
    ("js", sample::SCRIPT),
    ("jsx", sample::SCRIPT),
    ("mjs", sample::SCRIPT),
    ("cjs", sample::SCRIPT),
    ("ts", sample::SCRIPT),
    ("tsx", sample::SCRIPT),
    ("mts", sample::SCRIPT),
    ("cts", sample::SCRIPT),
    ("css", sample::CSS),
    ("scss", sample::CSS),
    ("less", sample::CSS),
    ("html", sample::HTML),
    ("htm", sample::HTML),
    ("vue", sample::VUE),
    ("graphql", sample::GRAPHQL),
    ("gql", sample::GRAPHQL),
    ("hbs", sample::HANDLEBARS),
    ("handlebars", sample::HANDLEBARS),
]);

/// The file endings that Prettier formats without a plugin: oxfmt's but
/// TOML.
const PRETTIER_SAMPLES: Samples = Samples(&[
    ("md", sample::MARKDOWN),
    ("markdown", sample::MARKDOWN),
    ("mdx", sample::MARKDOWN),
    ("json", sample::JSON),
    ("jsonc", sample::JSON),
    ("json5", sample::JSON5),
    ("yaml", sample::YAML),
    ("yml", sample::YAML),
    ("js", sample::SCRIPT),
    ("jsx", sample::SCRIPT),
    ("mjs", sample::SCRIPT),
    ("cjs", sample::SCRIPT),
    ("ts", sample::SCRIPT),
    ("tsx", sample::SCRIPT),
    ("mts", sample::SCRIPT),
    ("cts", sample::SCRIPT),
    ("css", sample::CSS),
    ("scss", sample::CSS),
    ("less", sample::CSS),
    ("html", sample::HTML),
    ("htm", sample::HTML),
    ("vue", sample::VUE),
    ("graphql", sample::GRAPHQL),
    ("gql", sample::GRAPHQL),
    ("hbs", sample::HANDLEBARS),
    ("handlebars", sample::HANDLEBARS),
]);

/// The file endings that Biome formats.
const BIOME_SAMPLES: Samples = Samples(&[
    ("md", sample::MARKDOWN),
    ("markdown", sample::MARKDOWN),
    ("json", sample::JSON),
    ("jsonc", sample::JSON),
    ("yaml", sample::YAML),
    ("yml", sample::YAML),
    ("js", sample::SCRIPT),
    ("jsx", sample::SCRIPT),
    ("mjs", sample::SCRIPT),
    ("cjs", sample::SCRIPT),
    ("ts", sample::SCRIPT),
    ("tsx", sample::SCRIPT),
    ("mts", sample::SCRIPT),
    ("cts", sample::SCRIPT),
    ("css", sample::CSS),
    ("scss", sample::CSS),
    ("html", sample::HTML),
    ("htm", sample::HTML),
    ("graphql", sample::GRAPHQL),
    ("gql", sample::GRAPHQL),
]);

// sokf:begin presets
/// oxfmt, with every sorting option on: imports, side-effect imports too and
/// across comments and blank lines, the keys and scripts of a
/// `package.json`, and Tailwind's classes, also in the helpers `clsx`, `cn`,
/// `cva` and `tw`.
const OXFMT: Preset = Preset {
    program: "oxfmt",
    package: "oxfmt",
    config_files: &[".oxfmtrc.json", ".oxfmtrc.jsonc", "oxfmt.config.*"],
    args: &[
        "--write",
        "--config={settings}",
        "--ignore-path={empty}",
        "--disable-nested-config",
        "--no-error-on-unmatched-pattern",
        "{files}",
    ],
    settings_file: ".oxfmtrc.json",
    settings: r#"{"arrowParens": "always", "bracketSameLine": false, "bracketSpacing": true, "embeddedLanguageFormatting": "auto", "endOfLine": "lf", "experimentalOperatorPosition": "end", "htmlWhitespaceSensitivity": "css", "ignorePatterns": [], "insertFinalNewline": true, "jsxSingleQuote": false, "objectWrap": "collapse", "printWidth": 320, "proseWrap": "never", "quoteProps": "as-needed", "semi": true, "singleAttributePerLine": false, "singleQuote": false, "sortImports": {"ignoreCase": true, "newlinesBetween": false, "order": "asc", "partitionByComment": false, "partitionByNewline": false, "sortSideEffects": true}, "sortPackageJson": {"sortScripts": true}, "sortTailwindcss": {"functions": ["clsx", "cn", "cva", "tw"], "preserveDuplicates": false, "preserveWhitespace": false}, "tabWidth": 2, "trailingComma": "all", "useTabs": false, "vueIndentScriptAndStyle": false}"#,
    unset: &[
        ("associations", BY_NAME),
        ("astro", NOT_LISTED),
        ("jsdoc", WORDS),
        ("overrides", BY_NAME),
        ("sortImports.customGroups", OWN_ORDER),
        ("sortImports.groups", OWN_ORDER),
        ("sortImports.internalPattern", OWN_ORDER),
        ("sortTailwindcss.attributes", OWN_ORDER),
        ("sortTailwindcss.config", PROJECT),
        ("sortTailwindcss.stylesheet", PROJECT),
        ("svelte", NOT_LISTED),
    ],
    samples: &OXFMT_SAMPLES,
};

/// Prettier, whose core has no option that sorts, and which loads no plugin:
/// a project's plugins come only from a configured formatter's list or its
/// configuration, which the library writes into the settings' `plugins`.
const PRETTIER: Preset = Preset {
    program: "prettier",
    package: "prettier",
    config_files: &[".prettierrc*", "prettier.config.*"],
    args: &[
        "--write",
        "--config={settings}",
        "--ignore-path={empty}",
        "--no-editorconfig",
        "--ignore-unknown",
        "--log-level=warn",
        "{files}",
    ],
    settings_file: ".prettierrc.json",
    settings: r#"{"arrowParens": "always", "bracketSameLine": false, "bracketSpacing": true, "checkIgnorePragma": false, "embeddedLanguageFormatting": "auto", "endOfLine": "lf", "experimentalOperatorPosition": "end", "experimentalTernaries": false, "htmlWhitespaceSensitivity": "css", "insertPragma": false, "jsxSingleQuote": false, "objectWrap": "collapse", "printWidth": 320, "proseWrap": "never", "quoteProps": "as-needed", "requirePragma": false, "semi": true, "singleAttributePerLine": false, "singleQuote": false, "tabWidth": 2, "trailingComma": "all", "useTabs": false, "vueIndentScriptAndStyle": false}"#,
    unset: &[
        ("cursorOffset", WHOLE_FILE),
        ("filepath", BY_NAME),
        ("parser", BY_NAME),
        ("plugins", PLUGINS),
        ("rangeEnd", WHOLE_FILE),
        ("rangeStart", WHOLE_FILE),
    ],
    samples: &PRETTIER_SAMPLES,
};

/// Biome, run as a check that formats and applies its assist actions, with
/// every action that sorts on but `useSortedPackageJson`, which never ends
/// on a `package.json`, and `useSortedKeys` on a `package.json`, whose fixes
/// run for ever there, and the one lint rule that sorts Tailwind's classes.
const BIOME: Preset = Preset {
    program: "biome",
    package: "@biomejs/biome",
    config_files: &["biome.json", "biome.jsonc", ".biome.json", ".biome.jsonc"],
    args: &[
        "check",
        "--write",
        "--config-path={settings}",
        "--vcs-enabled=false",
        "--files-ignore-unknown=true",
        "--no-errors-on-unmatched",
        "--colors=off",
        "{files}",
    ],
    settings_file: "biome.json",
    settings: r#"{"root": true, "vcs": {"enabled": false, "useIgnoreFile": false}, "files": {"ignoreUnknown": true, "maxSize": 104857600}, "formatter": {"enabled": true, "formatWithErrors": false, "useEditorconfig": false, "indentStyle": "space", "indentWidth": 2, "lineWidth": 320, "lineEnding": "lf", "trailingNewline": true, "attributePosition": "auto", "bracketSameLine": false, "bracketSpacing": true, "delimiterSpacing": false, "expand": "never"}, "javascript": {"formatter": {"quoteStyle": "double", "jsxQuoteStyle": "double", "quoteProperties": "asNeeded", "trailingCommas": "all", "semicolons": "always", "arrowParentheses": "always", "operatorLinebreak": "after"}}, "json": {"parser": {"allowComments": true, "allowTrailingCommas": true}, "formatter": {"trailingCommas": "none"}}, "css": {"formatter": {"quoteStyle": "double"}}, "graphql": {"formatter": {"quoteStyle": "double"}}, "html": {"formatter": {"enabled": true, "indentScriptAndStyle": false, "selfCloseVoidElements": "never", "whitespaceSensitivity": "css"}}, "markdown": {"analyzeEmbeds": true, "parser": {"frontmatter": true, "gfm": true, "cjkFriendlyEmphasis": false}, "formatter": {"enabled": true, "formatEmbeds": true, "proseWrap": "never"}}, "yaml": {"formatter": {"enabled": true, "quoteStyle": "double"}}, "linter": {"enabled": true, "rules": {"preset": "none", "nursery": {"useTailwindSortedClasses": {"level": "on", "fix": "safe"}}}}, "assist": {"enabled": true, "actions": {"preset": "none", "source": {"noDuplicateClasses": "on", "organizeImports": {"level": "on", "options": {"sortBareImports": true, "identifierOrder": "natural"}}, "useGraphqlSortedArguments": "on", "useGraphqlSortedDefinitions": "on", "useGraphqlSortedVariables": "on", "useSortedAttributes": {"level": "on", "options": {"sortOrder": "natural"}}, "useSortedEnumMembers": "on", "useSortedInterfaceMembers": {"level": "on", "options": {"partitionByNewLine": false}}, "useSortedKeys": {"level": "on", "options": {"groupByNesting": false, "sortOrder": "natural"}}, "useSortedPackageJson": "off", "useSortedProperties": "on", "useSortedSelectionSet": "on", "useSortedTypeFields": "on"}}}, "overrides": [{"includes": ["**/package.json"], "assist": {"actions": {"source": {"useSortedKeys": "off"}}}}]}"#,
    unset: &[
        ("$schema", SCHEMA),
        ("assist.actions.recommended", DEPRECATED),
        (
            "assist.actions.source.organizeImports.options.groups",
            OWN_ORDER,
        ),
        ("assist.actions.source.preset", GENERAL),
        ("assist.actions.source.recommended", DEPRECATED),
        (
            "assist.actions.source.useSortedAttributes.options.sortFirst",
            OWN_ORDER,
        ),
        ("assist.includes", EVERY_FILE),
        ("css.assist", GENERAL),
        ("css.formatter.delimiterSpacing", GENERAL),
        ("css.formatter.enabled", GENERAL),
        ("css.formatter.indentStyle", GENERAL),
        ("css.formatter.indentWidth", GENERAL),
        ("css.formatter.lineEnding", GENERAL),
        ("css.formatter.lineWidth", GENERAL),
        ("css.formatter.trailingNewline", GENERAL),
        ("css.globals", LINTER_ONLY),
        ("css.linter", GENERAL),
        ("css.parser", OWN_PARSER),
        ("extends", PROJECT),
        ("files.experimentalScannerIgnores", EVERY_FILE),
        ("files.includes", EVERY_FILE),
        ("formatter.includes", EVERY_FILE),
        ("graphql.assist", GENERAL),
        ("graphql.formatter.bracketSpacing", GENERAL),
        ("graphql.formatter.enabled", GENERAL),
        ("graphql.formatter.indentStyle", GENERAL),
        ("graphql.formatter.indentWidth", GENERAL),
        ("graphql.formatter.lineEnding", GENERAL),
        ("graphql.formatter.lineWidth", GENERAL),
        ("graphql.formatter.trailingNewline", GENERAL),
        ("graphql.linter", GENERAL),
        ("grit", NOT_LISTED),
        ("html.assist", GENERAL),
        ("html.experimentalFullSupportEnabled", EXPERIMENTAL),
        ("html.formatter.attributePosition", GENERAL),
        ("html.formatter.bracketSameLine", GENERAL),
        ("html.formatter.indentStyle", GENERAL),
        ("html.formatter.indentWidth", GENERAL),
        ("html.formatter.lineEnding", GENERAL),
        ("html.formatter.lineWidth", GENERAL),
        ("html.formatter.trailingNewline", GENERAL),
        ("html.linter", GENERAL),
        ("html.parser", OWN_PARSER),
        ("javascript.assist", GENERAL),
        (
            "javascript.experimentalEmbeddedSnippetsEnabled",
            EXPERIMENTAL,
        ),
        ("javascript.formatter.attributePosition", GENERAL),
        ("javascript.formatter.bracketSameLine", GENERAL),
        ("javascript.formatter.bracketSpacing", GENERAL),
        ("javascript.formatter.delimiterSpacing", GENERAL),
        ("javascript.formatter.enabled", GENERAL),
        ("javascript.formatter.expand", GENERAL),
        ("javascript.formatter.indentStyle", GENERAL),
        ("javascript.formatter.indentWidth", GENERAL),
        ("javascript.formatter.lineEnding", GENERAL),
        ("javascript.formatter.lineWidth", GENERAL),
        ("javascript.formatter.trailingNewline", GENERAL),
        ("javascript.globals", LINTER_ONLY),
        ("javascript.jsxRuntime", LINTER_ONLY),
        ("javascript.linter", GENERAL),
        ("javascript.parser", OWN_PARSER),
        ("javascript.resolver", LINTER_ONLY),
        ("json.assist", GENERAL),
        ("json.formatter.bracketSpacing", GENERAL),
        ("json.formatter.delimiterSpacing", GENERAL),
        ("json.formatter.enabled", GENERAL),
        ("json.formatter.expand", GENERAL),
        ("json.formatter.indentStyle", GENERAL),
        ("json.formatter.indentWidth", GENERAL),
        ("json.formatter.lineEnding", GENERAL),
        ("json.formatter.lineWidth", GENERAL),
        ("json.formatter.trailingNewline", GENERAL),
        ("json.linter", GENERAL),
        ("linter.domains", ONE_RULE),
        ("linter.includes", EVERY_FILE),
        ("linter.rules.a11y", ONE_RULE),
        ("linter.rules.complexity", ONE_RULE),
        ("linter.rules.correctness", ONE_RULE),
        ("linter.rules.performance", ONE_RULE),
        ("linter.rules.recommended", ONE_RULE),
        ("linter.rules.security", ONE_RULE),
        ("linter.rules.style", ONE_RULE),
        ("linter.rules.suspicious", ONE_RULE),
        ("markdown.formatter.indentStyle", GENERAL),
        ("markdown.formatter.indentWidth", GENERAL),
        ("markdown.formatter.lineEnding", GENERAL),
        ("markdown.formatter.lineWidth", GENERAL),
        ("markdown.formatter.trailingNewline", GENERAL),
        ("markdown.linter", GENERAL),
        ("plugins", PROJECT),
        ("tailwind", OWN_ORDER),
        ("vcs.clientKind", NO_VCS),
        ("vcs.defaultBranch", NO_VCS),
        ("vcs.root", NO_VCS),
        ("yaml.formatter.bracketSpacing", GENERAL),
        ("yaml.formatter.indentWidth", GENERAL),
        ("yaml.formatter.lineEnding", GENERAL),
        ("yaml.formatter.lineWidth", GENERAL),
        ("yaml.formatter.trailingNewline", GENERAL),
        ("yaml.linter", GENERAL),
        ("linter.rules.nursery.*", ONE_RULE),
        (
            "linter.rules.nursery.useTailwindSortedClasses.options",
            NO_OPTION,
        ),
    ],
    samples: &BIOME_SAMPLES,
};
// sokf:end presets

#[cfg(test)]
mod tests;
