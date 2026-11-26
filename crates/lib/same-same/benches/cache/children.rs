//! The child processes of the measurement, which write, read and merge one
//! folder at once, and the parent's side of them.

use std::{
    io::{self, Write},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    merge,
    scenarios::{OPTIONS, get},
    stats::{entries, entry_of, key_of, missing_key, splitmix},
    store::{Reader, SegmentWriter},
};

/// The count of flushes of each writer.
const FLUSHES: u64 = 10;

pub fn spawn(args: &[String]) -> Child {
    Command::new(std::env::current_exe().expect("the program's path"))
        .arg("child")
        .args(args)
        .stdout(Stdio::piped())
        .spawn()
        .expect("a child process")
}

pub fn output(child: Child) -> String {
    finish(child).unwrap_or_else(|e| panic!("{e}"))
}

/// The output of a child, or the output of one that failed, so that the
/// parent can stop the other children before it stops itself.
pub fn finish(child: Child) -> Result<String, String> {
    let out = child
        .wait_with_output()
        .map_err(|e| format!("a child's output: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("a child failed: {text}"))
    }
}

/// The value of `name=` in a child's line of output.
pub fn field(line: &str, name: &str) -> f64 {
    line.split_whitespace()
        .find_map(|w| w.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0)
}

pub fn sum(lines: &[String], name: &str) -> f64 {
    lines.iter().map(|l| field(l, name)).sum()
}

/// A child that writes `count` entries of the writer `seed` in `FLUSHES`
/// flushes, `pace` milliseconds apart.
pub fn child_writer(args: &[String]) {
    let folder = Path::new(&args[0]);
    let mut writer = SegmentWriter::new(folder);
    let seed: u64 = args[1].parse().expect("a seed");
    let count: u64 = args[2].parse().expect("a count");
    let pace = Duration::from_millis(args[3].parse().expect("a pace"));
    let step = count.div_ceil(FLUSHES);
    let mut busy = Duration::ZERO;
    let mut from = 0;
    while from < count {
        let to = (from + step).min(count);
        let batch = entries(seed, from, to);
        let t = Instant::now();
        writer.flush(&batch).expect("a flush");
        busy += t.elapsed();
        from = to;
        thread::sleep(pace);
    }
    println!("writer entries={count} flush_s={}", busy.as_secs_f64());
}

/// A child that opens the folder and looks up keys of the writers `1..=seeds`
/// and keys that no writer wrote, until the file `stop` exists.
pub fn child_reader(args: &[String]) {
    let folder = Path::new(&args[0]);
    let stop = Path::new(&args[1]);
    let seeds: u64 = args[2].parse().expect("a count of writers");
    let per: u64 = args[3].parse().expect("a count of entries");
    let (mut opens, mut lookups, mut hits, mut wrong, mut unreadable, mut bad) = (0, 0, 0, 0, 0, 0);
    let mut open_max = 0f64;
    let mut rng = splitmix(u64::from(std::process::id()));
    while !stop.exists() {
        let t = Instant::now();
        let reader = Reader::open(folder);
        open_max = open_max.max(t.elapsed().as_secs_f64());
        opens += 1;
        unreadable += reader.stats.unreadable;
        bad += reader.stats.bad;
        for _ in 0..10_000 {
            rng = splitmix(rng);
            let key = if rng.is_multiple_of(2) {
                key_of(1 + (rng >> 8) % seeds, (rng >> 24) % per)
            } else {
                missing_key(rng)
            };
            lookups += 1;
            match get(&reader, &key) {
                Some(e) if e == entry_of(key) => hits += 1,
                Some(_) => wrong += 1,
                None => {}
            }
        }
    }
    println!(
        "reader opens={opens} lookups={lookups} hits={hits} wrong={wrong} unreadable={unreadable} bad={bad} open_max_s={open_max}"
    );
}

/// A child that merges the folder every 10 ms until the file `stop` exists.
pub fn child_merger(args: &[String]) {
    let folder = Path::new(&args[0]);
    let stop = Path::new(&args[1]);
    let (mut merges, mut busy, mut held, mut taken, mut left) = (0, 0, 0, 0, 0);
    let mut longest = 0f64;
    while !stop.exists() {
        let t = Instant::now();
        let r = merge::merge(folder, OPTIONS).expect("a merge");
        if r.busy {
            busy += 1;
        } else if r.taken > 0 {
            merges += 1;
            longest = longest.max(t.elapsed().as_secs_f64());
        }
        held += r.held;
        taken += r.taken;
        left += r.left;
        thread::sleep(Duration::from_millis(10));
    }
    println!(
        "merger merges={merges} busy={busy} held={held} taken={taken} left={left} longest_s={longest}"
    );
}

/// A child that writes `flushes` flushes of `per` entries of the writer
/// `seed`, and says when each write begins and ends, for a parent that kills
/// it in the middle of one.
pub fn child_killed(args: &[String]) {
    let folder = Path::new(&args[0]);
    let mut writer = SegmentWriter::new(folder);
    let seed: u64 = args[1].parse().expect("a seed");
    let per: u64 = args[2].parse().expect("a count");
    let flushes: u64 = args[3].parse().expect("a count of flushes");
    let mut stdout = io::stdout();
    for k in 0..flushes {
        writer.encode(&entries(seed, k * per, (k + 1) * per));
        writeln!(stdout, "begin {k}").expect("a line");
        stdout.flush().expect("a flush of standard output");
        writer.write_encoded().expect("a write");
        writeln!(stdout, "flushed {k}").expect("a line");
        stdout.flush().expect("a flush of standard output");
    }
}
