//! The lookup of a program: by its path, in a folder of its own, or in the
//! folders of `PATH`, with the endings of a program on Windows.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use super::Environment;

/// The path of a program: a name that holds a path separator from the
/// current folder where it is relative, and any other name in the folders
/// of `PATH`, with `.exe`, `.cmd` and `.bat` on Windows; none where no file
/// exists.
pub(crate) fn program(name: &str, env: &Environment) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    if name.contains('/') || name.contains(std::path::MAIN_SEPARATOR) {
        let path = Path::new(name);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().ok()?.join(path)
        };
        let (folder, file) = (path.parent()?, path.file_name()?.to_str()?);
        return candidates(folder, file)
            .into_iter()
            .find(|path| is_program(path));
    }
    let path = env
        .iter()
        .find(|(key, _)| is_path_variable(key))
        .map(|(_, value)| value.clone())?;
    // A relative folder of the path is taken from the current folder,
    // because the program runs in the folder of its run.
    let current = std::env::current_dir().ok();
    std::env::split_paths(&path)
        .filter(|folder| !folder.as_os_str().is_empty())
        .filter_map(|folder| {
            if folder.is_absolute() {
                Some(folder)
            } else {
                current.as_ref().map(|current| current.join(folder))
            }
        })
        .flat_map(|folder| candidates(&folder, name))
        .find(|candidate| is_program(candidate))
}

/// Whether a file can be a program: a file, executable on Unix, as a
/// shell's lookup takes it.
fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Whether a variable is `PATH`, whose name Windows reads in any case.
fn is_path_variable(key: &OsStr) -> bool {
    if cfg!(windows) {
        key.eq_ignore_ascii_case("PATH")
    } else {
        key == "PATH"
    }
}

/// The files of a folder that can be the program `name`: on Windows the name
/// with each ending of a program, where it has none, and else the name.
fn candidates(folder: &Path, name: &str) -> Vec<PathBuf> {
    const ENDINGS: [&str; 3] = ["exe", "cmd", "bat"];
    let ending = Path::new(name).extension();
    let ended =
        ending.is_some_and(|ending| ENDINGS.iter().any(|of| ending.eq_ignore_ascii_case(of)));
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(windows) && !ended {
        // A name such as `python3.12` holds a dot and no ending of a program.
        candidates.extend(ENDINGS.iter().map(|of| folder.join(format!("{name}.{of}"))));
    }
    if !cfg!(windows) || ending.is_some() {
        candidates.push(folder.join(name));
    }
    candidates
}

/// Whether a name can be the name of a file of its own in a folder, and on
/// Windows no device and no stream of another file.
pub(super) fn plain_file_name(name: &str) -> bool {
    let plain =
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0']);
    plain && (!cfg!(windows) || plain_on_windows(name))
}

/// Whether a name is a file of its own on Windows: no `:`, `<`, `>`, `"`,
/// `|`, `?`, `*` or character below U+0020, no `.` or space at its end, and
/// no device's name before its first `.`.
pub(super) fn plain_on_windows(name: &str) -> bool {
    const DEVICES: &[&str] = &["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    // Windows drops the spaces, and no other whitespace, at the end of a stem.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    // COM and LPT with a digit, or with the superscript ¹, ² or ³, as
    // Microsoft's page Naming Files, Paths, and Namespaces lists them; the
    // consoles as Python's `ntpath.isreserved` takes them, with an ending too.
    let numbered = ["COM", "LPT"].iter().any(|port| {
        stem.get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case(port))
            && matches!(
                &stem[3..],
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
    });
    !name.contains([':', '<', '>', '"', '|', '?', '*'])
        && !name.chars().any(|c| c < ' ')
        && !name.ends_with(['.', ' '])
        && !numbered
        && !DEVICES
            .iter()
            .any(|device| stem.eq_ignore_ascii_case(device))
}

// sokf-implements: NORM-9_AC-1
/// The program `name` in one folder, such as a project's `node_modules/.bin`,
/// with `.exe`, `.cmd` and `.bat` on Windows, or none.
pub(crate) fn in_folder(folder: &Path, name: &str) -> Option<PathBuf> {
    candidates(folder, name)
        .into_iter()
        .find(|candidate| is_program(candidate))
}

#[cfg(test)]
mod tests;
