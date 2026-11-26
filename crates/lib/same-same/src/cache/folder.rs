//! The folder cache: a store that keeps the entries of a cache in a folder
//! that the caller names, shared by every process that names it.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, RwLock},
    time::Duration,
};

use crate::{
    Format, Named,
    cache::{Entry, Key, Store},
    reader::{self, FenceFormats},
};

mod files;
mod merge;

use files::{ARRANGEMENTS, CANNOT, HUNG, MEANING, NORMALISED, Reader, Record, SegmentWriter};
use merge::MergeOptions;

/// The named things whose arrangements an entry keeps, in the order of
/// `Named`: all but those that the comparer reads from the text's bytes.
fn slots() -> impl Iterator<Item = Named> {
    Named::ALL.iter().copied().filter(|named| {
        !matches!(
            named,
            Named::LineEndings | Named::ByteOrderMark | Named::RegionIndent
        )
    })
}

// A named thing beyond the slots of an entry needs a new layout of the files,
// in a subfolder of its own.
const _: () = assert!(Named::COUNT - 3 <= ARRANGEMENTS);

/// The entries in segments past which a flush tries a merge, where they are
/// also more than a sixteenth of the merged file's.
const MERGE_ENTRIES: u64 = 65_536;
/// The segments past which a flush tries a merge.
const MERGE_SEGMENTS: usize = 64;
/// The age past which a merge deletes a temporary segment that no writer
/// holds.
const STALE_AFTER: Duration = Duration::from_secs(3600);

/// A cache in a folder: what the folder held at its opening, and the entries
/// of this process since its last flush.
pub(crate) struct Folder {
    path: PathBuf,
    state: RwLock<State>,
    pending: Mutex<HashMap<Key, Entry>>,
    known: fn(&Record) -> bool,
}

/// What a store knows of its folder.
enum State {
    /// Not opened since the store's creation or its last flush.
    Closed,
    Open(Reader),
    /// The folder couldn't be created or read, for this reason.
    Failed(String),
}

impl Folder {
    pub(crate) fn new(path: &Path) -> Folder {
        Folder::with_known(path, known)
    }

    /// A store whose merges keep the entries that `known` knows.
    pub(crate) fn with_known(path: &Path, known: fn(&Record) -> bool) -> Folder {
        Folder {
            path: path.to_path_buf(),
            state: RwLock::new(State::Closed),
            pending: Mutex::new(HashMap::new()),
            known,
        }
    }

    // sokf-implements: CACHE-1_AC-4
    /// Opens the folder where the store hasn't since its creation or its last
    /// flush: creates it where it is missing, and reads it.
    fn open(&self) {
        if !matches!(
            *self.state.read().unwrap_or_else(PoisonError::into_inner),
            State::Closed
        ) {
            return;
        }
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*state, State::Closed) {
            return;
        }
        *state = if let Err(e) = fs::create_dir_all(files::subfolder(&self.path)) {
            State::Failed(why("create", &self.path, &e))
        } else {
            let reader = Reader::open(&self.path);
            if let Some(e) = &reader.fault {
                State::Failed(why("read", &self.path, e))
            } else {
                State::Open(reader)
            }
        };
    }

    // sokf-implements: CACHE-5_AC-1
    /// Tries a merge without waiting, where the segments of the folder hold
    /// more than `MERGE_ENTRIES` entries and more than a sixteenth of the
    /// merged file's, or the folder holds more than `MERGE_SEGMENTS`
    /// segments. A merge that fails leaves the segments to a later one.
    fn merge_if_due(&self) {
        let dir = files::subfolder(&self.path);
        let Ok(listing) = files::list(&dir) else {
            return;
        };
        let entries = |path: &Path| {
            fs::metadata(path).map_or(0, |m| {
                m.len().saturating_sub(files::HEADER as u64) / files::SIZE as u64
            })
        };
        let in_segments: u64 = listing.segments.iter().map(|path| entries(path)).sum();
        let merged = listing.merged.last().map_or(0, |(_, path)| {
            fs::metadata(path).map_or(0, |m| {
                m.len()
                    .saturating_sub((files::HEADER + files::TABLE) as u64)
                    / files::SIZE as u64
            })
        });
        let due = (in_segments > MERGE_ENTRIES && in_segments > merged / 16)
            || listing.segments.len() > MERGE_SEGMENTS;
        if due {
            let options = MergeOptions {
                known: self.known,
                stale_after: STALE_AFTER,
            };
            let _ = merge::merge(&self.path, options);
        }
    }
}

/// The reason of a fault of the folder, for the note `CacheFailed`.
fn why(what: &str, path: &Path, error: &io::Error) -> String {
    format!("failed to {what} the folder `{}`: {error}", path.display())
}

