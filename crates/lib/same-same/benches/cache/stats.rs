//! The summary of a set of timings, and the synthetic entries whose values a
//! checker computes from their keys.

use std::time::Duration;

use crate::store::{MEANING, Record};

/// The mean, the median and the 99th percentile of a set of timings, in
/// microseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times {
    pub mean: f64,
    pub p50: f64,
    pub p99: f64,
}

impl Times {
    pub fn of(times: &mut [Duration]) -> Times {
        if times.is_empty() {
            return Times::default();
        }
        times.sort_unstable();
        let us = |d: Duration| d.as_secs_f64() * 1e6;
        let total: Duration = times.iter().sum();
        let at = |p: f64| {
            let last = times.len() - 1;
            let i = (last as f64 * p).round() as usize;
            us(times[i.min(last)])
        };
        Times {
            mean: us(total) / times.len() as f64,
            p50: at(0.5),
            p99: at(0.99),
        }
    }
}

/// The median of `values`.
pub fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

pub fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The key of the entry `index` of the writer `seed`.
pub fn key_of(seed: u64, index: u64) -> [u8; 16] {
    let a = splitmix(seed.wrapping_mul(0x0100_0000_01B3) ^ index);
    let b = splitmix(a ^ 0x5555);
    let mut k = [0u8; 16];
    k[0..8].copy_from_slice(&a.to_le_bytes());
    k[8..16].copy_from_slice(&b.to_le_bytes());
    k
}

/// The entry of `key`.
pub fn entry_of(key: [u8; 16]) -> Record {
    let a = u64::from_le_bytes(key[0..8].try_into().expect("8 bytes"));
    let mut value = [0u8; 16];
    value[0..8].copy_from_slice(&splitmix(a ^ 1).to_le_bytes());
    value[8..16].copy_from_slice(&splitmix(a ^ 2).to_le_bytes());
    let arrangements = [
        splitmix(a ^ 3),
        splitmix(a ^ 4),
        0,
        splitmix(a ^ 6),
        splitmix(a ^ 7),
    ];
    Record {
        key,
        value,
        arrangements,
        kind: MEANING,
        format: 3,
        rules: 1,
    }
}

/// The entries `from..to` of the writer `seed`.
pub fn entries(seed: u64, from: u64, to: u64) -> Vec<Record> {
    (from..to).map(|i| entry_of(key_of(seed, i))).collect()
}

/// The key of a text that no writer wrote.
pub fn missing_key(index: u64) -> [u8; 16] {
    key_of(0xDEAD_BEEF_0000, index)
}
