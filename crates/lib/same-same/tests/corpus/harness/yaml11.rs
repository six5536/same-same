//! The check of YAML against a real reader of YAML 1.1, `PyYAML`, which the
//! corpus test and the long test of YAML 1.1 run: a pair that the library
//! reads as the same apart from named things other than `yaml11-value`, and
//! that `PyYAML` reads as two values, is a wrong "same".
//!
//! The variable `SAME_SAME_PYYAML` names the Python of a virtual environment
//! that holds the pinned `PyYAML`, which the task `setup:dev:yaml11` makes in
//! `scripts/yaml11/.venv`; the script that reads the texts is
//! `scripts/yaml11/read.py`. Where the variable is unset, the check takes that
//! environment if it is there.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use same_same::{Named, Verdict};

/// How `PyYAML` reads one text: a canonical text of the values of its
/// documents, or `error`.
pub type Reading = String;

/// A reader of YAML texts through `PyYAML`.
pub struct PyYaml {
    python: PathBuf,
    script: PathBuf,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

impl PyYaml {
    /// The reader that `SAME_SAME_PYYAML` names, or that of the project's
    /// virtual environment where that is there, or none. It panics where the
    /// variable names a Python or the script is missing, because a check
    /// that a task asks for must not pass without running.
    pub fn find() -> Option<PyYaml> {
        let script = root().join("scripts/yaml11/read.py");
        if let Some(python) = std::env::var_os("SAME_SAME_PYYAML") {
            let python = PathBuf::from(python);
            assert!(
                python.is_file() && script.is_file(),
                "SAME_SAME_PYYAML names {}, but it or {} is missing: run `mise run setup`",
                python.display(),
                script.display()
            );
            return Some(PyYaml { python, script });
        }
        let venv = root().join("scripts/yaml11/.venv");
        let python = [venv.join("bin/python"), venv.join("Scripts/python.exe")]
            .into_iter()
            .find(|python| python.is_file())?;
        script.is_file().then_some(PyYaml { python, script })
    }

    /// `PyYAML`'s reading of each text, in order, through one run of Python.
    pub fn readings(&self, texts: &[&[u8]]) -> Vec<Reading> {
        let folder = std::env::temp_dir().join(format!("same-same-yaml11-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a temporary folder");
        for (index, text) in texts.iter().enumerate() {
            fs::write(folder.join(index.to_string()), text).expect("a text written");
        }
        let output = Command::new(&self.python)
            .arg("-I")
            .arg(&self.script)
            .arg(&folder)
            .output()
            .expect("the Python of PyYAML runs");
        let _ = fs::remove_dir_all(&folder);
        assert!(
            output.status.success(),
            "PyYAML's reader failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut readings = vec![String::new(); texts.len()];
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let (name, reading) = line.split_once('\t').expect("a name and a reading");
            let index: usize = name.parse().expect("a text's index");
            reading.clone_into(&mut readings[index]);
        }
        assert!(
            readings.iter().all(|reading| !reading.is_empty()),
            "PyYAML read every text"
        );
        readings
    }
}

/// Whether a verdict calls two texts the same, apart from no difference that
/// a reader of YAML 1.1 sees, where `PyYAML` reads them as two values: a
/// wrong "same" of the safety property. Two texts that `PyYAML` reads as
/// `error` both say nothing of their values.
pub fn wrong_same(verdict: &Verdict, a: &str, b: &str) -> bool {
    let same = match verdict {
        Verdict::Same => true,
        Verdict::SameApartFrom(named) => !named.contains(Named::Yaml11Value),
        _ => false,
    };
    same && a != b
}

/// The front matter of a Markdown text, which the library reads as YAML: the
/// lines between a first line of `---` and the next line of `---`.
pub fn front_matter(text: &[u8]) -> Option<&[u8]> {
    let text = std::str::from_utf8(text).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Some(&rest.as_bytes()[..at]);
        }
        at += line.len();
    }
    None
}
