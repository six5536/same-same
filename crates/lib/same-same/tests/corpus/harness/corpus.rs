//! A corpus on disk: its originals with the manifest that lists them, the runs of
//! the formatters with the named things that each can cause, the re-layouts that
//! each run made, and the limits.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The stable names of the named things, in the order of the library's `Named`.
pub const NAMED: [&str; 7] = [
    "key-order",
    "comment-place",
    "import-order",
    "line-endings",
    "byte-order-mark",
    "class-order",
    "yaml11-value",
];

/// The family of formats that a file belongs to, by its name, as the formatters
/// and the library's features group them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    Markdown,
    Json,
    Toml,
    Yaml,
    Script,
}

impl Family {
    /// The family of a file by its last component, or none.
    pub fn of(path: &str) -> Option<Family> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        match ext {
            "md" | "markdown" => Some(Family::Markdown),
            "json" | "jsonc" => Some(Family::Json),
            "toml" => Some(Family::Toml),
            "yaml" | "yml" => Some(Family::Yaml),
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => Some(Family::Script),
            _ if name == "Cargo.lock" => Some(Family::Toml),
            _ => None,
        }
    }

    /// The tag of the family in `runs.tsv`.
    pub fn tag(self) -> &'static str {
        match self {
            Family::Markdown => "md",
            Family::Json => "json",
            Family::Toml => "toml",
            Family::Yaml => "yaml",
            Family::Script => "js",
        }
    }

    /// The cargo feature of the library that compiles the family's reader.
    pub fn feature(self) -> &'static str {
        match self {
            Family::Markdown => "markdown",
            Family::Json => "json",
            Family::Toml => "toml",
            Family::Yaml => "yaml",
            Family::Script => "javascript",
        }
    }
}

/// One original, by its path inside `orig/`.
pub struct Original {
    pub path: String,
    pub bytes: Vec<u8>,
    pub family: Family,
}

/// One run of a formatter, as `runs.tsv` gives it.
pub struct Run {
    pub name: String,
    pub families: Vec<String>,
    /// The named things that the run's re-layouts can differ in.
    pub allow: Vec<String>,
}

/// A pair that a run re-lays and the library can't call the same, as
/// `limits.tsv` gives it: `limit` for a false difference that a design states,
/// `changed` where the formatter changed the meaning.
pub struct Limit {
    pub run: String,
    pub pattern: String,
    pub changed: bool,
    pub reason: String,
}

/// One re-layout of an original.
pub struct Relayout {
    pub run: usize,
    pub bytes: Vec<u8>,
}

pub struct Corpus {
    pub name: String,
    pub root: PathBuf,
    pub originals: Vec<Original>,
    pub runs: Vec<Run>,
    pub limits: Vec<Limit>,
}

/// The folder that holds every corpus.
pub fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("corpus")
}

/// The rows of a file of tab-separated values, without its header, blank lines
/// and lines that start with `#`, each with `columns` cells.
pub fn rows(path: &Path, columns: usize) -> Vec<Vec<String>> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
        .skip(1)
        .map(|(index, line)| {
            let cells: Vec<String> = line.split('\t').map(str::to_owned).collect();
            assert!(
                cells.len() == columns && cells.iter().all(|cell| !cell.is_empty()),
                "{}:{}: expected {columns} cells",
                path.display(),
                index + 1
            );
            cells
        })
        .collect()
}

/// Every file under `root`, by its path from `root` with `/` between its parts,
/// sorted.
pub fn files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("a folder entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("a path under the root");
                let parts: Vec<_> = relative.iter().map(|part| part.to_string_lossy()).collect();
                found.push(parts.join("/"));
            }
        }
    }
    found.sort();
    found
}

/// Whether `path` matches `pattern`, in which `**/` matches any number of
/// folders and `*` anything but a slash.
pub fn matches(pattern: &str, path: &str) -> bool {
    glob(pattern.as_bytes(), path.as_bytes())
}

fn glob(pattern: &[u8], path: &[u8]) -> bool {
    if let Some(rest) = pattern.strip_prefix(b"**/") {
        return glob(rest, path)
            || path
                .iter()
                .enumerate()
                .any(|(at, &byte)| byte == b'/' && glob(rest, &path[at + 1..]));
    }
    match pattern.split_first() {
        None => path.is_empty(),
        Some((b'*', rest)) => (0..=path.len())
            .take_while(|&end| !path[..end].contains(&b'/'))
            .any(|end| glob(rest, &path[end..])),
        Some((&byte, rest)) => path.first() == Some(&byte) && glob(rest, &path[1..]),
    }
}

impl Corpus {
    /// The corpus in the folder `name`, with its originals in the order of the
    /// manifest.
    pub fn load(name: &str) -> Corpus {
        let root = folder().join(name);
        let originals = rows(&root.join("manifest.tsv"), 5)
            .into_iter()
            .map(|row| {
                let path = row[0].clone();
                let bytes = fs::read(root.join("orig").join(&path))
                    .unwrap_or_else(|e| panic!("{name}/orig/{path}: {e}"));
                let family = Family::of(&path)
                    .unwrap_or_else(|| panic!("{name}/orig/{path}: no format reads this name"));
                Original {
                    path,
                    bytes,
                    family,
                }
            })
            .collect();
        let runs = rows(&folder().join("runs").join("runs.tsv"), 4)
            .into_iter()
            .map(|row| Run {
                name: row[0].clone(),
                families: row[2].split(' ').map(str::to_owned).collect(),
                allow: row[3].split(' ').map(str::to_owned).collect(),
            })
            .collect();
        let limits = rows(&root.join("limits.tsv"), 4)
            .into_iter()
            .map(|row| {
                assert!(
                    row[2] == "limit" || row[2] == "changed",
                    "{name}/limits.tsv: the kind of {} {} is limit or changed, not {}",
                    row[0],
                    row[1],
                    row[2]
                );
                Limit {
                    run: row[0].clone(),
                    pattern: row[1].clone(),
                    changed: row[2] == "changed",
                    reason: row[3].clone(),
                }
            })
            .collect();
        Corpus {
            name: name.to_owned(),
            root,
            originals,
            runs,
            limits,
        }
    }

    /// The re-layouts of an original, one for each run that changed it.
    pub fn relayouts(&self, original: &Original) -> Vec<Relayout> {
        self.runs
            .iter()
            .enumerate()
            .filter_map(|(run, r)| {
                let path = self.root.join("relaid").join(&r.name).join(&original.path);
                fs::read(path).ok().map(|bytes| Relayout { run, bytes })
            })
            .collect()
    }

    /// The limit that lists the re-layout of `path` by `run`, if any.
    pub fn limit(&self, run: &str, path: &str) -> Option<&Limit> {
        self.limits
            .iter()
            .find(|limit| limit.run == run && matches(&limit.pattern, path))
    }
}
