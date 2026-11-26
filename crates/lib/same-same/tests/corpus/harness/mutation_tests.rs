//! The mutations on small texts: each mutation of a named thing changes that
//! named thing alone, and each mutation of a real change changes the meaning.

use crate::harness::mutate::{Expect, mutants_of};

/// The texts of the mutants of one kind.
fn of_kind(path: &str, text: &str, kind: &str) -> Vec<String> {
    mutants_of(path, text)
        .into_iter()
        .filter(|m| m.kind == kind)
        .map(|m| String::from_utf8(m.bytes).expect("UTF-8"))
        .collect()
}

fn none(found: &[String]) {
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_swap_of_two_keys_of_json_is_key_order_alone() {
    let text = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n";
    let mutants = mutants_of("x.json", text);
    let swap = mutants
        .iter()
        .find(|m| m.kind == "key-order")
        .expect("a swap");
    assert_eq!(swap.expect, Expect::Named(vec!["key-order"]));
    assert_eq!(
        String::from_utf8_lossy(&swap.bytes),
        "{\n  \"b\": 2,\n  \"a\": 1,\n  \"c\": 3\n}\n"
    );
}

#[test]
fn the_items_of_a_toml_array_are_no_keys() {
    let text = "dependencies = [\n  \"numpy==1.26\",\n  \"pandas==2.1\",\n]\n";
    none(&of_kind("pyproject.toml", text, "key-order"));
    none(&of_kind("pyproject.toml", text, "comment-place"));
}

#[test]
fn a_comment_of_toml_at_the_margin_moves() {
    let text = "# the only comment\nversion = \"1\"\nname = \"x\"\n";
    assert_eq!(
        of_kind("a.toml", text, "comment-place"),
        ["version = \"1\"\n# the only comment\nname = \"x\"\n"]
    );
}

#[test]
fn no_key_of_yaml_moves_inside_a_quoted_scalar() {
    let text = "a:\n  x: \"first line\n  b: 1\n  c: 2\n  end\"\n  d: 3\n";
    none(&of_kind("a.yaml", text, "key-order"));
}

#[test]
fn two_equal_items_of_a_list_never_swap() {
    none(&of_kind("a.yaml", "x:\n  - 1,\n  - 1, \n", "order"));
    none(&of_kind(
        "a.json",
        "[\n  \"a\",\n  \"\\u0061\",\n  1\n]\n",
        "order",
    ));
    none(&of_kind("a.md", "- *a*\n- _a_\n", "order"));
}

#[test]
fn no_word_of_an_anchor_of_yaml_changes() {
    let text = "base: &unused\n  k: 1\n";
    assert!(
        of_kind("a.yaml", text, "word")
            .iter()
            .all(|m| m.contains("&unused"))
    );
}

#[test]
fn a_key_of_front_matter_moves_only_without_a_comment_above_it() {
    let text = "---\n# about the page\n\ntitle: X\nid: y\n---\n\nText.\n";
    none(&of_kind("a.md", text, "key-order"));
}

#[test]
fn a_comment_moves_only_outside_jsx_and_block_comments() {
    let tsx = "const a = 1;\nexport function A() {\n  return (\n    <pre>\n// set up\nfoo();\nbar();\n    </pre>\n  );\n}\n";
    none(&of_kind("a.tsx", tsx, "comment-place"));
    let jsonc = "{\n  /*\n  // note\n  \"a\": 1,\n  */\n  \"b\": 2\n}\n";
    none(&of_kind("a.jsonc", jsonc, "comment-place"));
}

#[test]
fn a_space_doubles_only_inside_a_code_span() {
    let text = "Some text with `foo\nbar` and then `baz\nqux` here\n";
    none(&of_kind("a.md", text, "code-span"));
    assert_eq!(
        of_kind("a.md", "Run `a b` now.\n", "code-span"),
        ["Run `a  b` now.\n"]
    );
}

#[test]
fn imports_swap_only_at_the_head_of_a_script() {
    let text = "import a from 'a';\nimport b from 'b';\n\nconst x = 1;\nimport c from 'c';\nimport d from 'd';\n";
    assert_eq!(
        of_kind("a.ts", text, "import-order"),
        [
            "import b from 'b';\nimport a from 'a';\n\nconst x = 1;\nimport c from 'c';\nimport d from 'd';\n"
        ]
    );
}

#[test]
fn the_names_of_an_export_list_swap_change_and_go() {
    let text = "const a = 1, b = 2;\nexport { a, b as c };\n";
    assert_eq!(
        of_kind("a.ts", text, "specifier-order"),
        ["const a = 1, b = 2;\nexport { b as c, a };\n"]
    );
    assert_eq!(
        of_kind("a.ts", text, "specifier"),
        ["const a = 1, b = 2;\nexport { aX, b as c };\n"]
    );
    assert_eq!(
        of_kind("a.ts", text, "specifier-alias"),
        ["const a = 1, b = 2;\nexport { a as aX, b as c };\n"]
    );
    assert_eq!(
        of_kind("a.ts", text, "specifier-removal"),
        ["const a = 1, b = 2;\nexport { b as c };\n"]
    );
    // A list with `from` or of types swaps too, and one whose quoted name
    // holds a comma doesn't change.
    assert_eq!(
        of_kind(
            "a.ts",
            "export type { A, B } from './t';\n",
            "specifier-order"
        ),
        ["export type { B, A } from './t';\n"]
    );
    none(&of_kind(
        "a.ts",
        "export { a as 'x, y', b } from 'm';\n",
        "specifier-order",
    ));
}

#[test]
fn names_that_bind_one_name_never_swap() {
    none(&of_kind(
        "a.ts",
        "export { a as x, b as x } from 'm';\n",
        "specifier-order",
    ));
    none(&of_kind(
        "a.ts",
        "import { x as a } from 'm';\nimport { y as a } from 'n';\n",
        "import-order",
    ));
    none(&of_kind(
        "a.ts",
        "import a, {\n  b,\n} from 'm';\nimport { c as b } from 'n';\nimport d from 'd';\nimport e from 'e';\n",
        "import-order",
    ));
    none(&of_kind(
        "a.ts",
        "export { a as 'x y', b } from 'm';\n",
        "specifier",
    ));
    none(&of_kind(
        "a.ts",
        "export { a as 'x', b as x } from 'm';\n",
        "specifier-order",
    ));
    // An import whose list holds a comment keeps its run in place.
    none(&of_kind(
        "a.ts",
        "import {\n  x as a, // note\n} from 'm';\nimport { y as a } from 'n';\nimport c from 'c';\nimport d from 'd';\n",
        "import-order",
    ));
    // Without a name bound twice, the run moves.
    assert_eq!(
        of_kind(
            "a.ts",
            "import a, {\n  b,\n} from 'm';\nimport { c } from 'n';\nimport d from 'd';\nimport e from 'e';\n",
            "import-order",
        )
        .len(),
        1
    );
}

#[test]
fn two_classes_of_a_jsx_attribute_swap() {
    let text = "export const A = () => <div className=\"flex gap-2\" />;\n";
    assert_eq!(
        of_kind("a.tsx", text, "class-order"),
        ["export const A = () => <div className=\"gap-2 flex\" />;\n"]
    );
}

#[test]
fn the_rules_for_bytes_change_alone_and_together() {
    let text = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n";
    let mutants = mutants_of("x.json", text);
    let endings = mutants
        .iter()
        .find(|m| m.kind == "line-endings")
        .expect("CRLF");
    assert_eq!(endings.bytes, text.replace('\n', "\r\n").into_bytes());
    let mark = mutants
        .iter()
        .find(|m| m.kind == "byte-order-mark")
        .expect("a mark");
    assert!(mark.bytes.starts_with(b"\xef\xbb\xbf"));
    let several = mutants
        .iter()
        .find(|m| m.kind == "several")
        .expect("several");
    assert_eq!(
        several.expect,
        Expect::Named(vec!["byte-order-mark", "key-order", "line-endings"])
    );
}

#[test]
fn no_word_of_a_hyphenated_anchor_changes() {
    let text = "base: &base-config\n  k: 1\n";
    let words = of_kind("a.yaml", text, "word");
    assert!(
        words.iter().all(|m| m.contains("&base-config")),
        "{words:?}"
    );
}

#[test]
fn the_lines_of_a_block_scalar_behind_an_anchor_or_a_tag_stay() {
    none(&of_kind(
        "a.yaml",
        "data: &cfg |\n  name: a\n  port: b\n",
        "key-order",
    ));
    none(&of_kind(
        "a.yaml",
        "data: !!str |\n  # heading\n  name: a\nnext: 1\n",
        "comment-place",
    ));
}

#[test]
fn a_space_doubles_only_inside_a_real_fence() {
    none(&of_kind(
        "a.md",
        "```npm i``` is the command.\n\nSome prose here.\n",
        "fence",
    ));
    let item = "- item\n  ```\n  code\n- next and more\n\nText here.\n";
    let fences = of_kind("a.md", item, "fence");
    assert!(
        fences.iter().all(|m| m.contains("- next and more")),
        "{fences:?}"
    );
}

#[test]
fn a_comment_of_toml_inside_a_string_stays() {
    let text = "s = \"\"\"\nx\n# end\"\"\"\nname = \"x\"\n# c\nv = 1\n";
    none(&of_kind("a.toml", text, "comment-place"));
}

#[test]
fn no_key_of_front_matter_moves_inside_a_quoted_scalar() {
    let text = "---\ntitle: \"A long\n  summary: x\n  tags: y\n  end\"\n---\n\nText.\n";
    none(&of_kind("a.md", text, "key-order"));
}

#[test]
fn no_key_of_json_moves_in_an_object_with_a_duplicate_key() {
    let text = "{\n  \"x\": 0,\n  \"a\": 1,\n  \"b\": 2,\n  \"x\": 3\n}\n";
    none(&of_kind("a.json", text, "key-order"));
}

#[test]
fn no_class_of_jsx_text_moves() {
    let text =
        "export const A = () => (\n  <p>\n    Use the class=\"flex gap-2\" attribute\n  </p>\n);\n";
    none(&of_kind("a.tsx", text, "class-order"));
}

#[test]
fn a_toml_array_that_opens_on_a_pair_s_line_is_no_pair() {
    none(&of_kind(
        "a.toml",
        "a = 1\nb = [\"]\",\n  \"x\",\n]\n",
        "key-order",
    ));
    none(&of_kind(
        "a.toml",
        "m = [\n  [1, 2],\n  [3, 4]\n]\n",
        "table",
    ));
}

#[test]
fn two_spellings_of_one_value_never_swap() {
    none(&of_kind("a.yaml", "x:\n  - true\n  - True\n", "order"));
    none(&of_kind("a.yaml", "x:\n  - ~\n  - null\n", "order"));
    none(&of_kind("a.toml", "a = [\n  1_000,\n  1000,\n]\n", "order"));
    none(&of_kind("a.toml", "a = [\n  0x10,\n  16,\n]\n", "order"));
    none(&of_kind("a.md", "- a &amp; b\n- a & b\n", "order"));
}

#[test]
fn a_directive_of_yaml_is_added_before_the_first_document() {
    assert_eq!(
        of_kind("a.yaml", "# c\na: 1\n", "directive"),
        ["# c\n%MUTANT x\n---\na: 1\n"]
    );
    assert_eq!(
        of_kind("a.yaml", "\u{feff}--- |\n  a\n", "directive"),
        ["\u{feff}%MUTANT x\n--- |\n  a\n"]
    );
    none(&of_kind("a.yaml", "# only\n", "directive"));
    let changed = of_kind("a.yaml", "%FOO a\n---\nb: 1\n", "directive");
    assert_eq!(changed.len(), 1);
    assert!(
        [
            "%MUTANT x\n%FOO a\n---\nb: 1\n",
            "---\nb: 1\n",
            "%XFOO a\n---\nb: 1\n"
        ]
        .contains(&changed[0].as_str()),
        "{changed:?}"
    );
}

#[test]
fn a_directive_after_a_byte_order_mark_is_removed_or_renamed_after_it() {
    let changed = of_kind("a.yaml", "\u{feff}%FOO a\n---\nb: 1\n", "directive");
    assert_eq!(changed.len(), 1);
    assert!(
        [
            "\u{feff}%MUTANT x\n%FOO a\n---\nb: 1\n",
            "\u{feff}---\nb: 1\n",
            "\u{feff}%XFOO a\n---\nb: 1\n"
        ]
        .contains(&changed[0].as_str()),
        "{changed:?}"
    );
}
