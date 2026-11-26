//! The reader of JavaScript, JSX, TypeScript, TSX and declarations, through
//! oxc.
//!
//! The reader parses a text, serialises its tree to oxc's `ESTree` JSON, which
//! names every field of every node, reads the JSON back, sets aside the
//! layout and the spelling that the rules list, and writes the tree into the
//! stream, with its imports and classes as groups and its comments anchored.

mod json;
mod layout;
mod write;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    CommentKind as OxcCommentKind, Declaration, Statement, TSModuleBlock,
    TSNamespaceDeclarationBody, WithClauseKeyword,
};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::{GetSpan, SourceType};

use crate::{
    Format, Rules,
    formats::script::write::{Comment, CommentKind},
    reader::{FenceFormats, ParseFailure, Reader},
    stream::Stream,
};

/// The version of the rules of each script format.
const VERSION: u16 = 3;

/// The reader of one script format, by a name of the format, whose source
/// type it reads.
struct Script {
    format: Format,
    name: &'static str,
}

static JAVASCRIPT: Script = Script {
    format: Format::JavaScript,
    name: "a.js",
};
static JSX: Script = Script {
    format: Format::Jsx,
    name: "a.jsx",
};
static TYPESCRIPT: Script = Script {
    format: Format::TypeScript,
    name: "a.ts",
};
static TSX: Script = Script {
    format: Format::Tsx,
    name: "a.tsx",
};
static DECLARATION: Script = Script {
    format: Format::TypeScriptDeclaration,
    name: "a.d.ts",
};

/// The reader of the format.
pub(crate) fn reader(format: Format) -> Option<&'static dyn Reader> {
    match format {
        Format::JavaScript => Some(&JAVASCRIPT),
        Format::Jsx => Some(&JSX),
        Format::TypeScript => Some(&TYPESCRIPT),
        Format::Tsx => Some(&TSX),
        Format::TypeScriptDeclaration => Some(&DECLARATION),
        _ => None,
    }
}

impl Reader for Script {
    fn rules(&self, _fences: FenceFormats) -> Rules {
        Rules::new(self.format, VERSION)
    }

    // sokf-implements: FMT-6_AC-2
    // sokf-implements: FMT-6_AC-3
    // sokf-implements: FMT-6_AC-4
    // sokf-implements: FMT-6_AC-5
    // sokf-implements: FMT-6_AC-6
    // sokf-implements: FMT-6_AC-7
    // sokf-implements: FMT-6_AC-8
    // sokf-implements: FMT-6_AC-17
    /// The stream of a text. A fragment reads as a whole text.
    fn read(
        &self,
        text: &str,
        _fragment: bool,
        _fences: FenceFormats,
    ) -> Result<Stream, ParseFailure> {
        // The parser recurses into the text's nesting with no limit of its
        // own, so a text that nests deeper than the reader reads doesn't
        // reach it, and the reading runs on a thread whose stack holds far
        // more than that. A panic of the parser gives a failure, not a panic
        // of the caller, though the panic hook still reports it.
        if let Some(at) = too_deep(text) {
            return Err(failure(
                text,
                at,
                format!("the text nests deeper than {MAX_NESTING} levels"),
            ));
        }
        std::thread::scope(|scope| {
            let reading = std::thread::Builder::new()
                .name("same-same-script".to_owned())
                .stack_size(STACK)
                .spawn_scoped(scope, || self.read_here(text));
            match reading {
                Ok(reading) => reading
                    .join()
                    .unwrap_or_else(|_| Err(failure(text, 0, "the parser failed".to_owned()))),
                Err(error) => Err(failure(text, 0, format!("no thread to read on: {error}"))),
            }
        })
    }
}

/// How deep a text may nest brackets, or chain the operators `!`, `~`, `+`
/// and `-`, before the parser reads it.
const MAX_NESTING: usize = 10_000;

