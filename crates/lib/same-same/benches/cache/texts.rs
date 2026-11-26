//! The keys of real texts: 128 bits of BLAKE3 over the parts of a key, each
//! with its length before it, and the time that reading and hashing take.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::stats::Times;

/// The scheme of a key, the first of its parts.
const SCHEME: &[u8] = b"ss-cache/1";

/// The key of a text: the scheme, the method, the file name without its
/// folders, the format with the tag of its rules, the fragment mark and the
/// text's bytes.
pub fn key(method: &[u8], name: &[u8], rules: &[u8], fragment: bool, bytes: &[u8]) -> [u8; 16] {
    let mut h = blake3::Hasher::new();
    for part in [SCHEME, method, name, rules, &[u8::from(fragment)], bytes] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    let mut out = [0u8; 16];
    h.finalize_xof().fill(&mut out);
    out
}

/// The format and the tag of its rules for a file name, as the comparison
/// would name them, or the plain bytes.
pub fn rules_of(name: &str) -> &'static [u8] {
    if name.ends_with(".d.ts") || name.ends_with(".d.mts") || name.ends_with(".d.cts") {
        return b"d.ts.3";
    }
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    // The tag form of the comparison's rules, as `Rules::tag` writes it.
    match ext {
        "md" | "markdown" => b"md.3/fm+yaml.3",
        "json" => b"json.2",
        "jsonc" => b"jsonc.2",
        "toml" => b"toml.3",
        "yaml" | "yml" => b"yaml.3",
        "js" | "mjs" | "cjs" => b"js.3",
        "jsx" => b"jsx.3",
        "ts" | "mts" | "cts" => b"ts.3",
        "tsx" => b"tsx.3",
        _ => b"bytes",
    }
}

/// The files under `roots`, without the folders of git, of builds and of
/// packages, at most `limit` of them.
pub fn files(roots: &[PathBuf], limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = roots.to_vec();
    while let Some(dir) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut items: Vec<_> = read.flatten().collect();
        items.sort_by_key(fs::DirEntry::file_name);
        for item in items {
            let name = item.file_name();
            let Ok(kind) = item.file_type() else { continue };
            if kind.is_dir() {
                if !matches!(name.to_str(), Some(".git" | "target" | "node_modules")) {
                    stack.push(item.path());
                }
            } else if kind.is_file() {
                out.push(item.path());
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// What reading and hashing the texts took.
pub struct Hashed {
    pub files: usize,
    pub bytes: u64,
    pub distinct: usize,
    pub read: Duration,
    pub hash: Duration,
    pub per_file: Times,
    pub keys: Vec<[u8; 16]>,
}

/// Reads and keys each of `paths`.
pub fn hash_all(paths: &[PathBuf]) -> Hashed {
    let mut read = Duration::ZERO;
    let mut hash = Duration::ZERO;
    let mut bytes = 0u64;
    let mut per_file = Vec::with_capacity(paths.len());
    let mut keys = Vec::with_capacity(paths.len());
    for path in paths {
        let t = Instant::now();
        let Ok(text) = fs::read(path) else { continue };
        read += t.elapsed();
        let name = file_name(path);
        let t = Instant::now();
        let k = key(b"meaning", name.as_bytes(), rules_of(&name), false, &text);
        let d = t.elapsed();
        hash += d;
        per_file.push(d);
        bytes += text.len() as u64;
        keys.push(k);
    }
    let distinct = keys.iter().collect::<HashSet<_>>().len();
    Hashed {
        files: keys.len(),
        bytes,
        distinct,
        read,
        hash,
        per_file: Times::of(&mut per_file),
        keys,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}
