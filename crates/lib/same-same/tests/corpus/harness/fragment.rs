//! The fragments of an original: regions of 3 to 15 whole lines cut from it,
//! each against the same region indented as a list item indents the code of
//! a fence, and each mutant of a real change inside a region, cut at the
//! same lines, against the region.
//!
//! The code of each fence of the Markdown originals whose tag names a format
//! of the run is a fragment too, against the same fence of each re-layout
//! that the formatters of the corpus made, and against its own mutants.
//!
//! A region is read as a whole document of its format, so a region that
//! doesn't parse on its own compares by its bytes without its common
//! indentation.
//!
//! Each pair compares too as fragments as written, against the region or
//! the mutant's cut indented by 4 spaces, which must read as the two read as
//! whole texts: at the top level of a Markdown document, 4 spaces make an
//! indented code block.

use crate::harness::{
    corpus::{Corpus, Family, Original},
    lex::{self, Block},
    mutate::{self, Expect, Mutant, Rng},
};

/// The number of regions that the harness cuts from each original.
const REGIONS: usize = 3;

/// The indentation of a list item's content, which a fence in it carries.
const PREFIX: &[u8] = b"   ";

/// The indentation of a fragment as written, which makes an indented code
/// block of a Markdown paragraph.
const WRITTEN: &[u8] = b"    ";

/// A pair of fragments: the region, and its indented copy or the indented
/// cut of a mutant.
pub struct Fragments {
    pub region: Vec<u8>,
    pub other: Vec<u8>,
    /// The same text as `other`, indented by `WRITTEN`, for the fragments
    /// as written.
    pub written: Vec<u8>,
    /// The first line of the region, from 1, and its number of lines.
    pub lines: (usize, usize),
    /// The mutant whose cut `other` is, or none for the indented copy.
    pub mutant: Option<Mutant>,
}

/// The ranges of the lines of a text, each with its line end.
fn lines(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut start = 0;
    bytes
        .split_inclusive(|byte| *byte == b'\n')
        .map(|line| {
            let range = (start, start + line.len());
            start = range.1;
            range
        })
        .collect()
}

/// The lines `first..first + count` of a text, without a byte order mark,
/// which no fence holds.
fn cut(bytes: &[u8], first: usize, count: usize) -> Option<Vec<u8>> {
    let all = lines(bytes);
    let from = all.get(first)?.0;
    let to = all.get(first + count - 1)?.1;
    let region = &bytes[from..to];
    Some(
        region
            .strip_prefix(b"\xEF\xBB\xBF")
            .unwrap_or(region)
            .to_vec(),
    )
}

/// The lines of a text without their leading spaces and tabs.
fn trimmed(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .split(|byte| *byte == b'\n')
        .map(|line| {
            let lead = line
                .iter()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
            &line[lead..]
        })
        .collect()
}

/// Each line of a text that holds anything with `prefix` before it.
fn indent(bytes: &[u8], prefix: &[u8]) -> Vec<u8> {
    let mut indented = Vec::with_capacity(bytes.len() + bytes.len() / 8);
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if !matches!(line, b"\n" | b"\r\n") {
            indented.extend_from_slice(prefix);
        }
        indented.extend_from_slice(line);
    }
    indented
}

/// The fragments of an original and of its mutants, at regions that the
/// original's path seeds.
pub fn fragments(original: &Original, mutants: &[Mutant]) -> Vec<Fragments> {
    let total = lines(&original.bytes).len();
    if total < 3 {
        return Vec::new();
    }
    let mut rng = Rng::new(&format!("{}\0fragment", original.path));
    let mut found = Vec::new();
    for _ in 0..REGIONS {
        let count = 3 + rng.below(13).min(total - 3);
        let first = rng.below(total - count + 1);
        let Some(region) = cut(&original.bytes, first, count) else {
            continue;
        };
        if region.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        found.push(Fragments {
            other: indent(&region, PREFIX),
            written: indent(&region, WRITTEN),
            region: region.clone(),
            lines: (first + 1, count),
            mutant: None,
        });
        for mutant in mutants {
            let inside = (first + 1..=first + count).contains(&mutant.line);
            if mutant.expect != Expect::Changed || !inside || lines(&mutant.bytes).len() != total {
                continue;
            }
            if cuts_fence(original, first, mutant) {
                continue;
            }
            let Some(changed) = cut(&mutant.bytes, first, count) else {
                continue;
            };
            // A change of the indentation of a line can be one that the
            // removal of the common indentation takes away.
            if trimmed(&changed) == trimmed(&region) {
                continue;
            }
            found.push(Fragments {
                region: region.clone(),
                other: indent(&changed, PREFIX),
                written: indent(&changed, WRITTEN),
                lines: (first + 1, count),
                mutant: Some(mutant.clone()),
            });
        }
    }
    found
}

/// Whether a mutant of whitespace inside the code of a Markdown fence lies
/// in a region that starts after the fence's opening line, so that the
/// region reads the code's lines as prose, whose runs of whitespace are
/// layout: the change is a real one in the whole text and none in the
/// region alone.
fn cuts_fence(original: &Original, first: usize, mutant: &Mutant) -> bool {
    if original.family != Family::Markdown || mutant.kind != "fence" {
        return false;
    }
    let text = String::from_utf8_lossy(&original.bytes);
    let all: Vec<&str> = text.lines().collect();
    let kinds = lex::markdown(&all);
    matches!(kinds.get(mutant.line - 1), Some(Block::Fence(open)) if *open < first)
}

