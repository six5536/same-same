//! dprint's preset: its global settings, and the settings of each plugin
//! that the library knows, which it passes only where the project's
//! configuration loads the plugin.

use super::{
    BY_NAME, DEPRECATED, GENERAL, PROJECT, Preset, SCHEMA,
    sample::{self, Samples},
};

/// A plugin of dprint that the library knows.
#[derive(Debug)]
pub(crate) struct Plugin {
    /// The plugin's names in a URL or an npm package, such as `typescript`
    /// in `https://plugins.dprint.dev/typescript-0.101.0.wasm`.
    pub names: &'static [&'static str],
    /// The key of its settings in dprint's configuration.
    pub key: &'static str,
    /// Its settings, as JSON.
    pub settings: &'static str,
    /// Each of its options that the settings leave unset, with the reason;
    /// an option that refines a general one that the settings set, such as
    /// `arguments.preferSingleLine`, counts as set.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the tests of the presets read it")
    )]
    pub unset: &'static [(&'static str, &'static str)],
    /// The file endings that it formats, with their samples.
    pub samples: &'static Samples,
}

/// The reason why a preset leaves a directive of a text unset.
const DIRECTIVE: &str = "the formatter's own directive, which a text holds on both sides alike";

// sokf:begin dprint
/// dprint, with the settings of each plugin that the library knows.
pub(super) const DPRINT: Preset = Preset {
    program: "dprint",
    package: "dprint",
    config_files: &[
        "dprint.json",
        ".dprint.json",
        "dprint.jsonc",
        ".dprint.jsonc",
    ],
    args: &[
        "fmt",
        "--config={settings}",
        "--allow-no-files",
        "--incremental=false",
        "--no-gitignore",
        "--log-level=warn",
        "{files}",
    ],
    settings_file: "dprint.json",
    settings: r#"{"lineWidth": 320, "indentWidth": 2, "useTabs": false, "newLineKind": "lf", "incremental": false}"#,
    unset: &[
        ("$schema", SCHEMA),
        ("excludes", EVERY_FILE),
        ("extends", PROJECT),
        ("includes", EVERY_FILE),
        ("inherit", PROJECT),
        ("plugins", PLUGINS_OF_PROJECT),
        ("shebangs", BY_NAME),
    ],
    samples: &ALL_SAMPLES,
};

/// The reason why dprint's preset names no plugins of its own.
const PLUGINS_OF_PROJECT: &str = "the plugins that the project loads and the preset knows";
/// The reason why dprint's preset gives no files.
const EVERY_FILE: &str = "every file that the runner gives it";

