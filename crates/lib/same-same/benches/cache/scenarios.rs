//! The scenarios of the measurement, each in a folder of its own.

use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::Child,
    thread,
    time::{Duration, Instant},
};

use crate::{
    children::{field, finish, output, spawn, sum},
    cold,
    merge::{self, MergeOptions, MergeReport},
    report::{Report, mb, ms, us},
    stats::{Times, entries, entry_of, key_of, median, missing_key, splitmix},
    store::{self, Reader, Record, SegmentWriter, subfolder},
    texts,
};

pub const OPTIONS: MergeOptions = MergeOptions {
    known: |r| r.rules == 1,
    stale_after: Duration::from_secs(3600),
};

/// The options of a merge after a writer was killed, which deletes its
/// temporary segment at once.
const AFTER_KILL: MergeOptions = MergeOptions {
    stale_after: Duration::ZERO,
    ..OPTIONS
};

/// The writers, readers and mergers that run at once.
pub const WRITERS: u64 = 8;
const READERS: usize = 2;
const MERGERS: usize = 2;

/// The entry of `key` in the folder of `reader`, or none, a fault included.
pub fn get(reader: &Reader, key: &[u8; 16]) -> Option<Record> {
    reader.get(key).ok().flatten()
}

/// Checks the entries `0..per` of each writer `1..=seeds`: found with their
/// value, missing, or wrong.
pub fn verify(folder: &Path, seeds: u64, per: u64) -> (u64, u64, u64, Duration) {
    let t = Instant::now();
    let reader = Reader::open(folder);
    let (mut found, mut missing, mut wrong) = (0, 0, 0);
    for seed in 1..=seeds {
        for i in 0..per {
            let key = key_of(seed, i);
            match get(&reader, &key) {
                Some(e) if e == entry_of(key) => found += 1,
                Some(_) => wrong += 1,
                None => missing += 1,
            }
        }
    }
    (found, missing, wrong, t.elapsed())
}

fn fresh(dir: &Path) -> PathBuf {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).expect("a folder for the scenario");
    dir.to_path_buf()
}

/// The writers, readers and mergers at once, and the checks after them.
pub fn at_once(base: &Path, total: u64, report: &mut Report) -> PathBuf {
    let folder = fresh(&base.join(format!("at-once-{total}")));
    let stop = base.join("stop");
    let _ = fs::remove_file(&stop);
    let per = total / WRITERS;
    let dir = folder.to_string_lossy().into_owned();
    let stop_arg = stop.to_string_lossy().into_owned();
    let started = Instant::now();
    let writers: Vec<Child> = (1..=WRITERS)
        .map(|seed| {
            spawn(&[
                "writer".into(),
                dir.clone(),
                seed.to_string(),
                per.to_string(),
                "30".into(),
            ])
        })
        .collect();
    let readers: Vec<Child> = (0..READERS)
        .map(|_| {
            spawn(&[
                "reader".into(),
                dir.clone(),
                stop_arg.clone(),
                WRITERS.to_string(),
                per.to_string(),
            ])
        })
        .collect();
    let mergers: Vec<Child> = (0..MERGERS)
        .map(|_| spawn(&["merger".into(), dir.clone(), stop_arg.clone()]))
        .collect();
    // A writer that failed stops the run only after the readers and the
    // mergers have stopped, which wait for the stop file.
    let w: Vec<Result<String, String>> = writers.into_iter().map(finish).collect();
    let writes = started.elapsed();
    File::create(&stop).expect("the stop file");
    let rd: Vec<String> = readers.into_iter().map(output).collect();
    let mg: Vec<String> = mergers.into_iter().map(output).collect();
    let w: Vec<String> = w
        .into_iter()
        .map(|r| r.unwrap_or_else(|e| panic!("{e}")))
        .collect();
    let _ = fs::remove_file(&stop);
    wait_for_locks(&folder);
    let before = verify(&folder, WRITERS, per);
    merge::merge(&folder, OPTIONS).expect("the last merge");
    let after = verify(&folder, WRITERS, per);
    let speed = w
        .iter()
        .map(|x| field(x, "entries") / field(x, "flush_s"))
        .sum::<f64>()
        / w.len() as f64;
    report.row(
        "at-once",
        &[
            (per * WRITERS).to_string(),
            format!("{WRITERS}/{READERS}/{MERGERS}"),
            format!("{:.1}", writes.as_secs_f64()),
            format!("{:.2}", speed / 1e6),
            format!("{}", sum(&rd, "opens")),
            format!("{}/{}", sum(&rd, "hits"), sum(&rd, "lookups")),
            format!("{}", sum(&rd, "wrong")),
            format!("{}", sum(&rd, "unreadable")),
            format!(
                "{}/{}/{}",
                sum(&mg, "merges"),
                sum(&mg, "busy"),
                sum(&mg, "held")
            ),
            format!("{}/{}/{}", before.0, before.1, before.2),
            format!("{}/{}/{}", after.0, after.1, after.2),
            format!(
                "{:.2}",
                mg.iter().map(|l| field(l, "longest_s")).fold(0.0, f64::max)
            ),
        ],
    );
    folder
}

