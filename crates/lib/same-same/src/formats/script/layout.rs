//! The rules that set the layout and the spelling of a script aside, applied
//! to its serialised tree before the stream is written.

use crate::formats::script::json::{Object, Text, Value};

/// The nodes whose `key` reads as the string of its value where it isn't
/// computed.
const KEYED: &[&str] = &[
    "Property",
    "PropertyDefinition",
    "MethodDefinition",
    "AccessorProperty",
    "TSAbstractPropertyDefinition",
    "TSAbstractMethodDefinition",
    "TSAbstractAccessorProperty",
    "TSPropertySignature",
    "TSMethodSignature",
    "ImportAttribute",
];

/// The statements that declare nothing, which a block of one of them as the
/// body of `if`, `else`, a loop or `do` reads as.
const DECLARE_NOTHING: &[&str] = &[
    "ExpressionStatement",
    "ReturnStatement",
    "ThrowStatement",
    "BreakStatement",
    "ContinueStatement",
    "DebuggerStatement",
    "IfStatement",
    "ForStatement",
    "ForInStatement",
    "ForOfStatement",
    "WhileStatement",
    "DoWhileStatement",
    "TryStatement",
    "SwitchStatement",
    "WithStatement",
    "BlockStatement",
];

/// The type of the canonical key that a key reads as.
pub(super) const KEY: &str = "Key";

/// The ECMAScript string of an infinite number, as the serialisation writes
/// it, which is no key's string: `Infinity` is.
const INFINITE: &str = "1e+400";

/// Applies the rules to a tree, its innermost nodes first. `casts` holds
/// the start of each parenthesis that a cast of `JSDoc` stands right before,
/// whose parentheses the tree keeps.
pub(super) fn apply(value: &mut Value, casts: &[usize]) {
    match value {
        Value::Array(items) => {
            // sokf-implements: FMT-6_AC-10
            items.retain(|item| item.kind() != Some("EmptyStatement"));
            for item in items {
                apply(item, casts);
            }
        }
        Value::Object(object) => {
            for (_, field) in &mut object.fields {
                apply(field, casts);
            }
            node(object);
            parentheses(value, casts);
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Str(_) => {}
    }
}

// sokf-implements: FMT-6_AC-8
/// Reads parentheses as the expression or the type that they hold, but for
/// those of a cast of `JSDoc`, such as `/** @type {T} */ (x)`, which TypeScript
/// and Closure read as a cast only with them.
fn parentheses(value: &mut Value, casts: &[usize]) {
    let Value::Object(object) = value else {
        return;
    };
    let field = match object.kind() {
        Some("ParenthesizedExpression") => {
            if object
                .span
                .as_ref()
                .is_some_and(|span| casts.contains(&span.start))
            {
                return;
            }
            "expression"
        }
        Some("TSParenthesizedType") => "typeAnnotation",
        _ => return,
    };
    if let Some(inner) = object.get_mut(field) {
        let inner = std::mem::replace(inner, Value::Null);
        *value = inner;
    }
}

fn node(object: &mut Object) {
    let Some(kind) = object.kind().map(str::to_owned) else {
        return;
    };
    match kind.as_str() {
        "IfStatement" => {
            blocks(object, "consequent");
            blocks(object, "alternate");
        }
        "ForStatement" | "ForInStatement" | "ForOfStatement" | "WhileStatement"
        | "DoWhileStatement" => blocks(object, "body"),
        "JSXElement" | "JSXFragment" => {
            if let Some(Value::Array(children)) = object.get_mut("children") {
                jsx_children(children);
            }
        }
        "Literal" => legacy(object),
        "TSEnumMember" => key(object, "id"),
        _ if KEYED.contains(&kind.as_str()) => key(object, "key"),
        _ => {}
    }
}

/// Marks a literal of a spelling that strict code refuses: a legacy octal
/// or a decimal with a leading zero, such as `010` or `08`, and a string with
/// a legacy octal escape or `\8` or `\9`. oxc refuses them only in its
/// semantic checks, which the reader doesn't run, and the raw spelling that
/// would tell them apart leaves the stream, so `010` and `8` would otherwise
/// read as one value, though a module refuses the first.
fn legacy(object: &mut Object) {
    let Some(Value::Str(Text::Plain(raw))) = object.get("raw") else {
        return;
    };
    if legacy_spelling(raw) {
        object.fields.push(("legacy".to_owned(), Value::Bool(true)));
    }
}

/// Whether the raw spelling of a literal is one that strict code refuses.
pub(super) fn legacy_spelling(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.first() == Some(&b'0') {
        return bytes.get(1).is_some_and(u8::is_ascii_digit);
    }
    if !matches!(bytes.first(), Some(b'"' | b'\'')) {
        return false;
    }
    let mut at = 1;
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            match bytes.get(at + 1) {
                Some(b'1'..=b'9') => return true,
                Some(b'0') if bytes.get(at + 2).is_some_and(u8::is_ascii_digit) => return true,
                _ => at += 2,
            }
        } else {
            at += 1;
        }
    }
    false
}

