//! The merger of a folder cache: it takes the segments whose locks it can
//! take, without waiting, and writes them with the newest merged file into a
//! merged file of the next generation.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    time::Duration,
};

use crate::cache::folder::files::{
    FANOUT, HEADER, KIND_MERGED, Record, SIZE, Slot, TABLE, header, list, open_merged,
    parse_segment, subfolder,
};

/// What a merge did.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MergeReport {
    /// Another process held the merge lock, and this merge did nothing.
    pub busy: bool,
    pub generation: u64,
    /// The entries of the new merged file.
    pub entries: u64,
    pub taken: usize,
    pub taken_entries: usize,
    /// Segments whose locks another process held.
    pub held: usize,
    /// Torn or damaged entries that the merge skipped.
    pub bad: usize,
    /// Entries of rules or kinds that the merge doesn't know.
    pub dropped: usize,
    /// Keys whose entries gave different answers, which the merge dropped.
    pub conflicts: usize,
    /// Files that the merge couldn't delete, and left for a later merge.
    pub left: usize,
    pub temps_removed: usize,
}

/// The options of a merge.
#[derive(Clone, Copy)]
pub(crate) struct MergeOptions {
    /// Whether this release knows an entry's kind and rules.
    pub known: fn(&Record) -> bool,
    /// The age after which a temporary segment that no writer holds is
    /// deleted.
    pub stale_after: Duration,
}

// sokf-implements: CACHE-5_AC-2
// sokf-implements: CACHE-5_AC-3
/// Merges the folder `folder` without waiting for a lock: the newest merged
/// file and each segment whose lock it takes, into a merged file of the next
/// generation, under a new name, so that no file that a reader holds open is
/// replaced.
pub(crate) fn merge(folder: &Path, options: MergeOptions) -> io::Result<MergeReport> {
    let dir = subfolder(folder);
    fs::create_dir_all(&dir)?;
    let mut report = MergeReport::default();
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("merge.lock"))?;
    if lock.try_lock().is_err() {
        report.busy = true;
        return Ok(report);
    }
    let listing = list(&dir)?;
    for temp in &listing.merged_temps {
        if fs::remove_file(temp).is_ok() {
            report.temps_removed += 1;
        }
    }
    for temp in &listing.segment_temps {
        if remove_stale(temp, options.stale_after) {
            report.temps_removed += 1;
        }
    }
    let mut taken = Vec::new();
    let mut fresh = Vec::new();
    for path in &listing.segments {
        let Ok(mut file) = File::open(path) else {
            continue;
        };
        if file.try_lock().is_err() {
            report.held += 1;
            continue;
        }
        // No writer holds the segment, and none will again: a writer locks a
        // segment before it names it. The lock goes at once, so that a reader
        // on Windows, whose locks are mandatory, can read the segment while
        // the merge runs.
        if file.unlock().is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            continue;
        }
        if let Some((records, bad)) = parse_segment(&bytes) {
            report.bad += bad;
            report.taken_entries += records.len();
            fresh.extend(records);
        }
        taken.push((path.clone(), file));
    }
    report.taken = taken.len();
    if taken.is_empty() {
        return Ok(report);
    }
    // sokf-implements: CACHE-5_AC-4
    let before = fresh.len();
    fresh.retain(|r| (options.known)(r));
    report.dropped += before - fresh.len();
    let fresh = joined(fresh);

    let previous = listing.merged.last().cloned();
    let mut generation = previous.as_ref().map_or(0, |(g, _)| *g) + 1;
    while dir.join(format!("merged-{generation}.ssc")).exists() {
        generation += 1;
    }
    let temp = dir.join(format!("merged-{generation}.tmp"));
    // A merged file of another format is dropped, but a fault of its read
    // stops the merge, which would otherwise delete its entries.
    let old = match &previous {
        Some((_, p)) => old_entries(p)?,
        None => None,
    };
    let written = write_merged(&temp, old, &fresh, options, &mut report)?;
    report.entries = written;
    fs::rename(&temp, dir.join(format!("merged-{generation}.ssc")))?;
    sync_dir(&dir);
    report.generation = generation;
    for (path, file) in taken {
        drop(file);
        if fs::remove_file(&path).is_err() {
            report.left += 1;
        }
    }
    for (g, path) in &listing.merged {
        if *g < generation && fs::remove_file(path).is_err() {
            report.left += 1;
        }
    }
    Ok(report)
}

