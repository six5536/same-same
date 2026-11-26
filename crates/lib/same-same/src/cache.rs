//! The cache of fingerprints, and the memory cache that a comparer has where
//! the caller names no folder.

use std::{
    collections::HashMap,
    fmt, io,
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use crate::{Format, Named, NormaliserId, NormaliserSource, Rules, input::Mark};

#[cfg(feature = "cache")]
mod folder;

// sokf:begin cache
/// Where fingerprints are kept between comparisons.
#[derive(Clone)]
pub struct Cache {
    store: Arc<dyn Store>,
}

impl Cache {
    /// In memory, for the life of the comparer, with at most 50,000 entries,
    /// about 7 MB; the cache that a comparer has by default.
    pub fn memory() -> Cache {
        Cache::memory_of(MEMORY_ENTRIES)
    }

    /// In memory, for the life of the comparer, with at most `entries`
    /// entries; a text whose entry the limit dropped is read again where a
    /// later comparison needs it, and a configured formatter's lasting
    /// failure or hang that it dropped runs the formatter again, a hang for
    /// its whole limit.
    pub fn memory_of(entries: usize) -> Cache {
        Cache {
            store: Arc::new(Memory::new(entries)),
        }
    }

    /// No cache: each comparison reads each text again, and runs a
    /// configured formatter again on a text that it failed or hung on.
    pub fn none() -> Cache {
        Cache::memory_of(0)
    }
}
// sokf:end cache

// sokf:begin folder
impl Cache {
    /// In a folder that is the library's alone, which the library creates
    /// where it is missing. A fault never fails it: the cache then reads as
    /// empty, and each answer that looked the folder up gains the note
    /// `CacheFailed`.
    #[cfg(feature = "cache")]
    pub fn folder(path: &std::path::Path) -> Cache {
        Cache {
            store: Arc::new(folder::Folder::new(path)),
        }
    }
}
// sokf:end folder

// sokf:begin flush
impl Cache {
    /// Writes the new entries of this process to a new file of its own. Its
    /// error is for the caller to report, and never fails a comparison.
    pub fn flush(&self) -> io::Result<()> {
        self.store.flush()
    }
}
// sokf:end flush

// sokf:begin store
/// A place that keeps the entries of a cache: the memory, or a folder. A
/// fault gives its reason, which the comparer adds to the answer as the note
/// `CacheFailed`, and never fails a comparison.
pub(crate) trait Store: Send + Sync {
    /// The entry of a key, or none.
    fn get(&self, key: &Key) -> Result<Option<Entry>, String>;

    /// Keeps the entry of a key.
    fn put(&self, key: Key, entry: Entry) -> Result<(), String>;

    /// Writes the entries kept since the last flush where the store keeps
    /// them in a folder, and nothing otherwise.
    fn flush(&self) -> io::Result<()> {
        Ok(())
    }
}

/// The key of one text read by one method: 128 bits of BLAKE3 over each part
/// that shapes the text's fingerprint, each with its length before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key(pub [u8; 16]);

/// What the cache keeps of one text read by one method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A fingerprint by meaning: the format and the version of its rules,
    /// its value, and the arrangements of its named things by the index of
    /// each in `Named`, without those of line endings, the byte order mark
    /// and `region-indent`, which the text's bytes give.
    Meaning {
        format: Format,
        rules: u16,
        value: [u8; 16],
        arrangements: [Option<[u8; 8]>; Named::COUNT],
    },
    /// The hash of a normaliser's output for the text.
    Normalised { value: [u8; 16] },
    /// A normaliser fails on the text for good.
    #[cfg_attr(
        not(any(test, feature = "cache", feature = "command")),
        expect(dead_code, reason = "the folder reads it, and the runner keeps it")
    )]
    Cannot,
    /// A normaliser ran past its limit on the text alone.
    #[cfg_attr(
        not(any(test, feature = "cache", feature = "command")),
        expect(dead_code, reason = "the folder reads it, and the runner keeps it")
    )]
    Hung { limit: Duration },
}
// sokf:end store

