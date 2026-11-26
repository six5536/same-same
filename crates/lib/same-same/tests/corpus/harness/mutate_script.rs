//! The mutations of JavaScript, TypeScript and their JSX forms.

use crate::harness::{
    lex::{self, Part, Parts},
    mutate::{Edit, Kind, differ, indent, lines, numbers, remove, swap, tokens, words},
};

const KEYWORDS: [&str; 8] = [
    "const",
    "let",
    "var",
    "function",
    "class",
    "interface",
    "type",
    "enum",
];

/// Whether a line is one simple statement: a declaration of `const`, `let` or
/// `var`, a call, or a `return`, that ends with `;` on the line.
fn statement(line: &str) -> bool {
    let t = line.trim();
    if !t.ends_with(';') || t.starts_with("import ") || t.starts_with("export ") || t.contains("//")
    {
        return false;
    }
    let balanced = t.matches(['(', '[', '{']).count() == t.matches([')', ']', '}']).count();
    let declaration = ["const ", "let ", "var ", "return "]
        .iter()
        .any(|k| t.starts_with(k));
    let call = t.split('(').next().is_some_and(|head| {
        !head.is_empty()
            && head
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_$.".contains(&b))
    });
    balanced && (declaration || call)
}

/// Whether a line is one member of an interface or a type, `name: type;`.
fn member(line: &str) -> bool {
    let t = line.trim();
    let Some((name, ty)) = t.split_once(": ") else {
        return false;
    };
    indent(line) > 0
        && t.ends_with(';')
        && !ty.contains(['{', '}', '(', ')', '/', '`'])
        && name
            .trim_end_matches('?')
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_$".contains(&b))
}

/// Whether a line is one whole import declaration at the margin.
fn import(line: &str) -> bool {
    let t = line.trim_end().trim_end_matches(';');
    line.starts_with("import ")
        && (t.ends_with('\'') || t.ends_with('"'))
        && t.matches(['{']).count() == t.matches(['}']).count()
        && !t.contains("//")
}

/// Whether a line is one whole export list at the margin, `export { … }` or
/// `export type { … }`, with or without `from`.
fn export_list(line: &str) -> bool {
    let t = line.trim_end();
    (line.starts_with("export { ") || line.starts_with("export type { "))
        && t.ends_with(['}', ';', '\'', '"'])
        && t.matches('{').count() == 1
        && t.matches('}').count() == 1
        && !t.contains("//")
}

/// The mutations of the names of one import or export list.
struct ListEdits {
    rename: Option<Edit>,
    alias: Option<Edit>,
    removal: Option<Edit>,
    order: Option<Edit>,
}

/// The mutations of the names of one list, whose inside starts at `at`: the
/// last word of its first name renamed, an alias given to its first name
/// without one, its first name removed, and its first two names swapped, each
/// where the list holds what it needs and its commas all split names.
fn list_edits(at: usize, inside: &str) -> ListEdits {
    let mut edits = ListEdits {
        rename: None,
        alias: None,
        removal: None,
        order: None,
    };
    if comma_in_quotes(inside) {
        return edits;
    }
    // Each name by its start and its text, in the order of the list.
    let mut names: Vec<(usize, &str)> = Vec::new();
    let mut offset = 0;
    for piece in inside.split(',') {
        let trimmed = piece.trim();
        if !trimmed.is_empty() {
            let lead = piece.len() - piece.trim_start().len();
            names.push((at + offset + lead, trimmed));
        }
        offset += piece.len() + 1;
    }
    let Some(&(start, first)) = names.first() else {
        return edits;
    };
    let end = start + first.len();
    if !first.ends_with(['\'', '"']) {
        edits.rename = Some(Edit {
            start: end,
            end,
            with: "X".to_owned(),
        });
    }
    if let Some(&(start, name)) = names
        .iter()
        .find(|(_, name)| !name.contains(" as ") && !name.contains(['\'', '"']))
    {
        let last = name.rsplit(' ').next().unwrap_or(name);
        let end = start + name.len();
        edits.alias = Some(Edit {
            start: end,
            end,
            with: format!(" as {last}X"),
        });
    }
    if let Some(&(second, other)) = names.get(1) {
        edits.removal = Some(Edit {
            start,
            end: second,
            with: String::new(),
        });
        // The reader keeps the order of a list in which two names bind one
        // name, the last word of each.
        let bound: Vec<&str> = names
            .iter()
            .map(|(_, name)| name.rsplit(' ').next().unwrap_or(name))
            .collect();
        if other != first && distinct(&bound) && !inside.contains(['\'', '"']) {
            let between = &inside[end - at..second - at];
            edits.order = Some(Edit {
                start,
                end: second + other.len(),
                with: format!("{other}{between}{first}"),
            });
        }
    }
    edits
}