fn merge_row(report: &mut Report, total: u64, what: String, r: &MergeReport, took: Duration) {
    report.row(
        "merge",
        &[
            total.to_string(),
            what,
            r.taken.to_string(),
            r.taken_entries.to_string(),
            format!("{:.3}", took.as_secs_f64()),
            r.left.to_string(),
        ],
    );
}

/// A merge of the folder, and the time that it took.
fn timed_merge(folder: &Path) -> (MergeReport, Duration) {
    let t = Instant::now();
    let r = merge::merge(folder, OPTIONS).expect("a merge");
    (r, t.elapsed())
}

/// Waits up to 5 s until no segment of the folder is locked, because Windows
/// can let the locks of a process that ended go a little later.
fn wait_for_locks(folder: &Path) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let held = fs::read_dir(subfolder(folder))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("seg-"))
            .any(|e| File::open(e.path()).is_ok_and(|f| f.try_lock().is_err()));
        if !held {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn merged_path(folder: &Path) -> PathBuf {
    let dir = subfolder(folder);
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(&dir)
        .expect("the folder's files")
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let g = n
                .strip_prefix("merged-")?
                .strip_suffix(".ssc")?
                .parse()
                .ok()?;
            Some((g, e.path()))
        })
        .collect();
    found.sort();
    found.pop().expect("a merged file").1
}

fn warm(path: &Path) {
    let mut file = File::open(path).expect("the merged file");
    let mut buf = vec![0u8; 1 << 20];
    while file.read(&mut buf).expect("a read") > 0 {}
}

fn open_ms(folder: &Path, runs: usize) -> f64 {
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let t = Instant::now();
            let _ = Reader::open(folder);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    median(&mut times)
}

fn lookups(folder: &Path, keys: &[[u8; 16]], expect: bool) -> (Times, u64) {
    let reader = Reader::open(folder);
    let mut wrong = 0;
    let mut times = Vec::with_capacity(keys.len());
    for key in keys {
        let t = Instant::now();
        let got = get(&reader, key);
        times.push(t.elapsed());
        let right = if expect {
            got == Some(entry_of(*key))
        } else {
            got.is_none()
        };
        wrong += u64::from(!right);
    }
    (Times::of(&mut times), wrong)
}

fn sample(seeds: u64, per: u64, count: u64, salt: u64) -> Vec<[u8; 16]> {
    let mut rng = splitmix(salt);
    (0..count)
        .map(|_| {
            rng = splitmix(rng);
            key_of(1 + rng % seeds, (rng >> 16) % per)
        })
        .collect()
}

fn remove_segments(folder: &Path) {
    for e in fs::read_dir(subfolder(folder))
        .expect("the folder's files")
        .flatten()
    {
        if e.file_name().to_string_lossy().starts_with("seg-") {
            fs::remove_file(e.path()).expect("a segment removed");
        }
    }
}

