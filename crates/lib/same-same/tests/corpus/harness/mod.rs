//! The harness of the test corpora, which the test of each corpus shares.

#[cfg(feature = "cache")]
pub mod cache;
mod cached;
mod checks;
mod compare;
mod corpus;
mod fragment;
mod lex;
mod mutate;
mod mutate_data;
mod mutate_markdown;
mod mutate_script;
#[cfg(test)]
mod mutation_tests;
pub mod yaml11;

pub use checks::{check_files, check_mutants, run};
