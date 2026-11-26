//! The public corpus: real files under licences that let them go out with the
//! crate's public repository, their re-layouts by pinned formatters, and the
//! mutants that the harness makes of them, run through the library.

// The corpus runs on Linux alone: it computes every answer from texts in
// memory, which no system changes, and costs its time on each system of CI.
// The harness takes from the system only the corpus's files, which git keeps
// byte for byte, a folder cache in the temporary folder, whose files the fast
// tests check on every system, and a run of PyYAML on the same bytes. The
// coverage leaves it out, because it adds a fifth of a percent of the lines
// and most of the coverage's time, and the long tier runs it.
#![cfg(all(target_os = "linux", not(coverage)))]

#[path = "corpus/harness/mod.rs"]
mod harness;

#[test]
fn the_public_corpus_lists_each_of_its_files() {
    harness::check_files("public");
}

#[test]
fn each_mutation_of_the_public_corpus_makes_one_mutant() {
    harness::check_mutants("public");
}

#[test]
#[ignore = "long: runs the corpus"]
fn the_public_corpus_holds_the_properties_of_every_answer() {
    harness::run("public");
}