/// The place where a text nests brackets, or chains prefix operators, deeper
/// than [`MAX_NESTING`], counted over the whole text, strings and comments
/// among it, so that a text that the reader refuses here is one that it
/// couldn't read anyway.
fn too_deep(text: &str) -> Option<usize> {
    let (mut depth, mut chain) = (0_usize, 0_usize);
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        match byte {
            b'!' | b'~' | b'+' | b'-' => chain += 1,
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => chain = 0,
        }
        if depth > MAX_NESTING || chain > MAX_NESTING {
            return Some(at);
        }
    }
    None
}

/// The stack of the thread that reads a script: 256 MiB, which the system
/// reserves and fills only as deep as the reading goes.
const STACK: usize = 256 << 20;

impl Script {
    /// The stream of a text, read on the calling thread.
    fn read_here(&self, text: &str) -> Result<Stream, ParseFailure> {
        let allocator = Allocator::default();
        // The tree keeps its parentheses, which the rules then read as
        // layout but for those of a cast of JSDoc, and a regular
        // expression's pattern compares as its text.
        let options = ParseOptions {
            preserve_parens: true,
            ..ParseOptions::default()
        };
        let parsed = Parser::new(&allocator, text, source_type(self.name))
            .with_options(options)
            .parse();
        if let Some(error) = parsed.diagnostics.errors().next() {
            let at = error
                .labels
                .first()
                .map_or(0, |label| label.offset() as usize);
            return Err(failure(text, at, error.message.to_string()));
        }
        if parsed.fatal_error {
            return Err(failure(text, 0, "the parser stopped".to_owned()));
        }
        // sokf-implements: FMT-6_AC-22
        // The lexer skips between tokens the irregular whitespace of ESLint's
        // list, which holds U+0085 and U+200B, characters that ECMAScript
        // doesn't read as white space.
        if let Some(at) = parsed.irregular_whitespaces.iter().find_map(|span| {
            let start = span.start as usize;
            text.get(start..span.end as usize)
                .and_then(|run| run.char_indices().find(|&(_, c)| !is_space(c)))
                .map(|(offset, _)| start + offset)
        }) {
            return Err(failure(
                text,
                at,
                "a character that ECMAScript doesn't read as white space stands between tokens"
                    .to_owned(),
            ));
        }
        let program = &parsed.program;
        let mut keywords = Vec::new();
        attribute_keywords(&program.body, &mut keywords);
        // The tree with its TypeScript fields and without ranges, whose
        // values the serialisation writes as ECMAScript does, such as each
        // number as the string of its value, and whose `sourceType` holds
        // the module kind that the parser resolved.
        let json = program.to_estree_json(true, false);
        let Some(mut tree) = json::parse(&json) else {
            return Err(failure(
                text,
                0,
                "the tree nests too deep to read, or doesn't read as JSON".to_owned(),
            ));
        };
        let comments: Vec<Comment> = program
            .comments
            .iter()
            .map(|comment| {
                let content = comment.content_span();
                Comment {
                    span: comment.span.start as usize..comment.span.end as usize,
                    content: content.start as usize..content.end as usize,
                    kind: match comment.kind {
                        OxcCommentKind::Line => CommentKind::Line,
                        OxcCommentKind::HtmlOpen => CommentKind::HtmlOpen,
                        OxcCommentKind::HtmlClose => CommentKind::HtmlClose,
                        OxcCommentKind::SingleLineBlock | OxcCommentKind::MultiLineBlock => {
                            CommentKind::Block
                        }
                    },
                }
            })
            .collect();
        layout::apply(&mut tree, &casts(text, &comments));
        Ok(write::stream(&tree, text, &keywords, &comments))
    }
}

// sokf-implements: FMT-6_AC-1
/// The source type of a name, as oxc reads it, whose module kind oxc
/// resolves from the text where the name doesn't say it.
fn source_type(name: &str) -> SourceType {
    SourceType::from_path(name).unwrap_or_default()
}