/// The records sorted by key, those of one key joined.
fn joined(mut records: Vec<Record>) -> Vec<([u8; 16], Slot)> {
    records.sort_unstable_by_key(|r| r.key);
    let mut out: Vec<([u8; 16], Slot)> = Vec::with_capacity(records.len());
    for r in records {
        match out.last_mut() {
            Some((key, slot)) if *key == r.key => *slot = slot.join(Slot::Entry(r)),
            _ => out.push((r.key, Slot::Entry(r))),
        }
    }
    out
}

/// Deletes a temporary segment whose lock no writer holds, after `age`.
fn remove_stale(path: &Path, age: Duration) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let old = file
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|e| e >= age);
    if !old || file.try_lock().is_err() {
        return false;
    }
    drop(file);
    fs::remove_file(path).is_ok()
}

/// A reader of the entries of a merged file, in order, or nothing for a file
/// of another format.
fn old_entries(path: &Path) -> io::Result<Option<(BufReader<File>, u64)>> {
    let Some((_, count)) = open_merged(path)? else {
        return Ok(None);
    };
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start((HEADER + TABLE) as u64))?;
    Ok(Some((BufReader::with_capacity(1 << 20, file), count)))
}

/// Writes the merged file `temp`: the entries of the old merged file and the
/// sorted `fresh` ones, those of one key joined, and no key whose entries
/// gave different answers.
fn write_merged(
    temp: &Path,
    old: Option<(BufReader<File>, u64)>,
    fresh: &[([u8; 16], Slot)],
    options: MergeOptions,
    report: &mut MergeReport,
) -> io::Result<u64> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(temp)?;
    let mut out = BufWriter::with_capacity(1 << 20, file);
    out.write_all(&[0u8; HEADER])?;
    out.write_all(&vec![0u8; TABLE])?;
    let mut fan = vec![0u32; FANOUT];
    let mut count = 0u64;
    let mut buf = vec![0u8; SIZE];
    let mut conflicts = 0;
    let mut put = |slot: Slot, out: &mut BufWriter<File>| -> io::Result<()> {
        let Slot::Entry(r) = slot else {
            conflicts += 1;
            return Ok(());
        };
        r.encode(&mut buf);
        out.write_all(&buf)?;
        fan[usize::from(u16::from_be_bytes([r.key[0], r.key[1]]))] += 1;
        count += 1;
        Ok(())
    };
    let mut fresh = fresh.iter().peekable();
    if let Some((mut reader, old_count)) = old {
        let mut raw = vec![0u8; SIZE];
        for _ in 0..old_count {
            reader.read_exact(&mut raw)?;
            let Some(e) = Record::decode(&raw) else {
                report.bad += 1;
                continue;
            };
            if !(options.known)(&e) {
                report.dropped += 1;
                continue;
            }
            while let Some((_, slot)) = fresh.next_if(|(key, _)| *key < e.key) {
                put(*slot, &mut out)?;
            }
            match fresh.next_if(|(key, _)| *key == e.key) {
                Some((_, slot)) => put(slot.join(Slot::Entry(e)), &mut out)?,
                None => put(Slot::Entry(e), &mut out)?,
            }
        }
    }
    for (_, slot) in fresh {
        put(*slot, &mut out)?;
    }
    report.conflicts += conflicts;
    let mut running = 0u32;
    for x in &mut fan {
        running += *x;
        *x = running;
    }
    let mut file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(KIND_MERGED, count))?;
    let table: Vec<u8> = fan.iter().flat_map(|x| x.to_le_bytes()).collect();
    file.write_all(&table)?;
    file.sync_all()?;
    Ok(count)
}

/// Syncs a folder's entries after a rename, where the system allows it.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}