/// The plugins that the library knows: their settings sort imports, exports
/// and class names in TypeScript, keys, arrays and inline tables in TOML
/// with Cargo's conventions, and CSS declarations alphabetically.
pub(crate) const PLUGINS: [Plugin; 6] = [
    Plugin {
        names: &["typescript"],
        key: "typescript",
        settings: r#"{"semicolons": "always", "quoteStyle": "alwaysDouble", "quoteProps": "asNeeded", "useBraces": "always", "bracePosition": "sameLine", "blockPadding": "remove", "maxBlankLines": 0, "singleBodyPosition": "sameLine", "nextControlFlowPosition": "sameLine", "trailingCommas": "never", "operatorPosition": "nextLine", "preferHanging": false, "preferSingleLine": true, "deno": false, "arrowFunction.useParentheses": "force", "arguments.linePerArgument": false, "arrayExpression.linePerElement": false, "binaryExpression.linePerExpression": false, "conditionalExpression.linePerExpression": false, "conditionalType.linePerExpression": false, "conditionalExpression.indentBranchContent": false, "conditionalExpression.useNestedIndentation": false, "conditionalType.useNestedIndentation": false, "jsx.bracketPosition": "nextLine", "jsxOpeningElement.bracketPosition": "nextLine", "jsxSelfClosingElement.bracketPosition": "nextLine", "decorators.position": "sameLine", "jsx.forceNewLinesSurroundingContent": false, "jsx.quoteStyle": "preferDouble", "jsx.multiLineParens": "never", "jsx.sortClassNames": "tailwind", "memberExpression.linePerExpression": false, "parameters.linePerParameter": false, "typeLiteral.separatorKind": "semicolon", "taggedTemplate.formatEmbedded": true, "taggedTemplate.reportEmbeddedErrors": false, "memberSpacing": "newLine", "spaceAround": false, "spaceAfterControlFlowKeyword": true, "spaceSurroundingProperties": true, "spaceBetweenObjectClosingBraces": true, "binaryExpression.spaceSurroundingBitwiseAndArithmeticOperator": true, "catchClause.spaceAfterCatchKeyword": true, "commentLine.forceSpaceAfterSlashes": true, "constructor.spaceBeforeParentheses": false, "constructorType.spaceAfterNewKeyword": false, "constructSignature.spaceAfterNewKeyword": false, "doWhileStatement.spaceAfterWhileKeyword": true, "exportDeclaration.spaceSurroundingNamedExports": true, "forInStatement.spaceAfterForKeyword": true, "forOfStatement.spaceAfterForKeyword": true, "forStatement.spaceAfterForKeyword": true, "forStatement.spaceAfterSemicolons": true, "functionDeclaration.spaceBeforeParentheses": false, "functionExpression.spaceBeforeParentheses": false, "functionExpression.spaceAfterFunctionKeyword": false, "functionExpression.flatIife": false, "getAccessor.spaceBeforeParentheses": false, "ifStatement.spaceAfterIfKeyword": true, "importDeclaration.spaceSurroundingNamedImports": true, "jsxSelfClosingElement.spaceBeforeSlash": true, "jsxExpressionContainer.spaceSurroundingExpression": false, "jsxExpressionContainer.spaceSurroundingObjectLiteral": false, "jsxExpressionContainer.spaceSurroundingArrayLiteral": false, "method.spaceBeforeParentheses": false, "setAccessor.spaceBeforeParentheses": false, "switchStatement.spaceAfterSwitchKeyword": true, "taggedTemplate.spaceBeforeLiteral": false, "typeAnnotation.spaceBeforeColon": false, "typeAssertion.spaceBeforeExpression": true, "whileStatement.spaceAfterWhileKeyword": true, "withStatement.spaceAfterWithKeyword": true, "module.sortImportDeclarations": "caseInsensitive", "module.blankLinesAfterImports": 1, "module.sortExportDeclarations": "caseInsensitive", "module.importGroups": [], "module.typeImports": "separate", "module.importGroupsNewlinesBetween": "never", "exportDeclaration.sortNamedExports": "caseInsensitive", "exportDeclaration.sortTypeOnlyExports": "inline", "importDeclaration.sortNamedImports": "caseInsensitive", "importDeclaration.sortTypeOnlyImports": "inline", "exportDeclaration.forceSingleLine": false, "importDeclaration.forceSingleLine": false, "exportDeclaration.forceMultiLine": "never", "importDeclaration.forceMultiLine": "never"}"#,
        unset: &[
            ("lineWidth", GENERAL),
            ("indentWidth", GENERAL),
            ("useTabs", GENERAL),
            ("newLineKind", GENERAL),
            ("ignoreFileCommentText", DIRECTIVE),
            ("ignoreNodeCommentText", DIRECTIVE),
            ("taggedTemplate.embeddedLanguages", BY_NAME),
            ("typeLiteral.separatorKind.multiLine", GENERAL),
            ("typeLiteral.separatorKind.singleLine", GENERAL),
        ],
        samples: &Samples(&[
            ("js", sample::SCRIPT),
            ("jsx", sample::SCRIPT),
            ("mjs", sample::SCRIPT),
            ("cjs", sample::SCRIPT),
            ("ts", sample::SCRIPT),
            ("tsx", sample::SCRIPT),
            ("mts", sample::SCRIPT),
            ("cts", sample::SCRIPT),
        ]),
    },
    Plugin {
        names: &["json"],
        key: "json",
        settings: r#"{"eofNewLine": "always", "commentLine.forceSpaceAfterSlashes": true, "preferSingleLine": true, "spaceSurroundingProperties": true, "packageJson.applyConventions": true, "trailingCommas": "never", "deno": false}"#,
        unset: &[
            ("lineWidth", GENERAL),
            ("indentWidth", GENERAL),
            ("useTabs", GENERAL),
            ("newLineKind", GENERAL),
            ("ignoreNodeCommentText", DIRECTIVE),
            ("jsonTrailingCommaFiles", GENERAL),
        ],
        samples: &Samples(&[("json", sample::JSON), ("jsonc", sample::JSON)]),
    },
    Plugin {
        names: &["markdown"],
        key: "markdown",
        settings: r#"{"textWrap": "never", "wrapUnspacedScripts": false, "wrapCodeSpans": false, "emphasisKind": "underscores", "strongKind": "asterisks", "hardBreakKind": "backslash", "maxBlankLines": 1, "heading.kind": "atx", "heading.blankLinesAbove": 1, "list.unorderedMarker": "dashes", "list.indentKind": "commonMark", "codeBlock.skipFormat": false, "codeBlock.raiseSyntaxErrors": false, "codeBlock.preserveIndentation": false, "codeBlock.preserveBlankLines": false, "codeBlock.useTabs": false, "codeBlock.indentWidth": 2, "html.skipFormat": false, "html.useTabs": false, "html.indentWidth": 2, "html.selfClosingSpace": true, "html.preferSingleLine": true, "table.skipFormat": false, "table.cellPadding": "space", "table.minColumnWidth": 1, "deno": false}"#,
        unset: &[
            ("lineWidth", GENERAL),
            ("newLineKind", GENERAL),
            ("headingKind", DEPRECATED),
            ("ignoreDirective", DIRECTIVE),
            ("ignoreEndDirective", DIRECTIVE),
            ("ignoreFileDirective", DIRECTIVE),
            ("ignoreStartDirective", DIRECTIVE),
            ("listIndentKind", DEPRECATED),
            ("tags", BY_NAME),
            ("unorderedListKind", DEPRECATED),
        ],
        samples: &Samples(&[("md", sample::MARKDOWN), ("markdown", sample::MARKDOWN)]),
    },
    Plugin {
        names: &["toml"],
        key: "toml",
        settings: r#"{"quoteStyle": "preferDouble", "indentTables": "never", "indentEntries": "never", "trailingCommas": "never", "spaceSurroundingEquals": true, "sortKeys": true, "sortArrays": true, "sortInlineTables": true, "preferSingleLine": true, "array.spaceSurroundingBrackets": false, "inlineTable.spaceSurroundingBraces": true, "comment.forceLeadingSpace": true, "cargo.applyConventions": true}"#,
        unset: &[
            ("lineWidth", GENERAL),
            ("indentWidth", GENERAL),
            ("useTabs", GENERAL),
            ("newLineKind", GENERAL),
        ],
        samples: &Samples(&[("toml", sample::TOML)]),
    },
    Plugin {
        names: &["pretty_yaml", "yaml"],
        key: "yaml",
        settings: r#"{"quotes": "preferDouble", "trailingComma": true, "formatComments": false, "indentBlockSequenceInMap": true, "braceSpacing": true, "bracketSpacing": false, "dashSpacing": "oneSpace", "preferSingleLine": true, "trimTrailingWhitespaces": true, "trimTrailingZero": false, "proseWrap": "always"}"#,
        unset: &[
            ("printWidth", GENERAL),
            ("indentWidth", GENERAL),
            ("lineBreak", GENERAL),
            ("ignoreCommentDirective", DIRECTIVE),
        ],
        samples: &Samples(&[("yaml", sample::YAML), ("yml", sample::YAML)]),
    },
    Plugin {
        names: &["malva"],
        key: "malva",
        settings: r#"{"hexCase": "lower", "hexColorLength": "short", "quotes": "alwaysDouble", "attrSelector.quotes": "alwaysDouble", "operatorLinebreak": "after", "blockSelectorLinebreak": "consistent", "omitNumberLeadingZero": false, "trailingComma": false, "formatComments": false, "alignComments": true, "linebreakInPseudoParens": false, "declarationOrder": "alphabetical", "declarationOrderGroupBy": "nonDeclaration", "singleLineBlockThreshold": null, "keyframeSelectorNotation": "percentage", "attrValueQuotes": "always", "preferSingleLine": true, "singleLineTopLevelDeclarations": false, "fontFamilyNames": "consistent", "nthPlusSpacing": false}"#,
        unset: &[
            ("printWidth", GENERAL),
            ("useTabs", GENERAL),
            ("indentWidth", GENERAL),
            ("lineBreak", GENERAL),
            ("ignoreCommentDirective", DIRECTIVE),
            ("ignoreFileCommentDirective", DIRECTIVE),
            ("selectorOverrideCommentDirective", DIRECTIVE),
        ],
        samples: &Samples(&[
            ("css", sample::CSS),
            ("scss", sample::CSS),
            ("sass", sample::SASS),
            ("less", sample::CSS),
        ]),
    },
];
// sokf:end dprint

