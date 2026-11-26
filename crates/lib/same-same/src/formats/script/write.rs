//! The stream of a script: its serialised tree as tokens, the groups of its
//! imports and classes, and its comments with their anchors.

use std::{cmp::Reverse, ops::Range};

use crate::{
    Named,
    formats::script::json::{Object, Text, Value},
    stream::Stream,
};

/// The comments of a text, each by its span, its content's span and its
/// kind.
pub(super) struct Comment {
    pub span: Range<usize>,
    pub content: Range<usize>,
    pub kind: CommentKind,
}

/// The kind of a comment, which its text holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CommentKind {
    /// `// …`
    Line,
    /// `/* … */`, or `/** … */` where its content starts with `*`.
    Block,
    /// `<!-- …`, in a script.
    HtmlOpen,
    /// `--> …`, in a script.
    HtmlClose,
}

/// The stream of a serialised tree, with the keyword of the attributes of
/// each import or export, by the start of its declaration, and the comments
/// of the text.
pub(super) fn stream(
    tree: &Value,
    text: &str,
    keywords: &[(usize, &'static str)],
    comments: &[Comment],
) -> Stream {
    let mut writer = Writer {
        stream: Stream::new(),
        keywords,
        opens: Vec::new(),
        closes: Vec::new(),
    };
    writer.value("", tree, &(0..text.len()), Context::Plain);
    let Writer {
        mut stream,
        opens,
        closes,
        ..
    } = writer;
    let anchors = Anchors::new(&opens, &closes, stream.len());
    for comment in comments {
        let text_of = comment_text(comment, text);
        match anchors.anchor(comment, text) {
            Anchor::Trails(token) => {
                stream.trailing_comment(&text_of, token, comment.span.clone());
            }
            Anchor::Leads(token) => stream.comment(&text_of, token, comment.span.clone()),
        }
    }
    stream
}

/// Where a value stands, for the rules that read a value by its place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Plain,
    /// The value of a `class` or `className` attribute of JSX.
    Class,
}

struct Writer<'k> {
    stream: Stream,
    keywords: &'k [(usize, &'static str)],
    /// Each node by the token of its `Open`, its start, its end and the
    /// token of its `Close`.
    opens: Vec<Node>,
    /// The token and the position of each `Close` of a node.
    closes: Vec<(usize, usize)>,
}

/// A node of the stream, which a comment can be anchored to.
#[derive(Clone, Copy)]
struct Node {
    open: usize,
    start: usize,
    end: usize,
    close: usize,
}

/// The value of a token: the field's name, a zero, a tag of the kind of the
/// value, and the value.
fn token(field: &str, tag: u8, value: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(field.len() + 2 + value.len());
    bytes.extend_from_slice(field.as_bytes());
    bytes.push(0);
    bytes.push(tag);
    bytes.extend_from_slice(value);
    bytes
}

