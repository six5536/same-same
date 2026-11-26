//! The files of a folder cache: the header, the entry of 80 bytes, the
//! listing, the segment writer, the reader, and the rule that joins two
//! entries of one key.
//!
//! A folder holds its files in a subfolder of the format's version, `v1/`:
//! `seg-<time>-<pid>-<random>.ssc` for each segment, the same name with
//! `.tmp` while its writer writes it, `merged-<generation>.ssc` for each
//! merged file, and `merge.lock`, which only a merge takes. Every file
//! begins with a header of 64 bytes in little-endian order. A merged file then
//! holds a fan-out table of 65,536 `u32` counts and its entries sorted by key.
//! A fault of any file reads as a miss.
//!
//! The measurement of the folder cache compiles this file and `merge.rs` as
//! its own modules, so it uses only the standard library.

use std::{
    cmp::Ordering,
    collections::HashMap,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, Hasher},
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

// sokf:begin files
pub(crate) const MAGIC: &[u8; 8] = b"SAMESAME";
/// The version of the format of the files, in the header and in the name of
/// the subfolder.
pub(crate) const FORMAT_VERSION: u16 = 1;
pub(crate) const HEADER: usize = 64;
pub(crate) const FANOUT: usize = 1 << 16;
pub(crate) const TABLE: usize = FANOUT * 4;
/// The size of an entry, as the header holds it.
const SIZE_IN_HEADER: u16 = 80;
/// The size of an entry.
pub(crate) const SIZE: usize = SIZE_IN_HEADER as usize;
const KIND_SEGMENT: u8 = 1;
pub(crate) const KIND_MERGED: u8 = 2;
const SUBFOLDER: &str = "v1";

/// The count of arrangements that an entry holds: those of the named things
/// other than `line-endings` and `byte-order-mark`, which a reader finds in
/// the text's bytes.
pub(crate) const ARRANGEMENTS: usize = 5;

/// The kinds of an entry.
pub(crate) const MEANING: u8 = 1;
pub(crate) const NORMALISED: u8 = 2;
pub(crate) const CANNOT: u8 = 3;
pub(crate) const HUNG: u8 = 4;
// sokf:end files

// sokf:begin record
/// One entry as the files hold it: the key of a text, the fingerprint's value
/// or the hash of the normalised text, the arrangements of its named things,
/// zero where absent, the kind, the format and the version of its rules. A
/// hang keeps its limit in milliseconds in the first arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub key: [u8; 16],
    pub value: [u8; 16],
    pub arrangements: [u64; ARRANGEMENTS],
    pub kind: u8,
    pub format: u8,
    pub rules: u16,
}
// sokf:end record

// sokf-implements: CACHE-8_AC-1
// sokf-implements: design-cache#STORE-1_AC-1
// sokf-implements: CACHE-10_AC-1
impl Record {
    /// Writes the record into `out`, which holds `SIZE` bytes: the key, the
    /// value, the arrangements, the kind, the format, the rules version, and
    /// the check, FNV-1a of 32 bits over the 76 bytes before it, each number
    /// in little-endian order.
    pub(crate) fn encode(&self, out: &mut [u8]) {
        out[0..16].copy_from_slice(&self.key);
        out[16..32].copy_from_slice(&self.value);
        for (i, a) in self.arrangements.iter().enumerate() {
            out[32 + i * 8..40 + i * 8].copy_from_slice(&a.to_le_bytes());
        }
        out[72] = self.kind;
        out[73] = self.format;
        out[74..76].copy_from_slice(&self.rules.to_le_bytes());
        let check = fnv1a(&out[..SIZE - 4]);
        out[SIZE - 4..SIZE].copy_from_slice(&check.to_le_bytes());
    }

    /// Reads the record of `bytes`, which hold `SIZE` bytes, or nothing where
    /// its check fails.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Record> {
        if u32::from_le_bytes(word(&bytes[SIZE - 4..SIZE])) != fnv1a(&bytes[..SIZE - 4]) {
            return None;
        }
        let mut arrangements = [0u64; ARRANGEMENTS];
        for (i, a) in arrangements.iter_mut().enumerate() {
            *a = u64::from_le_bytes(dword(&bytes[32 + i * 8..40 + i * 8]));
        }
        Some(Record {
            key: half(&bytes[0..16]),
            value: half(&bytes[16..32]),
            arrangements,
            kind: bytes[72],
            format: bytes[73],
            rules: u16::from_le_bytes([bytes[74], bytes[75]]),
        })
    }
}