/// Whether no name stands twice among `names`.
fn distinct(names: &[&str]) -> bool {
    let mut seen = std::collections::HashSet::new();
    names.iter().all(|name| seen.insert(*name))
}

/// The names that the imports at the head of a script bind, each import read
/// from its first line to the line of its module: its default name, its
/// namespace and the last word of each name of its list, or none where an
/// import holds a comment or a quoted name, which this reading can't see
/// through.
fn head_bindings<'t>(text: &'t str, all: &[(usize, usize)], head: usize) -> Option<Vec<&'t str>> {
    let mut names = Vec::new();
    let mut i = 0;
    while i < head.min(all.len()) {
        let start = all[i].0;
        if !text[start..all[i].1].starts_with("import ") {
            i += 1;
            continue;
        }
        while i + 1 < head.min(all.len())
            && !(text[all[i].0..all[i].1].contains(" from '")
                || text[all[i].0..all[i].1].contains(" from \""))
        {
            i += 1;
        }
        let statement = &text[start..all[i].1];
        i += 1;
        let Some((clause, _)) = statement.split_once(" from ") else {
            continue;
        };
        if clause.contains(['/', '\'', '"', '`']) {
            return None;
        }
        let clause = clause.trim_start_matches("import ").trim_start();
        let clause = clause.strip_prefix("type ").unwrap_or(clause);
        let (outside, list) = match clause.split_once('{') {
            Some((outside, rest)) => (outside, rest.split('}').next().unwrap_or("")),
            None => (clause, ""),
        };
        for part in outside.split(',') {
            let part = part.trim();
            let name = part.rsplit(' ').next().unwrap_or(part);
            if !name.is_empty() {
                names.push(name);
            }
        }
        for piece in list.split(',') {
            let piece = piece.trim();
            let name = piece.rsplit(' ').next().unwrap_or(piece);
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    Some(names)
}

/// Whether a comma stands inside a quoted name of a list, where it splits
/// no names.
fn comma_in_quotes(inside: &str) -> bool {
    let mut quote = None;
    for c in inside.chars() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (Some(_), ',') => return true,
            _ => {}
        }
    }
    false
}

/// Whether the line `line` lies wholly in code.
fn code(parts: &Parts, line: (usize, usize)) -> bool {
    lex::all_code(parts, &(line.0..line.1))
}

/// Whether a line holds no comment and no template.
fn plain(parts: &Parts, line: (usize, usize)) -> bool {
    parts
        .iter()
        .filter(|(r, _)| r.start < line.1 && line.0 < r.end)
        .all(|(_, part)| matches!(part, Part::Code | Part::Str))
}