// sokf-implements: FMT-6_AC-12
/// Reads a block of one statement that declares nothing, as the body of a
/// statement, as that statement.
fn blocks(object: &mut Object, field: &str) {
    let Some(body) = object.get_mut(field) else {
        return;
    };
    loop {
        let Some(block) = body.object() else {
            return;
        };
        if block.kind() != Some("BlockStatement") {
            return;
        }
        let Some(Value::Array(statements)) = block.get("body") else {
            return;
        };
        let [statement] = statements.as_slice() else {
            return;
        };
        if !statement
            .kind()
            .is_some_and(|kind| DECLARE_NOTHING.contains(&kind))
        {
            return;
        }
        let statement = match body {
            Value::Object(block) => match block.get_mut("body") {
                Some(Value::Array(statements)) => statements.pop(),
                _ => None,
            },
            _ => None,
        };
        match statement {
            Some(statement) => *body = statement,
            None => return,
        }
    }
}

// sokf-implements: FMT-6_AC-9
/// Reads a key that isn't computed, an identifier, a string or a finite
/// number, as one canonical key of the string of its value.
fn key(object: &mut Object, field: &str) {
    if matches!(object.get("computed"), Some(Value::Bool(true))) {
        return;
    }
    let Some(Value::Object(key)) = object.get_mut(field) else {
        return;
    };
    let Some(name) = key_name(key) else {
        return;
    };
    let span = key.span.clone();
    *key = Object {
        fields: vec![
            ("type".to_owned(), Value::Str(Text::Plain(KEY.to_owned()))),
            ("name".to_owned(), Value::Str(Text::Plain(name))),
        ],
        span,
    };
}

/// The string of a key's value, or none for a key that keeps its form.
fn key_name(key: &Object) -> Option<String> {
    let fields: Vec<&str> = key.fields.iter().map(|(name, _)| name.as_str()).collect();
    // A string or a number, with no field of a regular expression or a
    // big integer.
    match key.kind()? {
        "Identifier" => {
            let plain = key.fields.iter().all(|(name, value)| match name.as_str() {
                "type" | "name" => true,
                "decorators" => *value == Value::Array(Vec::new()),
                "optional" => *value == Value::Bool(false),
                "typeAnnotation" => *value == Value::Null,
                _ => false,
            });
            match key.get("name") {
                Some(Value::Str(Text::Plain(name))) if plain => Some(name.clone()),
                _ => None,
            }
        }
        "Literal" if fields == ["type", "value", "raw"] => match key.get("value")? {
            Value::Str(Text::Plain(value)) => Some(value.clone()),
            Value::Number(value) if value != INFINITE => Some(value.clone()),
            _ => None,
        },
        _ => None,
    }
}

