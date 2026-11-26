//! `same_same` compares two texts by their meaning, not their layout.
//!
//! A formatter, or a linter's automatic fix, changes the layout of a file
//! without changing what it means. A tool that compares the text exactly then
//! reports the new layout as an edit, a stale block or a conflict. This
//! library answers whether two texts mean the same: by meaning, with a parser
//! for each format that it knows; else through a normaliser, such as a
//! formatter; else by their bytes. Each answer says how it was reached.
//!
//! **This crate is unstable.** It is at a 0.x version, its interface will
//! change, and it is not for general use yet. It compares by meaning
//! Markdown, with its YAML front matter and the code of its fences, JSON,
//! JSON with comments, TOML and YAML, and with the feature `javascript`
//! JavaScript, JSX, TypeScript, TSX and TypeScript declarations. A text of
//! any other format compares through a normaliser or by its bytes.
//!
//! Each part of the library is a cargo feature:
//!
//! - `markdown`, on by default: Markdown, with `yaml` for its front matter.
//! - `json`, on by default: JSON and JSON with comments; a file named
//!   `*.json` can hold the comments and trailing commas of JSON with
//!   comments, and a trailing comma counts as a difference only there.
//! - `toml`, on by default: TOML 1.1.
//! - `yaml`, on by default: YAML 1.2, with how a reader of YAML 1.1 takes a
//!   value.
//! - `javascript`, off by default: JavaScript, JSX, TypeScript, TSX and
//!   TypeScript declarations, through oxc, which needs Rust 1.98.
//! - `command`, off by default: a configured command, which runs as
//!   written, and a configured formatter, oxfmt, Prettier, Biome or dprint
//!   with the project's configuration, as normalisers.
//! - `detect`, off by default: the detection of a project's formatter, which
//!   runs it with the library's settings, with `command`.
//! - `cache`, off by default: the cache of fingerprints in a folder, kept
//!   between runs.
//!
//! The crate builds with Rust 1.89, and with Rust 1.98 where `javascript` is
//! on. The [README](https://github.com/six5536/same-same#known-limits) lists
//! the library's known limits.
//!
//! A tool builds a [`Comparer`] with the formats that it compares by
//! meaning, and calls it with two [`Input`]s, each a file on disk or bytes in
//! memory with the name of the file that they stand for:
//!
//! ```
//! use same_same::{Comparer, Detail, Input, Method, Named, NamedSet, Verdict};
//!
//! let comparer = Comparer::builder().build()?;
//! let a = Input::bytes(b"one\ntwo\n", "notes.txt");
//! let b = Input::bytes(b"one\r\ntwo\r\n", "notes.txt");
//! let answer = comparer.compare(&a, &b, Detail::Verdict);
//! assert_eq!(answer.verdict, Verdict::SameApartFrom(NamedSet::of(Named::LineEndings)));
//! assert_eq!(answer.method, Method::Bytes);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A tool that keeps a record of a text keeps its [`Fingerprint`] in its
//! text form, and compares it later with the fingerprint of the file's text.
//!
//! A part of a file is an [`Input::fragment`], read without the indentation
//! that all its lines share, or a range of a whole file's lines, with
//! [`Input::lines`]. Two ranges that differ only in that indentation, such
//! as a block of YAML re-nested under another key by re-indenting it, answer
//! the same apart from [`Named::RegionIndent`] where the indentation can
//! carry meaning; a range against a fragment, such as a source's region
//! against its copy in a fence, reads the indentation as layout.
//!
//! The library is under the MIT licence.

// docs.rs builds the documentation with every feature on a nightly
// toolchain, and marks each item with the features that it needs.
#![cfg_attr(docsrs, feature(doc_cfg))]

// The README's example, which `cargo test --doc` runs, so that the example
// that crates.io shows compiles and passes.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;

mod answer;
mod bytes;
mod cache;
mod canonical;
// sokf-implements: NORM-2_AC-4
// Only this module starts a program, and only with the feature `command`.
#[cfg(feature = "command")]
mod command;
mod comparer;
#[cfg(feature = "detect")]
mod detect;
mod fingerprint;
mod format;
mod formats;
mod input;
mod named;
mod normaliser;
mod range;
mod reader;
mod rules;
mod step;
// The readers of the formats build streams: the expectation holds where the
// build compiles none of them.
#[cfg_attr(
    not(any(
        test,
        feature = "markdown",
        feature = "json",
        feature = "toml",
        feature = "yaml",
        feature = "javascript"
    )),
    expect(dead_code, reason = "the readers of the formats build streams")
)]
mod stream;
#[cfg(test)]
mod tests;

pub use answer::{Answer, Cut, Method, Note, Place, Side, Span, Verdict};
pub use cache::Cache;
#[cfg(feature = "command")]
pub use command::{Command, ConfiguredFormatter, KnownFormatter};
pub use comparer::{BuildError, Builder, Comparer, Detail};
#[cfg(feature = "detect")]
pub use detect::{Detect, DetectedFormatter, detected};
pub use fingerprint::{Fingerprint, FingerprintError, FoldedFingerprint, WhyUnknown};
pub use format::Format;
pub use input::{Input, ReadError};
pub use named::{Named, NamedSet};
pub use normaliser::{
    Normalised, Normaliser, NormaliserId, NormaliserSource, Request, Settings, Unavailable,
};
pub use rules::Rules;