/// Adds the keyword of the attributes of each import and export, `with` or
/// `assert`, by the start of its declaration, which the serialisation
/// leaves out, in the statements and in the blocks of modules.
fn attribute_keywords(statements: &[Statement<'_>], keywords: &mut Vec<(usize, &'static str)>) {
    for statement in statements {
        let clause = match statement {
            Statement::ImportDeclaration(declaration) => declaration.with_clause.as_deref(),
            Statement::ExportAllDeclaration(declaration) => declaration.with_clause.as_deref(),
            Statement::ExportFromDeclaration(declaration) => declaration.with_clause.as_deref(),
            Statement::ExportDeclaration(export) => {
                declaration_bodies(&export.declaration, keywords);
                None
            }
            Statement::TSExternalModuleDeclaration(declaration) => {
                if let Some(body) = &declaration.body {
                    module_block(body, keywords);
                }
                None
            }
            Statement::TSNamespaceDeclaration(declaration) => {
                namespace_body(&declaration.body, keywords);
                None
            }
            Statement::TSGlobalDeclaration(declaration) => {
                module_block(&declaration.body, keywords);
                None
            }
            _ => None,
        };
        if let Some(clause) = clause {
            let keyword = match clause.keyword {
                WithClauseKeyword::With => "with",
                WithClauseKeyword::Assert => "assert",
            };
            keywords.push((statement.span().start as usize, keyword));
        }
    }
}

/// Adds the keywords of the blocks of an exported module.
fn declaration_bodies(declaration: &Declaration<'_>, keywords: &mut Vec<(usize, &'static str)>) {
    match declaration {
        Declaration::TSExternalModuleDeclaration(declaration) => {
            if let Some(body) = &declaration.body {
                module_block(body, keywords);
            }
        }
        Declaration::TSNamespaceDeclaration(declaration) => {
            namespace_body(&declaration.body, keywords);
        }
        Declaration::TSGlobalDeclaration(declaration) => module_block(&declaration.body, keywords),
        _ => {}
    }
}

fn module_block(block: &TSModuleBlock<'_>, keywords: &mut Vec<(usize, &'static str)>) {
    attribute_keywords(&block.body, keywords);
}

fn namespace_body(
    body: &TSNamespaceDeclarationBody<'_>,
    keywords: &mut Vec<(usize, &'static str)>,
) {
    match body {
        TSNamespaceDeclarationBody::TSModuleBlock(block) => module_block(block, keywords),
        TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => {
            namespace_body(&inner.body, keywords);
        }
    }
}

/// Whether a character is white space or a line terminator of ECMAScript:
/// a tab, a vertical tab, a form feed, U+FEFF, a space of Unicode's
/// category Zs, a line feed, a carriage return, a line separator or a
/// paragraph separator. Unicode's `White_Space`, which Rust reads, holds
/// U+0085 too and not U+FEFF.
fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// The start of each parenthesis that a cast of `JSDoc`, a comment `/** … */`
/// that holds `@type` or `@satisfies`, stands before, past whitespace and
/// other comments.
fn casts(text: &str, comments: &[Comment]) -> Vec<usize> {
    let mut casts = Vec::new();
    for comment in comments {
        let content = &text[comment.content.clone()];
        let cast = comment.kind == CommentKind::Block
            && content.starts_with('*')
            && (content.contains("@type") || content.contains("@satisfies"));
        if !cast {
            continue;
        }
        let mut at = comment.span.end;
        loop {
            let rest = &text[at..];
            let skipped = rest.len() - rest.trim_start_matches(is_space).len();
            at += skipped;
            match comments.iter().find(|other| other.span.start == at) {
                Some(other) => at = other.span.end,
                None => break,
            }
        }
        if text[at..].starts_with('(') {
            casts.push(at);
        }
    }
    casts
}

/// Why a text doesn't parse, at a byte of the text.
fn failure(text: &str, at: usize, message: String) -> ParseFailure {
    let before = &text.as_bytes()[..at.min(text.len())];
    let lines = before.split(|byte| *byte == b'\n').count() - 1;
    ParseFailure {
        line: u32::try_from(lines + 1).unwrap_or(u32::MAX),
        message,
    }
}

#[cfg(test)]
mod tests;