// sokf-implements: FMT-6_AC-11
/// Reads the children of a JSX element by the JSX rule for whitespace: each
/// JSX text cleaned as the JSX transform cleans it, a container of exactly
/// `" "` read as a space of text, adjacent runs of text merged, and empty
/// runs dropped.
fn jsx_children(children: &mut Vec<Value>) {
    let old = std::mem::take(children);
    let mut run: Option<(String, Option<std::ops::Range<usize>>)> = None;
    for child in old {
        // A text with an entity or a space of Unicode, and a line break,
        // reads as written, apart from the text beside it, because the
        // transforms clean a text after they decode its entities, such as
        // `&#32;` beside a line break, which oxc keeps undecoded, and
        // TypeScript's trims every space of Unicode at a line break, which
        // Babel's doesn't.
        if let Some(object) = child.object()
            && object.kind() == Some("JSXText")
            && let Some(Value::Str(Text::Plain(value))) = object.get("value")
            && value.contains(['\n', '\r'])
            && value.chars().any(|c| {
                c == '&'
                    || c == '\u{200b}'
                    || c == '\u{feff}'
                    || (c.is_whitespace() && !matches!(c, ' ' | '\t' | '\n' | '\r'))
            })
        {
            push_text(children, run.take());
            children.push(Value::Object(Object {
                fields: vec![
                    (
                        "type".to_owned(),
                        Value::Str(Text::Plain("JSXText".to_owned())),
                    ),
                    ("value".to_owned(), Value::Str(Text::Plain(value.clone()))),
                    ("asWritten".to_owned(), Value::Bool(true)),
                ],
                span: object.span.clone(),
            }));
            continue;
        }
        let piece = match child.object() {
            Some(object) if object.kind() == Some("JSXText") => match object.get("value") {
                Some(Value::Str(Text::Plain(value))) => {
                    Some((clean_jsx_text(value), object.span.clone()))
                }
                _ => None,
            },
            Some(object) if object.kind() == Some("JSXExpressionContainer") => {
                space_container(object).then(|| (" ".to_owned(), object.span.clone()))
            }
            _ => None,
        };
        if let Some((text, span)) = piece {
            run = Some(match run.take() {
                None => (text, span),
                Some((mut before, before_span)) => {
                    before.push_str(&text);
                    (before, join(before_span, span))
                }
            });
        } else {
            push_text(children, run.take());
            children.push(child);
        }
    }
    push_text(children, run);
}

/// Whether a container holds the string `" "` alone.
fn space_container(container: &Object) -> bool {
    let Some(Value::Object(expression)) = container.get("expression") else {
        return false;
    };
    expression.kind() == Some("Literal")
        && expression.get("value") == Some(&Value::Str(Text::Plain(" ".to_owned())))
        && expression.get("regex").is_none()
}

fn push_text(children: &mut Vec<Value>, run: Option<(String, Option<std::ops::Range<usize>>)>) {
    if let Some((text, span)) = run
        && !text.is_empty()
    {
        children.push(Value::Object(Object {
            fields: vec![
                (
                    "type".to_owned(),
                    Value::Str(Text::Plain("JSXText".to_owned())),
                ),
                ("value".to_owned(), Value::Str(Text::Plain(text))),
            ],
            span,
        }));
    }
}

fn join(
    a: Option<std::ops::Range<usize>>,
    b: Option<std::ops::Range<usize>>,
) -> Option<std::ops::Range<usize>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.start.min(b.start)..a.end.max(b.end)),
        (a, b) => a.or(b),
    }
}

/// A JSX text as the JSX transforms read it, as Babel's
/// `cleanJSXElementLiteralChild` does: the spaces and tabs at each line break
/// trimmed, the lines that hold only spaces and tabs dropped, and the rest
/// joined by one space. Babel also reads a tab inside a line as a space,
/// which TypeScript's transform doesn't, so a tab inside a line stays as
/// written.
pub(super) fn clean_jsx_text(text: &str) -> String {
    let blank = |c: char| c == ' ' || c == '\t';
    let lines: Vec<&str> = split_lines(text);
    let last_with_text = lines
        .iter()
        .rposition(|line| line.chars().any(|c| !blank(c)))
        .unwrap_or(0);
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        let mut line: &str = line;
        if index != 0 {
            line = line.trim_start_matches(blank);
        }
        if index != lines.len() - 1 {
            line = line.trim_end_matches(blank);
        }
        if !line.is_empty() {
            out.push_str(line);
            if index != last_with_text {
                out.push(' ');
            }
        }
    }
    out
}

/// The lines of a JSX text, split at `\r\n`, `\n` and `\r`, as the JSX
/// transform splits them.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\r' if bytes.get(at + 1) == Some(&b'\n') => {
                lines.push(&text[start..at]);
                at += 2;
                start = at;
            }
            b'\r' | b'\n' => {
                lines.push(&text[start..at]);
                at += 1;
                start = at;
            }
            _ => at += 1,
        }
    }
    lines.push(&text[start..]);
    lines
}