#[expect(
    clippy::too_many_lines,
    reason = "one list of the kinds of a format, each a few lines"
)]
pub fn script(text: &str, path: &str) -> Vec<Kind> {
    let parts = lex::script(text);
    let code_ranges = lex::ranges(&parts, Part::Code);
    let all = lines(text);
    let jsx = std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e == "jsx" || e == "tsx");
    let bytes = text.as_bytes();

    let mut names = Vec::new();
    for range in &code_ranges {
        for keyword in KEYWORDS {
            for (at, _) in text[range.clone()].match_indices(keyword) {
                let start = range.start + at;
                let after = start + keyword.len();
                let alone = start
                    .checked_sub(1)
                    .is_none_or(|i| !bytes[i].is_ascii_alphanumeric())
                    && bytes.get(after) == Some(&b' ');
                let name = text[after + 1..]
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || b"_$".contains(b))
                    .count();
                if alone && name > 0 && after + 1 + name <= range.end {
                    let end = after + 1 + name;
                    names.push(Edit {
                        start: end,
                        end,
                        with: "X".to_owned(),
                    });
                }
            }
        }
    }
    let mut operators = Vec::new();
    for (from, to) in [
        ("===", "!=="),
        ("!==", "==="),
        ("&&", "||"),
        ("||", "&&"),
        (" + ", " - "),
        (" < ", " > "),
        ("true", "false"),
        ("false", "true"),
    ] {
        operators.extend(tokens(text, &code_ranges, from, to));
    }

    let mut templates = Vec::new();
    for range in lex::ranges(&parts, Part::Template) {
        let inner = &text[range.clone()];
        let line = all
            .iter()
            .find(|(s, e)| *s <= range.start && range.start < *e);
        let one_line = !inner.contains('\n') && !inner.contains("${");
        let clean = line.is_some_and(|&l| plain(&parts, (l.0, range.start)));
        if one_line
            && clean
            && let Some(at) = inner.trim_matches('`').trim().find(' ')
        {
            let lead = inner.len() - inner.trim_start_matches('`').trim_start().len();
            let at = range.start + lead + at;
            templates.push(Edit {
                start: at,
                end: at,
                with: " ".to_owned(),
            });
        }
    }

    let mut jsx_text = Vec::new();
    let mut class_order = Vec::new();
    if jsx {
        for &(s, e) in &all {
            let line = &text[s..e];
            if !code(&parts, (s, e)) && !plain(&parts, (s, e)) {
                continue;
            }
            for (at, _) in line.match_indices('>') {
                if let Some(end) = line[at + 1..].find('<') {
                    let inner = &line[at + 1..at + 1 + end];
                    if !inner.contains(['{', '}', '>', '=', ';', '(']) {
                        jsx_text.extend(words(
                            text,
                            std::slice::from_ref(&(s + at + 1..s + at + 1 + end)),
                        ));
                    }
                }
            }
            for attribute in ["className=\"", "class=\""] {
                for (at, _) in line.match_indices(attribute) {
                    let open = at.checked_sub(1).map(|i| line.as_bytes()[i]);
                    // The attribute stands in an opening tag of its line: after a
                    // `<` and a letter, with no `>` between.
                    let tag = line[..at].rfind('<').is_some_and(|lt| {
                        line[lt + 1..].starts_with(|c: char| c.is_ascii_alphabetic())
                            && !line[lt..at].contains('>')
                    });
                    if open != Some(b' ') || !tag || lex::part_at(&parts, s + at) != Part::Code {
                        continue;
                    }
                    let start = s + at + attribute.len();
                    let Some(len) = text[start..e].find('"') else {
                        continue;
                    };
                    let value = &text[start..start + len];
                    if value.contains(['{', '}', '$', '\\']) {
                        continue;
                    }
                    let classes: Vec<(usize, &str)> = value
                        .split(' ')
                        .scan(0, |offset, class| {
                            let here = *offset;
                            *offset += class.len() + 1;
                            Some((here, class))
                        })
                        .filter(|(_, class)| !class.is_empty())
                        .collect();
                    if let Some(second) = classes.iter().skip(1).find(|(_, c)| *c != classes[0].1) {
                        let (first, other) = (classes[0], *second);
                        let between = &value[first.0 + first.1.len()..other.0];
                        let with = format!("{}{between}{}", other.1, first.1);
                        class_order.push(Edit {
                            start: start + first.0,
                            end: start + other.0 + other.1.len(),
                            with,
                        });
                    }
                }
            }
        }
    }

    let mut order = Vec::new();
    let mut removal = Vec::new();
    let mut import_order = Vec::new();
    let mut specifiers = Vec::new();
    let mut specifier_order = Vec::new();
    let mut specifier_alias = Vec::new();
    let mut specifier_removal = Vec::new();
    let mut comment_place = Vec::new();
    let head = import_head(text, &all);
    // The reader keeps the order of a run of imports in which two names bind
    // one name.
    let run_moves = head_bindings(text, &all, head).is_some_and(|names| distinct(&names));
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = &text[s..e];
        if !plain(&parts, (s, e)) && !line.trim_start().starts_with("//") {
            continue;
        }
        if statement(line) && plain(&parts, (s, e)) {
            removal.push(remove(text, (s, e)));
        }
        let list = (import(line) && i < head) || export_list(line);
        if list
            && plain(&parts, (s, e))
            && let (Some(open), Some(close)) = (line.find('{'), line.find('}'))
            && open < close
        {
            let edits = list_edits(s + open + 1, &line[open + 1..close]);
            specifiers.extend(edits.rename);
            specifier_order.extend(edits.order);
            specifier_alias.extend(edits.alias);
            specifier_removal.extend(edits.removal);
        }
        let Some(&(s2, e2)) = all.get(i + 1) else {
            continue;
        };
        let next = &text[s2..e2];
        let simple = |l: &str| statement(l) || member(l);
        if simple(line)
            && simple(next)
            && differ(line, next)
            && indent(line) == indent(next)
            && plain(&parts, (s, e))
            && plain(&parts, (s2, e2))
        {
            order.push(swap(text, (s, e), (s2, e2)));
        }
        if import(line)
            && import(next)
            && i + 1 < head
            && run_moves
            && differ(line, next)
            && plain(&parts, (s, e))
            && plain(&parts, (s2, e2))
            && !comment_before(text, &all, i)
        {
            import_order.push(swap(text, (s, e), (s2, e2)));
        }
        let lone_comment = line.trim_start().starts_with("//")
            && parts
                .iter()
                .any(|(r, p)| *p == Part::Comment && r.start == s + indent(line) && r.end == e);
        let after = all[i + 2..]
            .iter()
            .map(|&(a, b)| &text[a..b])
            .find(|l| !l.trim().is_empty());
        if lone_comment
            && !jsx
            && i >= head
            && statement(next)
            && plain(&parts, (s2, e2))
            && after.is_some_and(|l| !l.starts_with("import "))
        {
            comment_place.push(swap(text, (s, e), (s2, e2)));
        }
    }

    vec![
        Kind::changed("value", numbers(text, &code_ranges)),
        Kind::changed("name", names),
        Kind::changed("word", words(text, &lex::ranges(&parts, Part::Str))),
        Kind::changed("operator", operators),
        Kind::changed("order", order),
        Kind::changed("comment", words(text, &lex::ranges(&parts, Part::Comment))),
        Kind::changed("removal", removal),
        Kind::changed("template", templates),
        Kind::changed("jsx-text", jsx_text),
        Kind::changed("specifier", specifiers),
        Kind::changed("specifier-alias", specifier_alias),
        Kind::changed("specifier-removal", specifier_removal),
        Kind::named("import-order", "import-order", import_order),
        Kind::named("specifier-order", "import-order", specifier_order),
        Kind::named("class-order", "class-order", class_order),
        Kind::named("comment-place", "comment-place", comment_place),
    ]
}