/// What a key reads as where several entries hold it: one entry, or no
/// answer where two of them give different answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Entry(Record),
    Conflict,
}

/// The classes of the rule of two entries of one key, from the weakest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Hung,
    Cannot,
    Answer,
    /// A kind that this release doesn't know.
    Other,
}

fn class(record: &Record) -> Class {
    match record.kind {
        MEANING | NORMALISED => Class::Answer,
        CANNOT => Class::Cannot,
        HUNG => Class::Hung,
        _ => Class::Other,
    }
}

impl Slot {
    // sokf-implements: CACHE-4_AC-5
    // sokf-implements: CACHE_P-3
    // sokf-implements: design-cache#STORE-1_AC-2
    /// Joins what two sources say of one key: an answer wins over a lasting
    /// failure, a failure over a hang, the longer limit over the shorter,
    /// and two different answers, or an entry of a kind that the release
    /// doesn't know beside another entry, give no answer. The join ignores
    /// the order of its sides and of the writes, so every reader and every
    /// merge reads one key alike.
    pub(crate) fn join(self, other: Slot) -> Slot {
        let (Slot::Entry(a), Slot::Entry(b)) = (self, other) else {
            return Slot::Conflict;
        };
        if a == b {
            return self;
        }
        match (class(&a), class(&b)) {
            (Class::Answer, Class::Answer) | (Class::Other, _) | (_, Class::Other) => {
                Slot::Conflict
            }
            (x, y) if x != y => Slot::Entry(if x > y { a } else { b }),
            // Two hangs, or two failures: the longer limit, then any order
            // of the bytes that doesn't depend on the order of the sides.
            _ => Slot::Entry(if order(&a, &b) == Ordering::Greater {
                a
            } else {
                b
            }),
        }
    }

    /// The entry that answers, or none.
    pub(crate) fn entry(self) -> Option<Record> {
        match self {
            Slot::Entry(record) => Some(record),
            Slot::Conflict => None,
        }
    }
}

/// An order of two records of one class: by the first arrangement, which
/// holds a hang's limit, and then by the rest.
fn order(a: &Record, b: &Record) -> Ordering {
    let of = |r: &Record| (r.arrangements, r.value, r.kind, r.format, r.rules);
    of(a).cmp(&of(b))
}

fn word(b: &[u8]) -> [u8; 4] {
    b.try_into().expect("4 bytes")
}

fn dword(b: &[u8]) -> [u8; 8] {
    b.try_into().expect("8 bytes")
}

fn half(b: &[u8]) -> [u8; 16] {
    b.try_into().expect("16 bytes")
}