impl Writer<'_> {
    /// Writes a value of a field, whose node spans `around`, and gives the
    /// range of its tokens.
    fn value(
        &mut self,
        field: &str,
        value: &Value,
        around: &Range<usize>,
        context: Context,
    ) -> Range<usize> {
        let start = self.stream.len();
        match value {
            Value::Null => {
                self.stream.leaf(&token(field, b'z', &[]), around.clone());
            }
            Value::Bool(flag) => {
                let tag = if *flag { b't' } else { b'f' };
                self.stream.leaf(&token(field, tag, &[]), around.clone());
            }
            Value::Number(number) => {
                self.stream
                    .leaf(&token(field, b'n', number.as_bytes()), around.clone());
            }
            Value::Str(Text::Plain(text)) => {
                self.stream
                    .leaf(&token(field, b's', text.as_bytes()), around.clone());
            }
            Value::Str(Text::Escaped(text)) => {
                self.stream
                    .leaf(&token(field, b'S', text.as_bytes()), around.clone());
            }
            Value::Array(items) => self.array(field, items, around),
            Value::Object(object) => {
                if let Some(kind) = object.kind() {
                    self.node(field, kind, object, around, context);
                } else {
                    self.stream.open(&token(field, b'{', &[]), around.clone());
                    for (name, value) in &object.fields {
                        self.value(name, value, around, Context::Plain);
                    }
                    self.close(around.end);
                }
            }
        }
        start..self.stream.len()
    }

    /// Closes a node at its end, which a comment can be anchored to.
    fn close_node(&mut self, at: usize) -> usize {
        let index = self.stream.close(at..at);
        self.closes.push((index, at));
        index
    }

    /// Closes an array or an object of a node's field, whose end is its
    /// node's, which no comment is anchored to.
    fn close(&mut self, at: usize) {
        self.stream.close(at..at);
    }

    fn array(&mut self, field: &str, items: &[Value], around: &Range<usize>) {
        self.stream.open(&token(field, b'[', &[]), around.clone());
        for item in items {
            self.value("", item, around, Context::Plain);
        }
        self.close(around.end);
    }

    fn node(
        &mut self,
        field: &str,
        kind: &str,
        object: &Object,
        around: &Range<usize>,
        context: Context,
    ) {
        let span = object.span.clone().unwrap_or_else(|| around.clone());
        // A node opens with what names it, such as an import's module, so
        // that the first place pairs the two versions of one import.
        let mut opened = kind.as_bytes().to_vec();
        if let Some(name) = naming(kind, object) {
            opened.push(0);
            opened.extend_from_slice(name.as_bytes());
        }
        let index = self.stream.open(&token(field, b'N', &opened), span.clone());
        let node = self.opens.len();
        self.opens.push(Node {
            open: index,
            start: span.start,
            end: span.end,
            close: index,
        });
        let skip_raw = matches!(kind, "Literal" | "JSXText");
        let extents: Vec<Option<Range<usize>>> = object
            .fields
            .iter()
            .map(|(_, value)| extent(value))
            .collect();
        for (at, (name, value)) in object.fields.iter().enumerate() {
            if name == "type" || (skip_raw && name == "raw") {
                continue;
            }
            match (kind, name.as_str()) {
                ("Program", "body") => self.body(value, &span),
                ("TemplateLiteral" | "TSTemplateLiteralType", "quasis") => {
                    self.template(object, value, &span);
                }
                ("TemplateLiteral", "expressions") | ("TSTemplateLiteralType", "types") => {}
                ("ImportDeclaration" | "ExportNamedDeclaration", "specifiers") => {
                    self.specifiers(value, &span);
                }
                ("Literal", "value") if context == Context::Class => {
                    self.class_names(value, &span);
                }
                ("JSXAttribute", "value") if class_attribute(object) => {
                    self.value(name, value, &span, Context::Class);
                }
                ("JSXExpressionContainer", "expression") => {
                    self.value(name, value, &span, context);
                }
                _ if extents[at].is_none() => {
                    // A value of the node's own, such as an operator, spans
                    // the text between the fields around it, where it
                    // stands.
                    let gap = gap(&extents, at, &span);
                    self.value(name, value, &gap, Context::Plain);
                }
                _ => {
                    self.value(name, value, &span, Context::Plain);
                }
            }
            if name == "attributes"
                && matches!(
                    kind,
                    "ImportDeclaration" | "ExportNamedDeclaration" | "ExportAllDeclaration"
                )
                && let Some((_, keyword)) = self.keywords.iter().find(|(at, _)| *at == span.start)
            {
                // The keyword of the attributes, which the serialisation
                // leaves out.
                self.stream
                    .leaf(&token("keyword", b's', keyword.as_bytes()), span.clone());
            }
        }
        self.opens[node].close = self.close_node(span.end);
    }

    /// Writes the parts of a template in the order of the text: each quasi,
    /// then the expression or the type that follows it.
    fn template(&mut self, object: &Object, quasis: &Value, around: &Range<usize>) {
        let Value::Array(quasis) = quasis else {
            self.value("quasis", quasis, around, Context::Plain);
            return;
        };
        let between = match object.get("expressions").or_else(|| object.get("types")) {
            Some(Value::Array(between)) => between.as_slice(),
            _ => &[],
        };
        self.stream.open(&token("parts", b'[', &[]), around.clone());
        for (at, quasi) in quasis.iter().enumerate() {
            self.value("", quasi, around, Context::Plain);
            if let Some(part) = between.get(at) {
                self.value("", part, around, Context::Plain);
            }
        }
        // Parts beyond the quasis, which a template never holds, still count.
        for part in between.iter().skip(quasis.len()) {
            self.value("", part, around, Context::Plain);
        }
        self.close(around.end);
    }

    // sokf-implements: FMT-6_AC-13
    // sokf-implements: FMT-6_AC-14
    /// Writes the top-level statements, with each run of two or more
    /// adjacent import declarations as a group of `import-order`, where no
    /// two of them bind one name.
    fn body(&mut self, value: &Value, around: &Range<usize>) {
        let Value::Array(items) = value else {
            self.value("body", value, around, Context::Plain);
            return;
        };
        self.stream.open(&token("body", b'[', &[]), around.clone());
        let mut run: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        let mut names = Vec::new();
        for item in items {
            let tokens = self.value("", item, around, Context::Plain);
            if item.kind() == Some("ImportDeclaration") {
                let span = item
                    .object()
                    .and_then(|object| object.span.clone())
                    .unwrap_or_else(|| around.clone());
                run.push((tokens, span));
                names.extend(bindings(item));
            } else {
                self.names_group(std::mem::take(&mut run), &std::mem::take(&mut names));
            }
        }
        self.names_group(run, &names);
        self.close(around.end);
    }

    // sokf-implements: FMT-6_AC-13
    // sokf-implements: FMT-6_AC-20
    /// Writes the specifiers of an import or an export declaration, with
    /// its named specifiers as a group of `import-order` where no two of
    /// them bind one name, each child holding its names and its kind.
    fn specifiers(&mut self, value: &Value, around: &Range<usize>) {
        let Value::Array(items) = value else {
            self.value("specifiers", value, around, Context::Plain);
            return;
        };
        self.stream
            .open(&token("specifiers", b'[', &[]), around.clone());
        // Every name that the declaration binds, its default and its
        // namespace among them.
        let names: Vec<Option<&str>> = items.iter().map(bound).collect();
        let mut named = Vec::new();
        for item in items {
            let tokens = self.value("", item, around, Context::Plain);
            if matches!(item.kind(), Some("ImportSpecifier" | "ExportSpecifier")) {
                let span = item
                    .object()
                    .and_then(|object| object.span.clone())
                    .unwrap_or_else(|| around.clone());
                named.push((tokens, span));
            } else {
                self.names_group(std::mem::take(&mut named), &names);
            }
        }
        self.names_group(named, &names);
        self.close(around.end);
    }

    // sokf-implements: FMT-6_AC-21
    /// Marks two or more adjacent imports, or names of a list, as a group of
    /// `import-order` where each name that they bind is known and bound once,
    /// so that their order counts where two of them bind one name: oxc's
    /// parser refuses a name exported twice in JavaScript alone, and a name
    /// imported twice in neither, while a compiler that emits such a text
    /// gives the name the value of one of them by their order.
    fn names_group(&mut self, children: Vec<(Range<usize>, Range<usize>)>, names: &[Option<&str>]) {
        let mut seen = std::collections::HashSet::new();
        if names
            .iter()
            .all(|name| name.is_some_and(|name| seen.insert(name)))
        {
            self.group(Named::ImportOrder, children);
        }
    }

    // sokf-implements: FMT-6_AC-18
    // sokf-implements: FMT-6_AC-19
    /// Writes the value of a `class` or `className` attribute: as a group of
    /// `class-order` of its names where it holds two or more names with one
    /// space between each and none at its ends, and as written otherwise.
    fn class_names(&mut self, value: &Value, around: &Range<usize>) {
        let names = match value {
            Value::Str(Text::Plain(text)) => class_names(text),
            _ => None,
        };
        let Some(names) = names else {
            self.value("value", value, around, Context::Plain);
            return;
        };
        self.stream.open(&token("value", b'C', &[]), around.clone());
        let mut children = Vec::with_capacity(names.len());
        for name in names {
            let index = self
                .stream
                .leaf(&token("", b's', name.as_bytes()), around.clone());
            children.push((index..index + 1, around.clone()));
        }
        self.close(around.end);
        self.group(Named::ClassOrder, children);
    }

    /// Marks two or more adjacent runs of tokens as a group.
    fn group(&mut self, named: Named, children: Vec<(Range<usize>, Range<usize>)>) {
        if children.len() < 2 {
            return;
        }
        let span = children[0].1.start..children[children.len() - 1].1.end;
        self.stream.group(
            named,
            children.into_iter().map(|(tokens, _)| tokens).collect(),
            span,
        );
    }
}