/// The size, the opening, the lookups, the cost of unmerged segments and a
/// merge of a few new entries, on the folder of `at_once`.
pub fn on_merged(folder: &Path, total: u64, report: &mut Report) {
    let per = total / WRITERS;
    let path = merged_path(folder);
    let meta = fs::metadata(&path).expect("the merged file's size");
    #[cfg(unix)]
    let allocated = mb(std::os::unix::fs::MetadataExt::blocks(&meta) * 512);
    #[cfg(not(unix))]
    let allocated = "n/a".to_owned();
    warm(&path);
    let base = open_ms(folder, 11);
    report.row(
        "size",
        &[
            (per * WRITERS).to_string(),
            mb(meta.len()),
            allocated,
            format!("{:.1}", meta.len() as f64 / (per * WRITERS) as f64),
            ms(base),
        ],
    );
    let hits = sample(WRITERS, per, 200_000, 7);
    let misses: Vec<[u8; 16]> = (0..200_000).map(missing_key).collect();
    let (h, hw) = lookups(folder, &hits, true);
    let (m, mw) = lookups(folder, &misses, false);
    let cold_keys = sample(WRITERS, per, 2_000, 11);
    let cold = cold::lookups(&path, &cold_keys);
    let (how, ct, ctable) = match &cold {
        Ok(c) => (
            format!("{} ({} of {} found)", c.how, c.found, cold_keys.len()),
            c.times,
            ms(c.table_ms),
        ),
        Err(e) => (format!("not measured: {e}"), Times::default(), "-".into()),
    };
    report.row(
        "lookups",
        &[
            (per * WRITERS).to_string(),
            format!("{} / {} / {}", us(h.mean), us(h.p50), us(h.p99)),
            format!("{} / {} / {}", us(m.mean), us(m.p50), us(m.p99)),
            (hw + mw).to_string(),
            format!("{} / {} / {}", us(ct.mean), us(ct.p50), us(ct.p99)),
            ctable,
            how,
        ],
    );
    segments_cost(folder, total, base, report);
}

fn segments_cost(folder: &Path, total: u64, base: f64, report: &mut Report) {
    let mut cells = vec![total.to_string()];
    for count in [100_000u64, 1_000_000] {
        let mut w = SegmentWriter::new(folder);
        w.flush(&entries(900, 0, count)).expect("a segment");
        let open = open_ms(folder, 5);
        cells.push(format!(
            "{} ms, {:.3} µs/entry",
            ms(open - base).trim_end_matches(" ms"),
            (open - base) * 1e3 / count as f64
        ));
        remove_segments(folder);
    }
    let files = 256u64;
    let mut w = SegmentWriter::new(folder);
    for k in 0..files {
        w.flush(&entries(901, k, k + 1)).expect("a segment");
    }
    let open = open_ms(folder, 11);
    cells.push(format!("{:.1} µs/file", (open - base) * 1e3 / files as f64));
    remove_segments(folder);
    let mut w = SegmentWriter::new(folder);
    let delta = 100_000;
    w.flush(&entries(902, 0, delta)).expect("a segment");
    let (r, took) = timed_merge(folder);
    cells.push(format!("{:.3} s", took.as_secs_f64()));
    report.row("segments", &cells);
    merge_row(report, total, format!("{delta} new entries"), &r, took);
}

/// The speed of one writer that flushes a million entries in one write.
pub fn write_speed(base: &Path, report: &mut Report) {
    let folder = fresh(&base.join("write"));
    let batch = entries(5, 0, 1_000_000);
    let mut w = SegmentWriter::new(&folder);
    let mut plain = f64::MAX;
    for _ in 0..3 {
        let t = Instant::now();
        w.flush(&batch).expect("a flush");
        plain = plain.min(t.elapsed().as_secs_f64());
    }
    let small = entries(6, 0, 100);
    let t = Instant::now();
    for _ in 0..200 {
        w.flush(&small).expect("a flush");
    }
    let per_small = t.elapsed().as_secs_f64() * 1e3 / 200.0;
    report.row(
        "write",
        &[
            format!("{:.1}", 1.0 / plain),
            mb((batch.len() * store::SIZE) as u64),
            ms(per_small),
        ],
    );
    let _ = fs::remove_dir_all(&folder);
}