/// FNV-1a of 32 bits, the check of an entry.
pub(crate) fn fnv1a(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for &b in bytes {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// The header of a file of `kind` with `count` entries.
pub(crate) fn header(kind: u8, count: u64) -> [u8; HEADER] {
    let mut h = [0u8; HEADER];
    h[0..8].copy_from_slice(MAGIC);
    h[8..10].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    h[10..12].copy_from_slice(&SIZE_IN_HEADER.to_le_bytes());
    h[12] = kind;
    h[16..24].copy_from_slice(&count.to_le_bytes());
    h
}

// sokf-implements: CACHE-4_AC-4
/// The kind and the count of a header, or nothing for a file of another
/// format, version or size of an entry.
fn parse_header(h: &[u8]) -> Option<(u8, u64)> {
    if h.len() < HEADER || &h[0..8] != MAGIC {
        return None;
    }
    let version = u16::from_le_bytes([h[8], h[9]]);
    let size = u16::from_le_bytes([h[10], h[11]]);
    if version != FORMAT_VERSION || size != SIZE_IN_HEADER {
        return None;
    }
    Some((h[12], u64::from_le_bytes(dword(&h[16..24]))))
}

// sokf-implements: CACHE-1_AC-1
/// The subfolder of the format's version in the folder `folder`, which holds
/// every file that the cache writes.
pub(crate) fn subfolder(folder: &Path) -> PathBuf {
    folder.join(SUBFOLDER)
}

/// A random number from the standard library's random seed of a hash map.
pub(crate) fn random_u64() -> u64 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.finish()
}

/// The files of a subfolder, by kind, each list sorted.
#[derive(Default)]
pub(crate) struct Listing {
    pub merged: Vec<(u64, PathBuf)>,
    pub segments: Vec<PathBuf>,
    pub segment_temps: Vec<PathBuf>,
    pub merged_temps: Vec<PathBuf>,
}

/// The files of the subfolder `dir`, by kind; a subfolder that doesn't exist
/// holds none.
pub(crate) fn list(dir: &Path) -> io::Result<Listing> {
    let mut out = Listing::default();
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        let path = item.path();
        let extension = Path::new(&name).extension().and_then(|e| e.to_str());
        if let Some(g) = name
            .strip_prefix("merged-")
            .and_then(|n| n.strip_suffix(".ssc"))
        {
            if let Ok(g) = g.parse::<u64>() {
                out.merged.push((g, path));
            }
        } else if name.starts_with("merged-") && extension == Some("tmp") {
            out.merged_temps.push(path);
        } else if name.starts_with("seg-") && extension == Some("ssc") {
            out.segments.push(path);
        } else if name.starts_with("seg-") && extension == Some("tmp") {
            out.segment_temps.push(path);
        }
    }
    out.merged.sort();
    out.segments.sort();
    out.segment_temps.sort();
    out.merged_temps.sort();
    Ok(out)
}

// sokf-implements: CACHE-4_AC-2
/// Reads all of `buf` at `offset`, with one positioned read where the system
/// gives it whole.
pub(crate) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < buf.len() {
            let n = std::os::windows::fs::FileExt::seek_read(
                file,
                &mut buf[done..],
                offset + done as u64,
            )?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(())
    }
}

/// The writer of one process's segments, a new one for each flush.
pub(crate) struct SegmentWriter {
    dir: PathBuf,
    buf: Vec<u8>,
}

impl SegmentWriter {
    pub(crate) fn new(folder: &Path) -> SegmentWriter {
        SegmentWriter {
            dir: subfolder(folder),
            buf: Vec::new(),
        }
    }

    /// Writes `records` in a segment of their own, in one write after the
    /// header.
    pub(crate) fn flush(&mut self, records: &[Record]) -> io::Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        self.encode(records);
        self.write_encoded()
    }

    /// Encodes `records` for the next `write_encoded`.
    pub(crate) fn encode(&mut self, records: &[Record]) {
        self.buf.resize(records.len() * SIZE, 0);
        for (r, out) in records.iter().zip(self.buf.as_chunks_mut::<SIZE>().0) {
            r.encode(out);
        }
    }

    // sokf-implements: CACHE-2_AC-1
    /// Writes the records that `encode` encoded to a new segment: created
    /// under a temporary name, locked, written, unlocked and closed, and only
    /// then renamed, so that a reader and a merge see only whole, unlocked
    /// segments, and no merge takes one before its writer holds its lock.
    pub(crate) fn write_encoded(&mut self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        // The time comes first, zero-padded, so that the names of segments
        // sort in the order of their creation.
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let stem = format!(
            "seg-{nanos:020}-{}-{:016x}",
            std::process::id(),
            random_u64()
        );
        let temp = self.dir.join(format!("{stem}.tmp"));
        let mut file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&temp)?;
        file.lock()?;
        file.write_all(&header(KIND_SEGMENT, 0))?;
        file.write_all(&self.buf)?;
        // Unlocked and closed before the rename, so that no reader on
        // Windows, whose locks are mandatory, meets a segment that is locked,
        // and no handle stands in the way of the rename.
        file.unlock()?;
        drop(file);
        fs::rename(&temp, temp.with_extension("ssc"))
    }
}