/// The name that a specifier binds in its module: the local name of an
/// import's, the exported name of an export's, or none where it isn't a
/// name that the reader reads.
fn bound(specifier: &Value) -> Option<&str> {
    let object = specifier.object()?;
    let field = match object.kind()? {
        "ExportSpecifier" => "exported",
        _ => "local",
    };
    name_of(object.get(field)?)
}

/// The names that an import declaration binds, one for each specifier.
fn bindings(declaration: &Value) -> Vec<Option<&str>> {
    match declaration
        .object()
        .and_then(|object| object.get("specifiers"))
    {
        Some(Value::Array(specifiers)) => specifiers.iter().map(bound).collect(),
        _ => Vec::new(),
    }
}

/// The name of an identifier, or the value of a string that names a module's
/// export, or none.
fn name_of(field: &Value) -> Option<&str> {
    let named = field.object()?;
    match named.get("value").or_else(|| named.get("name"))? {
        Value::Str(Text::Plain(name)) => Some(name),
        _ => None,
    }
}

/// The span of a value's nodes, or none for a value without a node.
fn extent(value: &Value) -> Option<Range<usize>> {
    match value {
        Value::Object(object) => object.span.clone(),
        Value::Array(items) => {
            let spans: Vec<Range<usize>> = items.iter().filter_map(extent).collect();
            Some(spans.first()?.start..spans.last()?.end)
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Str(_) => None,
    }
}

/// The text between the nodes of the fields before and after the field at
/// `at`, within the node's span, or the node's span where they overlap.
fn gap(extents: &[Option<Range<usize>>], at: usize, span: &Range<usize>) -> Range<usize> {
    let start = extents[..at]
        .iter()
        .flatten()
        .map(|extent| extent.end)
        .filter(|end| span.contains(end) || *end == span.end)
        .max()
        .unwrap_or(span.start);
    let end = extents[at + 1..]
        .iter()
        .flatten()
        .map(|extent| extent.start)
        .filter(|start| span.contains(start))
        .min()
        .unwrap_or(span.end);
    if start <= end {
        start..end
    } else {
        span.clone()
    }
}

/// What names a node in its `Open`, beside the values that its fields hold:
/// the module of an import, the name that an import specifier imports, the
/// name that an export specifier exports, the
/// operator of an expression, and the property of a member, so that the first
/// place stops at the node whose own text changed, such as a regrouping
/// operator, and not at the first node inside it.
fn naming<'o>(kind: &str, object: &'o Object) -> Option<&'o str> {
    let field = match kind {
        "ImportDeclaration" => object.get("source")?,
        "ImportSpecifier" => object.get("imported")?,
        "ExportSpecifier" => object.get("exported")?,
        "MemberExpression" => object.get("property")?,
        _ => match object.get("operator")? {
            Value::Str(Text::Plain(operator)) => return Some(operator),
            _ => return None,
        },
    };
    name_of(field)
}