/// A merge of `total` entries from 8 segments into a folder with no merged
/// file.
pub fn full_merge(base: &Path, total: u64, report: &mut Report) {
    let folder = fresh(&base.join("full-merge"));
    let per = total / WRITERS;
    for seed in 1..=WRITERS {
        SegmentWriter::new(&folder)
            .flush(&entries(seed, 0, per))
            .expect("a segment");
    }
    let (r, took) = timed_merge(&folder);
    merge_row(
        report,
        total,
        format!("{WRITERS} segments, no merged file"),
        &r,
        took,
    );
    let _ = fs::remove_dir_all(&folder);
}

fn tear(path: &Path, bytes: u64) {
    let len = fs::metadata(path).expect("a segment").len();
    OpenOptions::new()
        .write(true)
        .open(path)
        .expect("a segment")
        .set_len(len - bytes)
        .expect("a cut");
}

fn flip(path: &Path, offset: usize) {
    let mut bytes = fs::read(path).expect("a file");
    bytes[offset] ^= 0xFF;
    fs::write(path, bytes).expect("a file");
}

fn segments_of(folder: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(subfolder(folder))
        .expect("the folder's files")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "ssc")
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("seg-"))
        })
        .collect();
    v.sort();
    v
}

/// A torn last entry and a damaged entry in segments, and a damaged entry in
/// a merged file.
pub fn damage(base: &Path, report: &mut Report) {
    let folder = fresh(&base.join("damage"));
    let size = store::SIZE;
    for seed in 1..=3 {
        SegmentWriter::new(&folder)
            .flush(&entries(seed, 0, 10_000))
            .expect("a segment");
    }
    let segs = segments_of(&folder);
    tear(&segs[2], 17);
    flip(&segs[0], store::HEADER + 10 * size + 20);
    let open = Reader::open(&folder);
    let before = verify(&folder, 3, 10_000);
    let merged = merge::merge(&folder, OPTIONS).expect("a merge");
    let after = verify(&folder, 3, 10_000);
    let path = merged_path(&folder);
    flip(&path, store::HEADER + store::TABLE + 5 * size + 20);
    let in_merged = verify(&folder, 3, 10_000);
    SegmentWriter::new(&folder)
        .flush(&entries(4, 0, 10))
        .expect("a segment");
    let again = merge::merge(&folder, OPTIONS);
    report.row(
        "damage",
        &[
            "30000".into(),
            open.stats.bad.to_string(),
            format!("{}/{}/{}", before.0, before.1, before.2),
            format!("{} bad, {} kept", merged.bad, merged.entries),
            format!("{}/{}/{}", after.0, after.1, after.2),
            format!("{}/{}/{}", in_merged.0, in_merged.1, in_merged.2),
            match again {
                Ok(r) => format!("{} bad, {} kept", r.bad, r.entries),
                Err(e) => format!("error: {e}"),
            },
        ],
    );
    let _ = fs::remove_dir_all(&folder);
}

/// A writer killed in the middle of its third write.
pub fn killed(base: &Path, report: &mut Report) {
    let per = 2_000_000u64;
    let mut outcome = None;
    for delay in [3u64, 10, 25, 50] {
        let folder = fresh(&base.join("killed"));
        let f = folder.to_string_lossy().into_owned();
        let mut child = spawn(&["killed".into(), f, "1".into(), per.to_string(), "4".into()]);
        let out = child.stdout.take().expect("the child's output");
        let mut lines = BufReader::new(out).lines();
        let mut flushed = 0;
        while let Some(Ok(line)) = lines.next() {
            if line.starts_with("flushed") {
                flushed += 1;
            }
            if line == "begin 2" {
                thread::sleep(Duration::from_millis(delay));
                child.kill().expect("a kill");
                break;
            }
        }
        let _ = child.wait();
        wait_for_locks(&folder);
        let (files, bytes) = fs::read_dir(subfolder(&folder))
            .expect("the folder's files")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("seg-"))
            .fold((0u64, 0u64), |(n, b), e| {
                (n + 1, b + e.metadata().map_or(0, |m| m.len()))
            });
        let size = store::SIZE as u64;
        let third = bytes.saturating_sub(files * store::HEADER as u64 + 2 * per * size);
        let torn = third > 0 && third < per * size;
        let reader = Reader::open(&folder);
        let (found, missing, wrong, _) = verify(&folder, 1, 2 * per);
        let third = third_found(&folder, per);
        let merge = merge::merge(&folder, AFTER_KILL).expect("a merge");
        let (found2, missing2, wrong2, _) = verify(&folder, 1, 2 * per);
        let row = vec![
            format!("{delay} ms after the third write began"),
            if torn {
                "in the write".into()
            } else {
                "outside a write".into()
            },
            flushed.to_string(),
            format!("{found}/{missing}/{wrong}"),
            format!("{}, {} bad", third, reader.stats.bad),
            format!(
                "{} taken, {} temporary removed",
                merge.taken, merge.temps_removed
            ),
            format!("{found2}/{missing2}/{wrong2}"),
        ];
        let _ = fs::remove_dir_all(&folder);
        outcome = Some(row);
        if torn {
            break;
        }
    }
    report.row("killed", &outcome.expect("a run"));
}