/// The value and the arrangements of an entry by meaning.
pub(crate) type Meaning = ([u8; 16], [Option<[u8; 8]>; Named::COUNT]);

impl Entry {
    // sokf-implements: CACHE-4_AC-6
    // sokf-implements: CACHE-3_AC-2
    /// The value and the arrangements of an entry by meaning of the format
    /// and the rules version of `rules`, or none for any other entry.
    pub(crate) fn by_meaning(&self, rules: &Rules) -> Option<Meaning> {
        match *self {
            Entry::Meaning {
                format,
                rules: version,
                value,
                arrangements,
            } if format == rules.format() && version == rules.version() => {
                Some((value, arrangements))
            }
            _ => None,
        }
    }

    /// The value of an entry of a normalised text, or none for any other
    /// entry.
    pub(crate) fn normalised(&self) -> Option<[u8; 16]> {
        match *self {
            Entry::Normalised { value } => Some(value),
            _ => None,
        }
    }
}

impl Cache {
    /// The entry of a key, or none.
    pub(crate) fn get(&self, key: &Key) -> Result<Option<Entry>, String> {
        self.store.get(key)
    }

    /// Keeps the entry of a key.
    pub(crate) fn put(&self, key: Key, entry: Entry) -> Result<(), String> {
        self.store.put(key, entry)
    }

    /// A cache that keeps its entries in a store of the crate's own.
    #[cfg(test)]
    pub(crate) fn of_store(store: Arc<dyn Store>) -> Cache {
        Cache { store }
    }
}

impl fmt::Debug for Cache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cache").finish_non_exhaustive()
    }
}

/// The scheme of the keys, the first part of each.
const SCHEME: &[u8] = b"ss-cache/1";

// sokf-implements: CACHE-3_AC-1
impl Key {
    /// The key of a text read by meaning: the file name, which is the last
    /// component of the input's name, the tag of the rules, which names the
    /// format, its fence formats and its front matter, the input's mark,
    /// and the bytes as the caller gave them.
    pub(crate) fn meaning(file_name: &str, rules: &str, mark: Mark, bytes: &[u8]) -> Key {
        Key::of(&[
            SCHEME,
            b"meaning",
            file_name.as_bytes(),
            rules.as_bytes(),
            &[mark.byte()],
            bytes,
        ])
    }

    // sokf-implements: CACHE-3_AC-7
    /// The key of a range of a whole file read by meaning, whose answer
    /// depends on the whole file: the file name, the tag of the rules, the
    /// input's mark, the range's lines and the whole file's bytes as the
    /// caller gave them, under a part of its own, so that no key of a whole
    /// text or of a fragment equals it.
    pub(crate) fn range(
        file_name: &str,
        rules: &str,
        mark: Mark,
        bytes: &[u8],
        lines: &Range<u32>,
    ) -> Key {
        Key::of(&[
            SCHEME,
            b"range",
            file_name.as_bytes(),
            rules.as_bytes(),
            &[mark.byte()],
            &lines.start.to_le_bytes(),
            &lines.end.to_le_bytes(),
            bytes,
        ])
    }

    // sokf-implements: CACHE-3_AC-3
    /// The key of a text read through a normaliser: where the normaliser
    /// comes from, its name, version and settings, the file name, how the
    /// input's bytes are read, the byte of its mark or of a range whose
    /// region starts with U+FEFF, and the bytes as the caller gave them.
    pub(crate) fn normaliser(
        identity: &Identity,
        file_name: &str,
        reading: u8,
        bytes: &[u8],
    ) -> Key {
        let configured;
        let source: &[u8] = match identity.source {
            NormaliserSource::Command => b"command",
            NormaliserSource::Formatter(settings) => {
                configured = format!("formatter {settings}");
                configured.as_bytes()
            }
            NormaliserSource::Passed => b"passed",
            NormaliserSource::Detected => b"detected",
        };
        let optional = |part: Option<&[u8]>| -> Vec<u8> {
            part.map_or_else(Vec::new, |part| {
                let mut out = vec![1];
                out.extend_from_slice(part);
                out
            })
        };
        let id = &identity.id;
        Key::of(&[
            SCHEME,
            b"normaliser",
            source,
            id.name.as_bytes(),
            &optional(id.version.as_deref().map(str::as_bytes)),
            &optional(id.settings.as_deref().map(str::as_bytes)),
            file_name.as_bytes(),
            &[reading],
            bytes,
        ])
    }