/// Whether a JSX attribute is named `class` or `className`.
fn class_attribute(attribute: &Object) -> bool {
    let Some(Value::Object(name)) = attribute.get("name") else {
        return false;
    };
    name.kind() == Some("JSXIdentifier")
        && matches!(
            name.get("name"),
            Some(Value::Str(Text::Plain(name))) if name == "class" || name == "className"
        )
}

/// The class names of a string that holds two or more names with one space
/// between each and none at its ends, or none.
fn class_names(text: &str) -> Option<Vec<&str>> {
    let names: Vec<&str> = text.split(' ').collect();
    let canonical = names.len() >= 2
        && names.iter().all(|name| {
            !name.is_empty()
                && !name
                    .chars()
                    .any(|c| matches!(c, '\t' | '\n' | '\u{c}' | '\r'))
        });
    canonical.then_some(names)
}

// sokf-implements: FMT-1_AC-7
// sokf-implements: FMT-6_AC-15
/// The text of a comment: its kind, then its content, with the leading `*`
/// of each line of a block comment after its first dropped. The stream
/// reads each run of spaces, tabs and line breaks as one space.
fn comment_text(comment: &Comment, text: &str) -> String {
    let content = &text[comment.content.clone()];
    match comment.kind {
        CommentKind::Line => opened("//", content),
        CommentKind::HtmlOpen => opened("<!--", content),
        CommentKind::HtmlClose => opened("-->", content),
        CommentKind::Block => {
            let (opener, body) = match content.strip_prefix('*') {
                Some(body) => ("/**", body),
                None => ("/*", content),
            };
            // The first line keeps its `*`, as the rule drops only those of
            // the lines after it.
            let lines: Vec<&str> = body
                .split(['\n', '\r'])
                .enumerate()
                .map(|(index, line)| {
                    // The first line stands as written after its opener.
                    if index == 0 {
                        return line;
                    }
                    let line = line.trim_start_matches([' ', '\t']);
                    line.strip_prefix('*').unwrap_or(line)
                })
                .collect();
            opened(opener, &lines.join("\n"))
        }
    }
}