fn third_found(folder: &Path, per: u64) -> u64 {
    let reader = Reader::open(folder);
    (2 * per..3 * per)
        .filter(|i| get(&reader, &key_of(1, *i)).is_some_and(|e| e == entry_of(key_of(1, *i))))
        .count() as u64
}

/// A reader that holds a merged file open while a merge replaces it in the
/// folder.
pub fn open_file(base: &Path, report: &mut Report) {
    let folder = fresh(&base.join("open-file"));
    let n = 100_000;
    SegmentWriter::new(&folder)
        .flush(&entries(1, 0, n))
        .expect("a segment");
    merge::merge(&folder, OPTIONS).expect("a merge");
    let first = merged_path(&folder);
    let held = Reader::open(&folder);
    SegmentWriter::new(&folder)
        .flush(&entries(2, 0, n))
        .expect("a segment");
    let r = merge::merge(&folder, OPTIONS).expect("a merge");
    let still = first.exists();
    let (mut found, mut wrong) = (0, 0);
    for i in 0..n {
        let key = key_of(1, i);
        match get(&held, &key) {
            Some(e) if e == entry_of(key) => found += 1,
            Some(_) => wrong += 1,
            None => {}
        }
    }
    let both = verify(&folder, 2, n);
    report.row(
        "open-file",
        &[
            format!(
                "merged-{} → merged-{}",
                held.stats.merged_generation, r.generation
            ),
            if still {
                "left in the folder".into()
            } else {
                "deleted while open".into()
            },
            r.left.to_string(),
            format!("{found}/{n}, {wrong} wrong"),
            format!("{}/{}/{}", both.0, both.1, both.2),
        ],
    );
    let _ = fs::remove_dir_all(&folder);
}

/// The keys of real texts, and a folder of their entries.
pub fn real_texts(base: &Path, roots: &[PathBuf], report: &mut Report) {
    let paths = texts::files(roots, 500_000);
    let hashed = texts::hash_all(&paths);
    let secs = hashed.hash.as_secs_f64();
    report.row(
        "texts",
        &[
            hashed.files.to_string(),
            hashed.distinct.to_string(),
            mb(hashed.bytes),
            format!("{:.0}", hashed.bytes as f64 / hashed.files.max(1) as f64),
            format!("{:.3}", hashed.read.as_secs_f64()),
            format!("{secs:.3}"),
            format!("{:.0}", hashed.bytes as f64 / secs.max(1e-9) / 1e6),
            format!(
                "{} / {} / {}",
                us(hashed.per_file.mean),
                us(hashed.per_file.p50),
                us(hashed.per_file.p99)
            ),
        ],
    );
    let folder = fresh(&base.join("texts"));
    let batch: Vec<_> = hashed.keys.iter().map(|k| entry_of(*k)).collect();
    SegmentWriter::new(&folder)
        .flush(&batch)
        .expect("a segment");
    merge::merge(&folder, OPTIONS).expect("a merge");
    let (t, wrong) = lookups(&folder, &hashed.keys, true);
    report.note(
        "texts",
        &format!(
            "The {} keys, written as entries of 80 bytes and merged, were looked up again in {} µs on average, with {wrong} wrong or missing.",
            hashed.keys.len(),
            us(t.mean)
        ),
    );
    let _ = fs::remove_dir_all(&folder);
}