/// The code of one fence of a Markdown original, with the same fence of each
/// of its re-layouts and the mutants of the code.
pub struct Fence {
    /// The Markdown original's path, and the line of the fence's opening.
    pub path: String,
    pub line: usize,
    /// The name under which the code compares, such as `fence.jsonc`.
    pub name: &'static str,
    pub code: Vec<u8>,
    /// The code of the same fence in each re-layout, by the run's index,
    /// and whether `limits.tsv` lists the re-layout as a limit.
    pub relaid: Vec<(usize, Vec<u8>, bool)>,
    pub mutants: Vec<Mutant>,
}

/// The code of a fence: the line of its opening, from 1, its name, and its
/// code with the ends of its lines.
type FenceCode = (usize, &'static str, Vec<u8>);

/// The family and the name of the code of a fence by its tag, as the
/// Markdown reader reads fences in their formats.
fn fence_name(tag: &str) -> Option<(Family, &'static str)> {
    Some(match tag {
        "json" | "jsonc" => (Family::Json, "fence.jsonc"),
        "toml" => (Family::Toml, "fence.toml"),
        "yaml" | "yml" => (Family::Yaml, "fence.yaml"),
        "markdown" | "md" => (Family::Markdown, "fence.md"),
        "js" | "javascript" | "mjs" | "cjs" => (Family::Script, "fence.js"),
        "jsx" => (Family::Script, "fence.jsx"),
        "ts" | "typescript" | "mts" | "cts" => (Family::Script, "fence.ts"),
        "tsx" => (Family::Script, "fence.tsx"),
        _ => return None,
    })
}

/// The fences of a Markdown text whose tag names a family of `on`: the line
/// of each opening, its name, and its code with the ends of its lines.
fn fences_of(bytes: &[u8], on: &[Family]) -> Vec<FenceCode> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let ranges = lines(bytes);
    let bare: Vec<&str> = ranges
        .iter()
        .map(|(start, end)| text[*start..*end].trim_end_matches(['\n', '\r']))
        .collect();
    let kinds = lex::markdown(&bare);
    let mut found: Vec<FenceCode> = Vec::new();
    for (at, kind) in kinds.iter().enumerate() {
        if *kind != Block::Marker
            || !matches!(kinds.get(at + 1), Some(Block::Fence(open)) if *open == at)
        {
            continue;
        }
        let Some((family, name)) = fence_name(&lex::fence_tag(bare[at])) else {
            continue;
        };
        if !on.contains(&family) {
            continue;
        }
        let mut code = Vec::new();
        for (line, kind) in kinds.iter().enumerate().skip(at + 1) {
            if *kind != Block::Fence(at) {
                break;
            }
            code.extend_from_slice(&bytes[ranges[line].0..ranges[line].1]);
        }
        found.push((at + 1, name, code));
    }
    found
}

/// The fences of the Markdown originals of a corpus in the families `on`,
/// each with the same fence of each re-layout that `limits.tsv` doesn't list
/// as changed, matched by their order among the fences of one name.
pub fn fences(corpus: &Corpus, on: &[Family]) -> Vec<Fence> {
    let mut found = Vec::new();
    for original in corpus
        .originals
        .iter()
        .filter(|o| o.family == Family::Markdown)
    {
        let own = fences_of(&original.bytes, on);
        if own.is_empty() {
            continue;
        }
        let relaid: Vec<(usize, Vec<FenceCode>, bool)> = corpus
            .relayouts(original)
            .into_iter()
            .filter_map(|r| {
                let limit = corpus.limit(&corpus.runs[r.run].name, &original.path);
                match limit {
                    Some(limit) if limit.changed => None,
                    _ => Some((r.run, fences_of(&r.bytes, on), limit.is_some())),
                }
            })
            .collect();
        for (index, (line, name, code)) in own.iter().enumerate() {
            let nth = own[..index].iter().filter(|(_, n, _)| n == name).count();
            let same = |fences: &[FenceCode]| {
                fences
                    .iter()
                    .filter(|(_, n, _)| n == name)
                    .nth(nth)
                    .map(|(_, _, code)| code.clone())
            };
            let path = format!("{}#{line}/{name}", original.path);
            let mutants = Family::of(name).map_or_else(Vec::new, |family| {
                let mut mutants = mutate::mutants(&Original {
                    path: path.clone(),
                    bytes: code.clone(),
                    family,
                });
                // The code of a fence of Markdown is a fragment, which reads no
                // front matter, so a change of a named thing of the front matter
                // that the mutations see in it is a real change.
                if family == Family::Markdown {
                    for mutant in &mut mutants {
                        if let Expect::Named(named) = &mutant.expect
                            && named
                                .iter()
                                .any(|n| !["line-endings", "byte-order-mark"].contains(n))
                        {
                            mutant.expect = Expect::Changed;
                        }
                    }
                }
                mutants
            });
            found.push(Fence {
                path: original.path.clone(),
                line: *line,
                name,
                code: code.clone(),
                relaid: relaid
                    .iter()
                    .filter_map(|(run, fences, limited)| {
                        same(fences).map(|code| (*run, code, *limited))
                    })
                    .filter(|(_, relaid, _)| relaid != code)
                    .collect(),
                mutants,
            });
        }
    }
    found
}