/// A comment's opener and its content, with a space between them, so that
/// `//a` reads as `// a`, as a formatter writes it. A mark right after the
/// opener that tools read, the third `/` of `///`, the `#` or `@` of a
/// source map's `//#` or of a pragma such as `//@ts-ignore`, or the `!` of
/// `/*!`, joins the opener with the rest as written, so that a space before
/// or after the mark counts.
fn opened(opener: &str, content: &str) -> String {
    match content.chars().next() {
        Some('/' | '#' | '@' | '!') => format!("{opener}{content}"),
        _ => format!("{opener} {content}"),
    }
}

/// Where a comment stands: after the token that it trails, or before the
/// token that it leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    Trails(usize),
    Leads(usize),
}

/// The tokens that a comment can be anchored to, sorted for its searches.
struct Anchors {
    /// Each node by (end, the reverse of its start, the reverse of its
    /// `Open`), with its `Close`, so that the last at or before a place ends
    /// last and is the outermost.
    by_end: Vec<(usize, Reverse<usize>, Reverse<usize>, usize)>,
    /// The `Open` of each node by (start, token).
    by_start: Vec<(usize, usize)>,
    /// Each `Open` of a node and each `Close`, by (place, token).
    leading: Vec<(usize, usize)>,
    /// The number of tokens, the anchor of the end of the text.
    end: usize,
}

impl Anchors {
    fn new(nodes: &[Node], closes: &[(usize, usize)], end: usize) -> Anchors {
        let mut by_end: Vec<_> = nodes
            .iter()
            .map(|node| {
                (
                    node.end,
                    Reverse(node.start),
                    Reverse(node.open),
                    node.close,
                )
            })
            .collect();
        by_end.sort_unstable();
        let mut by_start: Vec<_> = nodes.iter().map(|node| (node.start, node.open)).collect();
        by_start.sort_unstable();
        let mut leading = by_start.clone();
        leading.extend(closes.iter().map(|(token, at)| (*at, *token)));
        leading.sort_unstable();
        Anchors {
            by_end,
            by_start,
            leading,
            end,
        }
    }

    // sokf-implements: FMT-1_AC-5
    // sokf-implements: FMT-1_AC-6
    // sokf-implements: FMT-6_AC-16
    /// The anchor of a comment: the `Close` of the outermost node that ends
    /// last before it on its line, where code stands before it on its line,
    /// none after it and no node opens between them, so that it stays after
    /// the comments inside that node; else the first `Open` of a node or `Close` after it; else the
    /// end of the text.
    fn anchor(&self, comment: &Comment, text: &str) -> Anchor {
        let line_start = text[..comment.span.start]
            .rfind(['\n', '\r', '\u{2028}', '\u{2029}'])
            .map_or(0, |at| at + 1);
        let line_end = text[comment.span.end..]
            .find(['\n', '\r', '\u{2028}', '\u{2029}'])
            .map_or(text.len(), |at| comment.span.end + at);
        let before = self
            .by_end
            .partition_point(|(end, _, _, _)| *end <= comment.span.start);
        // The node that the comment trails ends on its line, and no node
        // opens between them, such as an object whose first line the
        // comment ends.
        let trails =
            before
                .checked_sub(1)
                .map(|last| self.by_end[last])
                .filter(|(end, _, _, _)| {
                    *end > line_start
                        && self.by_start.partition_point(|(start, _)| *start < *end)
                            == self
                                .by_start
                                .partition_point(|(start, _)| *start < comment.span.start)
                });
        let after = self
            .by_start
            .partition_point(|(start, _)| *start < comment.span.end);
        let code_after = self
            .by_start
            .get(after)
            .is_some_and(|(start, _)| *start < line_end);
        if let Some((_, _, _, close)) = trails
            && !code_after
        {
            return Anchor::Trails(close);
        }
        let next = self
            .leading
            .partition_point(|(at, _)| *at < comment.span.end);
        Anchor::Leads(self.leading.get(next).map_or(self.end, |(_, token)| *token))
    }
}