/// The samples of every plugin that the library knows.
const ALL_SAMPLES: Samples = Samples(&[
    ("js", sample::SCRIPT),
    ("jsx", sample::SCRIPT),
    ("mjs", sample::SCRIPT),
    ("cjs", sample::SCRIPT),
    ("ts", sample::SCRIPT),
    ("tsx", sample::SCRIPT),
    ("mts", sample::SCRIPT),
    ("cts", sample::SCRIPT),
    ("json", sample::JSON),
    ("jsonc", sample::JSON),
    ("md", sample::MARKDOWN),
    ("markdown", sample::MARKDOWN),
    ("toml", sample::TOML),
    ("yaml", sample::YAML),
    ("yml", sample::YAML),
    ("css", sample::CSS),
    ("scss", sample::CSS),
    ("sass", sample::SASS),
    ("less", sample::CSS),
]);

impl Plugin {
    /// The plugin that the library knows of a plugin of a project's
    /// configuration, by its URL, its npm package or its path, or none.
    pub(crate) fn of(plugin: &str) -> Option<&'static Plugin> {
        let mut components = plugin.rsplit(['/', '\\', ':']);
        let mut last = components.next().unwrap_or(plugin);
        // An npm package holds its plugin as `plugin.wasm`, named by its
        // folder, such as `@dprint/typescript/plugin.wasm`.
        if last == "plugin.wasm" {
            last = components.next().unwrap_or(last);
        }
        let last = last.strip_prefix("dprint-plugin-").unwrap_or(last);
        let name = last.split(['@', '-', '.']).next().unwrap_or(last);
        PLUGINS.iter().find(|known| known.names.contains(&name))
    }
}

/// The plugins of a project's configuration that the library knows, each
/// as the configuration names it, the first of each kind.
pub(crate) fn known(plugins: &[String]) -> Vec<(String, &'static Plugin)> {
    let mut known: Vec<(String, &'static Plugin)> = Vec::new();
    for plugin in plugins {
        if let Some(of) = Plugin::of(plugin)
            && !known.iter().any(|(_, seen)| seen.key == of.key)
        {
            known.push((plugin.clone(), of));
        }
    }
    known
}