impl Store for Folder {
    // sokf-implements: CACHE-1_AC-2
    // sokf-implements: CACHE-1_AC-3
    fn get(&self, key: &Key) -> Result<Option<Entry>, String> {
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = pending.get(key) {
            return Ok(Some(*entry));
        }
        drop(pending);
        self.open();
        match &*self.state.read().unwrap_or_else(PoisonError::into_inner) {
            State::Open(reader) => match reader.get(&key.0) {
                Ok(record) => Ok(record.and_then(|record| entry_of(&record))),
                Err(e) => Err(why("read", &self.path, &e)),
            },
            State::Failed(why) => Err(why.clone()),
            State::Closed => Ok(None),
        }
    }

    fn put(&self, key: Key, entry: Entry) -> Result<(), String> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.insert(key, entry);
        Ok(())
    }

    // sokf-implements: CACHE-2_AC-2
    fn flush(&self) -> io::Result<()> {
        // The entries stay with the process until the folder that holds them
        // is opened again, so that a lookup during the write finds them, and
        // where the write fails, the answers of the comparers stay as they
        // were and a later flush can try again.
        let written = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if written.is_empty() {
            *self.state.write().unwrap_or_else(PoisonError::into_inner) = State::Closed;
            return Ok(());
        }
        let records: Vec<Record> = written
            .iter()
            .map(|(key, entry)| record_of(*key, entry))
            .collect();
        SegmentWriter::new(&self.path).flush(&records)?;
        *self.state.write().unwrap_or_else(PoisonError::into_inner) = State::Closed;
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|key, entry| written.get(key) != Some(entry));
        drop(pending);
        self.merge_if_due();
        Ok(())
    }
}

// sokf-implements: CACHE-6_AC-1
/// The record of an entry. An absent arrangement is 0, and a present one
/// whose 64 bits are 0 is written as 1, which can read a named thing as
/// changed but as the same only by a collision of 64 bits.
fn record_of(key: Key, entry: &Entry) -> Record {
    let mut record = Record {
        key: key.0,
        value: [0; 16],
        arrangements: [0; ARRANGEMENTS],
        kind: 0,
        format: 0,
        rules: 0,
    };
    match *entry {
        Entry::Meaning {
            format,
            rules,
            value,
            arrangements,
        } => {
            record.kind = MEANING;
            record.format = u8::try_from(format.index()).expect("fewer than 256 formats");
            record.rules = rules;
            record.value = value;
            for (slot, named) in record.arrangements.iter_mut().zip(slots()) {
                *slot = arrangements[named.index()].map_or(0, |a| u64::from_le_bytes(a).max(1));
            }
        }
        Entry::Normalised { value } => {
            record.kind = NORMALISED;
            record.value = value;
        }
        Entry::Cannot => record.kind = CANNOT,
        Entry::Hung { limit } => {
            record.kind = HUNG;
            // Rounded down, so that a limit read back is never longer than
            // the one at which the text hung.
            record.arrangements[0] = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        }
    }
    record
}

/// The entry of a record, or none for a record of a kind or a format that
/// this release doesn't know.
fn entry_of(record: &Record) -> Option<Entry> {
    Some(match record.kind {
        MEANING => {
            let format = *Format::ALL.get(usize::from(record.format))?;
            let mut arrangements = [None; Named::COUNT];
            let mut slots_used = 0;
            for (slot, named) in record.arrangements.iter().zip(slots()) {
                arrangements[named.index()] = (*slot != 0).then(|| slot.to_le_bytes());
                slots_used += 1;
            }
            // A slot of a named thing that this release doesn't know.
            if record.arrangements[slots_used..]
                .iter()
                .any(|slot| *slot != 0)
            {
                return None;
            }
            Entry::Meaning {
                format,
                rules: record.rules,
                value: record.value,
                arrangements,
            }
        }
        NORMALISED => Entry::Normalised {
            value: record.value,
        },
        CANNOT => Entry::Cannot,
        HUNG => Entry::Hung {
            limit: Duration::from_millis(record.arrangements[0]),
        },
        _ => return None,
    })
}

// sokf-implements: CACHE-5_AC-4
/// Whether this build knows a record: of a kind that it knows and, by
/// meaning, of a format that it doesn't compile or that it compiles at the
/// record's rules version.
fn known(record: &Record) -> bool {
    match record.kind {
        MEANING => Format::ALL
            .get(usize::from(record.format))
            .is_some_and(|format| {
                reader::reader(*format).is_none_or(|reader| {
                    reader.rules(FenceFormats::default()).version() == record.rules
                })
            }),
        NORMALISED | CANNOT | HUNG => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
