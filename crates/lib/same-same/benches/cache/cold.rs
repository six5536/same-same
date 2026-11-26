//! Lookups past the page cache: `O_DIRECT` on Linux, `FILE_FLAG_NO_BUFFERING`
//! on Windows, both through the standard library's `custom_flags`, and plain
//! reads after `purge` on macOS, whose `F_NOCACHE` the standard library lacks.

use std::{fs::File, io, path::Path, time::Instant};

use crate::{
    stats::Times,
    store::{FANOUT, HEADER, SIZE, TABLE, find, table_is_whole},
};

const BLOCK: usize = 4096;

/// The numbers of lookups past the page cache.
pub struct Cold {
    pub how: &'static str,
    pub table_ms: f64,
    pub found: usize,
    pub times: Times,
}

/// A buffer whose start is aligned to `BLOCK`, as unbuffered reads need.
struct Aligned {
    raw: Vec<u8>,
    shift: usize,
    len: usize,
}

impl Aligned {
    fn new(len: usize) -> Aligned {
        let raw = vec![0u8; len + BLOCK];
        let shift = (BLOCK - raw.as_ptr() as usize % BLOCK) % BLOCK;
        Aligned { raw, shift, len }
    }

    fn get(&mut self, len: usize) -> io::Result<&mut [u8]> {
        if len > self.len {
            return Err(io::Error::other("a bucket longer than the buffer"));
        }
        Ok(&mut self.raw[self.shift..self.shift + len])
    }
}

#[cfg(target_os = "linux")]
fn open_unbuffered(path: &Path) -> io::Result<(File, &'static str)> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(target_arch = "x86_64")]
    const O_DIRECT: i32 = 0o40000;
    #[cfg(target_arch = "aarch64")]
    const O_DIRECT: i32 = 0o200_000;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    return Err(io::Error::other(
        "no O_DIRECT constant for this architecture",
    ));
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_DIRECT)
            .open(path)?;
        Ok((file, "O_DIRECT"))
    }
}

#[cfg(windows)]
fn open_unbuffered(path: &Path) -> io::Result<(File, &'static str)> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(path)?;
    Ok((file, "FILE_FLAG_NO_BUFFERING"))
}

#[cfg(target_os = "macos")]
fn open_unbuffered(path: &Path) -> io::Result<(File, &'static str)> {
    let status = std::process::Command::new("sudo")
        .args(["-n", "purge"])
        .status()?;
    if !status.success() {
        return Err(io::Error::other("sudo -n purge failed"));
    }
    Ok((
        File::open(path)?,
        "purge, then the first read of each block",
    ))
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn open_unbuffered(_path: &Path) -> io::Result<(File, &'static str)> {
    Err(io::Error::other(
        "no way past the page cache on this system",
    ))
}

/// Looks up each of `keys` in the merged file `path` past the page cache,
/// reading the whole blocks that cover each key's bucket.
pub fn lookups(path: &Path, keys: &[[u8; 16]]) -> io::Result<Cold> {
    let (file, how) = open_unbuffered(path)?;
    let size = SIZE;
    let table_len = (HEADER + TABLE).div_ceil(BLOCK) * BLOCK;
    let mut head = Aligned::new(table_len);
    let start = Instant::now();
    let got = read_partial(&file, head.get(table_len)?, 0)?;
    let table_ms = start.elapsed().as_secs_f64() * 1e3;
    if got < HEADER + TABLE {
        return Err(io::Error::other("a merged file shorter than its table"));
    }
    let fan: Vec<u32> = head.get(table_len)?[HEADER..HEADER + TABLE]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    let file_len = file.metadata()?.len();
    let count = (file_len - (HEADER + TABLE) as u64) / size as u64;
    if !table_is_whole(&fan, count) {
        return Err(io::Error::other("a fan-out table that isn't whole"));
    }
    let mut buf = Aligned::new(1 << 22);
    let mut times = Vec::with_capacity(keys.len());
    let mut found = 0;
    for key in keys {
        let t = Instant::now();
        let bucket = usize::from(u16::from_be_bytes([key[0], key[1]]));
        let lo = if bucket == 0 {
            0
        } else {
            fan[bucket - 1] as usize
        };
        let hi = fan[bucket.min(FANOUT - 1)] as usize;
        let first = (HEADER + TABLE + lo * size) as u64;
        let last = (HEADER + TABLE + hi * size) as u64;
        let from = first / BLOCK as u64 * BLOCK as u64;
        let to = (last.div_ceil(BLOCK as u64) * BLOCK as u64)
            .min(file_len.div_ceil(BLOCK as u64) * BLOCK as u64);
        let len = usize::try_from(to - from).expect("a bucket fits in memory");
        let block = buf.get(len)?;
        // The last block of the file is short: an unbuffered read returns
        // fewer bytes than asked there, which read_at reports as an end of
        // file, so the tail is read with a plain loop.
        let got = read_partial(&file, block, from)?;
        let rel = usize::try_from(first - from).expect("a bucket fits in memory");
        let end = (rel + (hi - lo) * size).min(got);
        if find(&block[rel..end], key).is_some() {
            found += 1;
        }
        times.push(t.elapsed());
    }
    Ok(Cold {
        how,
        table_ms,
        found,
        times: Times::of(&mut times),
    })
}

fn read_partial(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(file, &mut buf[done..], offset + done as u64)?;
        #[cfg(windows)]
        let n =
            std::os::windows::fs::FileExt::seek_read(file, &mut buf[done..], offset + done as u64)?;
        done += n;
        // A short read ends at the end of the file; an unbuffered read past
        // it at an offset that isn't aligned fails on Windows.
        if n == 0 || done % BLOCK != 0 {
            break;
        }
    }
    Ok(done)
}