// sokf-implements: CACHE-4_AC-3
/// The records of a segment's bytes, and the count of entries that it
/// skipped as torn or damaged, or nothing for a file of another format.
pub(crate) fn parse_segment(bytes: &[u8]) -> Option<(Vec<Record>, usize)> {
    let Some((KIND_SEGMENT, _)) = parse_header(bytes) else {
        return None;
    };
    let body = &bytes[HEADER..];
    let (chunks, torn) = body.as_chunks::<SIZE>();
    let mut bad = usize::from(!torn.is_empty());
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        match Record::decode(chunk) {
            Some(r) => out.push(r),
            None => bad += 1,
        }
    }
    Some((out, bad))
}

/// A hasher for keys that are themselves uniform hashes: it takes the first
/// eight bytes of the key.
#[derive(Default, Clone, Copy)]
pub(crate) struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for (i, b) in bytes.iter().take(8).enumerate() {
            self.0 ^= u64::from(*b) << (i * 8);
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct KeyHash;

impl BuildHasher for KeyHash {
    type Hasher = KeyHasher;

    fn build_hasher(&self) -> KeyHasher {
        KeyHasher(0)
    }
}

/// What a reader found when it opened the folder.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct OpenStats {
    pub merged_generation: u64,
    pub merged_entries: u64,
    pub segments: usize,
    pub segment_entries: usize,
    pub bad: usize,
    /// Segments that the reader couldn't read.
    pub unreadable: usize,
    /// Files that a merge deleted between the listing and the opening.
    pub vanished: usize,
    /// The generation of the newest merged file that the listing held,
    /// whether or not the reader could read it.
    pub listed_generation: u64,
}

/// The newest merged file of a reader: its handle and its fan-out table.
pub(crate) struct Merged {
    file: File,
    fan: Vec<u32>,
}

/// A reader of the folder: the newest merged file's table, and every segment
/// whole in a map.
pub(crate) struct Reader {
    merged: Option<Merged>,
    recent: HashMap<[u8; 16], Slot, KeyHash>,
    pub stats: OpenStats,
    /// The fault that kept the reader from the folder, where one did.
    pub fault: Option<io::Error>,
}