/// Whether the nearest line before `index` that holds text is or ends a comment.
fn comment_before(text: &str, all: &[(usize, usize)], index: usize) -> bool {
    all[..index]
        .iter()
        .rev()
        .map(|&(s, e)| text[s..e].trim())
        .find(|line| !line.is_empty())
        .is_some_and(|line| {
            line.starts_with("//") || line.starts_with("/*") || line.ends_with("*/")
        })
}

/// The index of the first line after the imports at the head of a script: the
/// lines up to the first that is no import, no line of a multi-line import, no
/// comment and no blank line.
fn import_head(text: &str, all: &[(usize, usize)]) -> usize {
    let mut in_import = false;
    for (i, &(s, e)) in all.iter().enumerate() {
        let line = text[s..e].trim();
        if in_import {
            in_import = !(line.contains("from '") || line.contains("from \""));
            continue;
        }
        if line.starts_with("import ") {
            in_import = !(line.ends_with('\'')
                || line.ends_with('"')
                || line.ends_with("';")
                || line.ends_with("\";"));
            continue;
        }
        let comment = line.starts_with("//")
            || line.starts_with("/*")
            || line.starts_with('*')
            || line.ends_with("*/");
        if !line.is_empty() && !comment {
            return i;
        }
    }
    all.len()
}
