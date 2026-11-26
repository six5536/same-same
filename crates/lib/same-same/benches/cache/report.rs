//! The measurement's report: one Markdown table for each scenario, printed to
//! standard output, which the log of a CI job keeps.

use std::{collections::BTreeMap, fmt::Write as _, path::Path};

/// The tables of the report, in the order of `SECTIONS`.
#[derive(Default)]
pub struct Report {
    rows: BTreeMap<&'static str, Vec<Vec<String>>>,
    notes: BTreeMap<&'static str, Vec<String>>,
}

/// Each section: its key, its title, what it shows, and its columns.
const SECTIONS: &[(&str, &str, &str, &[&str])] = &[
    (
        "size",
        "Size on disk and opening",
        "The merged file after the last merge of the writers at once, and the median time of 11 openings of the folder, with the file in the page cache and no segment.",
        &[
            "Entries",
            "Merged file (MB)",
            "Allocated (MB)",
            "Bytes per entry",
            "Open",
        ],
    ),
    (
        "lookups",
        "Lookups",
        "200,000 hits and 200,000 misses with the file in the page cache, and 2,000 hits past it, each timed alone, as mean / median / 99th percentile in microseconds.",
        &[
            "Entries",
            "Warm hit (µs)",
            "Warm miss (µs)",
            "Wrong",
            "Cold hit (µs)",
            "Cold table read",
            "Past the page cache by",
        ],
    ),
    (
        "write",
        "Write speed",
        "One writer that flushes 1,000,000 entries of 80 bytes in one segment, best of 3, and the mean of 200 flushes of 100 entries, each a segment of its own.",
        &[
            "Plain (M entries/s)",
            "One write (MB)",
            "Flush of 100 entries",
        ],
    ),
    (
        "segments",
        "Unmerged segments",
        "What segments on top of the merged file add to the opening of the folder, and the merge that folds 100,000 new entries into it.",
        &[
            "Merged entries",
            "100,000 entries in one segment",
            "1,000,000 entries in one segment",
            "256 segments of 1 entry",
            "Merge of 100,000 new entries",
        ],
    ),
    (
        "merge",
        "Merges",
        "A merge of every entry from 8 segments into a folder with no merged file, and a merge of 100,000 new entries into the merged file.",
        &[
            "Merged entries",
            "Merge of",
            "Segments taken",
            "Entries taken",
            "Total (s)",
            "Files left",
        ],
    ),
    (
        "at-once",
        "Writers, readers and merges at once",
        "8 writer processes flush 10 times each, 30 ms apart, while 2 reader processes open the folder and look up 10,000 keys at each opening, half of them written, and 2 merger processes merge every 10 ms. Each check gives found / missing / wrong entries.",
        &[
            "Entries",
            "Writers/readers/mergers",
            "Writes (s)",
            "Per writer (M entries/s)",
            "Reader openings",
            "Hits/lookups",
            "Wrong",
            "Unreadable segments",
            "Merges/busy/held",
            "Check before the last merge",
            "Check after it",
            "Longest merge during the writes (s)",
        ],
    ),
    (
        "damage",
        "Torn and damaged entries",
        "Three segments of 10,000 entries: the last entry of one cut short by 17 bytes, and one byte of an entry of another flipped; then one byte of an entry of the merged file flipped. Each check gives found / missing / wrong entries.",
        &[
            "Entries",
            "Bad at opening",
            "Check before the merge",
            "Merge",
            "Check after it",
            "Check with a damaged merged entry",
            "Next merge",
        ],
    ),
    (
        "killed",
        "A writer killed in a write",
        "A writer process flushes 4 writes of 2,000,000 entries, and is killed after its third write begins. Each check gives found / missing / wrong entries of its first two writes.",
        &[
            "Kill",
            "The kill landed",
            "Writes done",
            "First two writes",
            "Third write found",
            "Merge",
            "Check after the merge",
        ],
    ),
    (
        "open-file",
        "A merge with a merged file open",
        "A reader holds the merged file of 100,000 entries open while a merge writes the next generation and deletes the old one.",
        &[
            "Generations",
            "The old merged file",
            "Files left",
            "Held reader found",
            "New reader: found/missing/wrong",
        ],
    ),
    (
        "texts",
        "Keys of real texts",
        "Each file read whole and keyed with BLAKE3 over the parts of a key, with the time of the hash alone per file as mean / median / 99th percentile in microseconds.",
        &[
            "Files",
            "Distinct keys",
            "Bytes (MB)",
            "Mean size (bytes)",
            "Read (s)",
            "Hash (s)",
            "Hash (MB/s)",
            "Hash per file (µs)",
        ],
    ),
];

impl Report {
    pub fn row(&mut self, section: &'static str, cells: &[String]) {
        println!("{section}: {}", cells.join(" | "));
        self.rows.entry(section).or_default().push(cells.to_vec());
    }

    pub fn note(&mut self, section: &'static str, text: &str) {
        println!("{section}: {text}");
        self.notes.entry(section).or_default().push(text.to_owned());
    }

    /// The report as Markdown, after a heading that names the platform.
    pub fn markdown(&self, platform: &str) -> String {
        let mut out = format!("# Measurement of the folder cache\n\n{platform}\n");
        for (key, title, caption, columns) in SECTIONS {
            let Some(rows) = self.rows.get(key) else {
                continue;
            };
            let _ = write!(
                out,
                "\n## {title}\n\n{caption}\n\n| {} |\n|",
                columns.join(" | ")
            );
            for _ in *columns {
                out.push_str(" --- |");
            }
            out.push('\n');
            for row in rows {
                let _ = writeln!(out, "| {} |", row.join(" | "));
            }
            for note in self.notes.get(key).into_iter().flatten() {
                let _ = write!(out, "\n{note}\n");
            }
        }
        out
    }
}

pub fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e6)
}

pub fn ms(value: f64) -> String {
    format!("{value:.2} ms")
}

pub fn us(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.1}")
    }
}

/// The system, the processor count and, on Linux, the file system of `dir`.
pub fn platform(dir: &Path) -> String {
    let cpus = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    format!(
        "Platform: {} on {}, {cpus} processors. Folder: `{}`, on {}.",
        std::env::consts::OS,
        std::env::consts::ARCH,
        dir.display(),
        file_system(dir)
    )
}

#[cfg(target_os = "linux")]
fn file_system(dir: &Path) -> String {
    let Ok(dir) = dir.canonicalize() else {
        return "an unknown file system".into();
    };
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
        return "an unknown file system".into();
    };
    mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (source, target, kind) = (f.next()?, f.next()?, f.next()?);
            dir.starts_with(target)
                .then(|| (target.len(), format!("{kind} ({source} at {target})")))
        })
        .max_by_key(|(len, _)| *len)
        .map_or_else(|| "an unknown file system".into(), |(_, s)| s)
}

#[cfg(not(target_os = "linux"))]
fn file_system(_dir: &Path) -> String {
    "the runner's file system".into()
}