/// The newest merged file's handle, table and count, or nothing for a file of
/// another format.
pub(crate) fn open_merged(path: &Path) -> io::Result<Option<(Merged, u64)>> {
    let file = File::open(path)?;
    let mut head = vec![0u8; HEADER + TABLE];
    // A short file is of another format, and any other fault of the read is
    // the caller's to see.
    match read_at(&file, &mut head, 0) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let Some((KIND_MERGED, count)) = parse_header(&head) else {
        return Ok(None);
    };
    let length = file.metadata()?.len();
    let whole = count
        .checked_mul(SIZE as u64)
        .and_then(|b| b.checked_add((HEADER + TABLE) as u64));
    if Some(length) != whole {
        return Ok(None);
    }
    let fan: Vec<u32> = head[HEADER..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    if !table_is_whole(&fan, count) {
        return Ok(None);
    }
    Ok(Some((Merged { file, fan }, count)))
}

/// Whether the counts of a fan-out table run up to `count` without falling,
/// so that no bucket reaches past the file.
pub(crate) fn table_is_whole(fan: &[u32], count: u64) -> bool {
    fan.windows(2).all(|w| w[0] <= w[1]) && fan.last().is_some_and(|&last| u64::from(last) == count)
}

impl Reader {
    // sokf-implements: CACHE-4_AC-1
    /// Opens the folder `folder`. It never fails: a fault leaves the reader
    /// with fewer entries, and the fault that kept it from the folder.
    pub(crate) fn open(folder: &Path) -> Reader {
        // A merge that deletes a segment between the listing and its read
        // has written its entries into a newer merged file, so the reader
        // lists the folder again. A listing isn't atomic either, so a merged
        // file newer than the one read sends the reader round again too. On
        // Windows a merge holds a segment's lock for a moment, in which the
        // segment can't be read, so a segment that the reader couldn't read
        // sends it round again as well.
        let dir = subfolder(folder);
        let newer = |r: &Reader| {
            list(&dir).is_ok_and(|listing| {
                listing
                    .merged
                    .last()
                    .is_some_and(|(g, _)| *g > r.stats.listed_generation)
            })
        };
        let mut vanished = 0;
        let mut reader = Reader::open_once(&dir);
        for _ in 0..2 {
            let again = reader.stats.vanished > 0 || reader.stats.unreadable > 0 || newer(&reader);
            if reader.fault.is_some() || !again {
                break;
            }
            vanished += reader.stats.vanished;
            let next = Reader::open_once(&dir);
            // A retry that fails keeps what the first opening read.
            if next.fault.is_some() {
                break;
            }
            reader = next;
        }
        reader.stats.vanished += vanished;
        reader
    }

    fn open_once(dir: &Path) -> Reader {
        let mut stats = OpenStats::default();
        let mut merged = None;
        let mut recent = HashMap::with_hasher(KeyHash);
        let mut listing = match list(dir) {
            Ok(listing) => listing,
            Err(e) => {
                return Reader {
                    merged,
                    recent,
                    stats,
                    fault: Some(e),
                };
            }
        };
        let mut fault = None;
        for _ in 0..3 {
            let Some((generation, path)) = listing.merged.last().cloned() else {
                break;
            };
            stats.listed_generation = generation;
            match open_merged(&path) {
                Ok(found) => {
                    if let Some((m, count)) = found {
                        stats.merged_generation = generation;
                        stats.merged_entries = count;
                        merged = Some(m);
                    }
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    stats.vanished += 1;
                    match list(dir) {
                        Ok(again) => listing = again,
                        Err(e) => {
                            fault = Some(e);
                            break;
                        }
                    }
                }
                Err(e) => {
                    fault = Some(e);
                    break;
                }
            }
        }
        for path in &listing.segments {
            match fs::read(path) {
                Ok(bytes) => {
                    if let Some((records, bad)) = parse_segment(&bytes) {
                        stats.segments += 1;
                        stats.segment_entries += records.len();
                        stats.bad += bad;
                        recent.reserve(records.len());
                        for r in records {
                            let slot = Slot::Entry(r);
                            recent
                                .entry(r.key)
                                .and_modify(|old: &mut Slot| *old = old.join(slot))
                                .or_insert(slot);
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => stats.vanished += 1,
                Err(_) => stats.unreadable += 1,
            }
        }
        Reader {
            merged,
            recent,
            stats,
            fault,
        }
    }

    // sokf-implements: CACHE-4_AC-2
    /// The entry of `key`, or none: the segments' entry and the merged
    /// file's, joined, where both hold one. The merged file's bucket of the
    /// key takes one positioned read.
    pub(crate) fn get(&self, key: &[u8; 16]) -> io::Result<Option<Record>> {
        let recent = self.recent.get(key).copied();
        if recent == Some(Slot::Conflict) {
            return Ok(None);
        }
        let merged = self.merged_get(key)?;
        Ok(match (recent, merged) {
            (None, merged) => merged,
            (Some(slot), None) => slot.entry(),
            (Some(slot), Some(merged)) => slot.join(Slot::Entry(merged)).entry(),
        })
    }

    fn merged_get(&self, key: &[u8; 16]) -> io::Result<Option<Record>> {
        let Some(merged) = self.merged.as_ref() else {
            return Ok(None);
        };
        let bucket = usize::from(u16::from_be_bytes([key[0], key[1]]));
        let lo = if bucket == 0 {
            0
        } else {
            merged.fan[bucket - 1] as usize
        };
        let hi = merged.fan[bucket] as usize;
        if lo >= hi {
            return Ok(None);
        }
        let mut buf = vec![0u8; (hi - lo) * SIZE];
        let offset = (HEADER + TABLE + lo * SIZE) as u64;
        read_at(&merged.file, &mut buf, offset)?;
        Ok(find(&buf, key))
    }
}

/// Finds `key` in `bucket`, the sorted entries of one prefix.
pub(crate) fn find(bucket: &[u8], key: &[u8; 16]) -> Option<Record> {
    let (mut lo, mut hi) = (0, bucket.len() / SIZE);
    while lo < hi {
        let mid = usize::midpoint(lo, hi);
        let at = &bucket[mid * SIZE..mid * SIZE + 16];
        match at.cmp(&key[..]) {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => {
                return Record::decode(&bucket[mid * SIZE..(mid + 1) * SIZE]);
            }
        }
    }
    None
}
