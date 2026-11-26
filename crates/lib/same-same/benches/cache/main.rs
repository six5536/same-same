//! A measurement of the folder cache: the size on disk, the opening, the
//! lookups warm and past the page cache, the writes and merges, several writer
//! processes at once with readers and merges, torn and damaged entries, a
//! writer killed in a write, a merge with a merged file open, and the keys of
//! real texts, at 1, 4 and 10 million entries of 80 bytes. It compiles the
//! crate's own files and merger, so it measures the code that the crate ships.
//!
//! Usage: `cargo bench -p same-same --bench cache -- [OPTIONS]`
//!
//! - `--sizes 1,4,10`: the counts of entries, in millions.
//! - `--dir DIR`: the folder of the scenarios, `target/cache-measure` of the
//!   workspace by default.
//! - `--corpus DIR`: a folder of real texts to key, as often as needed; the
//!   workspace itself is always one.
//!
//! The program runs copies of itself as the writers, readers and mergers,
//! with the first argument `child`.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the measurement turns counts into rates and indexes into offsets of files that fit in memory"
)]

mod children;
mod cold;
mod report;
mod scenarios;
mod stats;
mod texts;

// The crate's files of the folder cache and its merger.
#[path = "../../src/cache/folder/merge.rs"]
mod merge;
#[path = "../../src/cache/folder/files.rs"]
mod store;

/// The crate's path of the files, which the merger names.
mod cache {
    pub(crate) mod folder {
        pub(crate) use crate::store as files;
    }
}

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use report::Report;

struct Options {
    sizes: Vec<u64>,
    dir: PathBuf,
    corpus: Vec<PathBuf>,
}

fn workspace() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    root.canonicalize().unwrap_or(root)
}

fn options(args: &[String]) -> Options {
    let mut o = Options {
        sizes: vec![1_000_000, 4_000_000, 10_000_000],
        dir: workspace().join("target/cache-measure"),
        corpus: vec![workspace()],
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .unwrap_or_else(|| panic!("{a} needs a value"))
                .clone()
        };
        match a.as_str() {
            "--sizes" => {
                o.sizes = value()
                    .split(',')
                    .map(|s| (s.parse::<f64>().expect("a count in millions") * 1e6) as u64)
                    .collect();
                assert!(
                    o.sizes.iter().all(|&n| n >= 1000),
                    "--sizes takes counts of at least 0.001 million entries"
                );
            }
            "--dir" => o.dir = PathBuf::from(value()),
            "--corpus" => o.corpus.push(PathBuf::from(value())),
            "--bench" => {}
            other => panic!("unknown option {other}"),
        }
    }
    o
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "child") {
        let rest = &args[2..];
        match args[1].as_str() {
            "writer" => children::child_writer(rest),
            "reader" => children::child_reader(rest),
            "merger" => children::child_merger(rest),
            "killed" => children::child_killed(rest),
            other => panic!("unknown child {other}"),
        }
        return;
    }
    let o = options(&args);
    fs::create_dir_all(&o.dir).expect("the folder of the measurement");
    let started = Instant::now();
    let mut report = Report::default();
    scenarios::write_speed(&o.dir, &mut report);
    for &n in &o.sizes {
        let folder = scenarios::at_once(&o.dir, n, &mut report);
        scenarios::on_merged(&folder, n, &mut report);
        let _ = fs::remove_dir_all(&folder);
        scenarios::full_merge(&o.dir, n, &mut report);
    }
    scenarios::damage(&o.dir, &mut report);
    scenarios::killed(&o.dir, &mut report);
    scenarios::open_file(&o.dir, &mut report);
    scenarios::real_texts(&o.dir, &o.corpus, &mut report);
    let mut text = report.markdown(&report::platform(&o.dir));
    let _ = write!(
        text,
        "
The measurement took {:.0} s.
",
        started.elapsed().as_secs_f64()
    );
    println!("\n{text}");
    let path = o.dir.join("report.md");
    fs::write(&path, &text).expect("the report");
    println!("The report is in {}.", path.display());
}