    // sokf-implements: CACHE-3_AC-1
    /// The key of the lasting failure or the hang of a text in a run of a
    /// normaliser that tells them from a fault of its environment: the
    /// normaliser's identity, the file name, the fragment mark and the text
    /// after the rules for bytes, which is all that the run got.
    #[cfg(feature = "command")]
    pub(crate) fn request(id: &NormaliserId, file_name: &str, fragment: bool, text: &str) -> Key {
        let optional = |part: Option<&str>| -> Vec<u8> {
            part.map_or_else(Vec::new, |part| [b"1".as_slice(), part.as_bytes()].concat())
        };
        Key::of(&[
            SCHEME,
            b"request",
            id.name.as_bytes(),
            &optional(id.version.as_deref()),
            &optional(id.settings.as_deref()),
            file_name.as_bytes(),
            &[u8::from(fragment)],
            text.as_bytes(),
        ])
    }

    fn of(parts: &[&[u8]]) -> Key {
        let mut hasher = blake3::Hasher::new();
        for part in parts {
            hasher.update(&(part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        let mut key = [0; 16];
        key.copy_from_slice(&hasher.finalize().as_bytes()[..16]);
        Key(key)
    }
}

/// What a normaliser's texts are kept under: its identity and where it
/// comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub id: NormaliserId,
    pub source: NormaliserSource,
}

/// The entries that `Cache::memory` keeps at most: two generations of 25,000
/// entries of about 112 bytes, each in a map of 32,768 slots.
const MEMORY_ENTRIES: usize = 50_000;

// sokf-implements: CMP-15_AC-1
// sokf-implements: CMP-15_AC-2
// sokf-implements: CMP-15_AC-3
// sokf-implements: CMP-15_AC-4
// sokf-implements: CACHE-2_AC-3
/// The entries of a comparer's life, in memory, which writes no file, also
/// at a flush, and keeps at most `limit` entries in two generations: a new
/// entry, and one read from the older generation, go into the newer, and
/// where the newer holds half of the limit the older is dropped and the
/// newer takes its place. A limit of 0 keeps nothing.
///
/// The limit counts keys, and every entry has the same size, so the memory
/// that it holds has a bound too.
struct Memory {
    limit: usize,
    generations: Mutex<Generations>,
}

#[derive(Default)]
struct Generations {
    newer: HashMap<Key, Entry>,
    older: HashMap<Key, Entry>,
}

impl Memory {
    fn new(limit: usize) -> Memory {
        Memory {
            limit,
            generations: Mutex::new(Generations::default()),
        }
    }
}

impl Generations {
    /// Keeps an entry in the newer generation, which holds at most half of
    /// `limit`, and at least one entry, so that the two hold at most `limit`.
    fn keep(&mut self, key: Key, entry: Entry, limit: usize) {
        if limit == 0 {
            return;
        }
        if let Some(kept) = self.newer.get_mut(&key) {
            *kept = entry;
            return;
        }
        self.older.remove(&key);
        let newer = (limit / 2).max(1);
        if self.newer.len() >= newer {
            self.older = std::mem::take(&mut self.newer);
            // A limit of 1 keeps the newest entry alone.
            if self.older.len() + newer > limit {
                self.older.clear();
            }
        }
        self.newer.insert(key, entry);
    }
}

impl Store for Memory {
    fn get(&self, key: &Key) -> Result<Option<Entry>, String> {
        let mut generations = self
            .generations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = generations.newer.get(key) {
            return Ok(Some(*entry));
        }
        let Some(entry) = generations.older.remove(key) else {
            return Ok(None);
        };
        generations.keep(*key, entry, self.limit);
        Ok(Some(entry))
    }

    fn put(&self, key: Key, entry: Entry) -> Result<(), String> {
        let mut generations = self
            .generations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        generations.keep(key, entry, self.limit);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
