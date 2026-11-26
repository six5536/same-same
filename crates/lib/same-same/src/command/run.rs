//! The runner: it finds a program, runs it on a batch of texts in a
//! temporary folder of its own with a time limit, and reads each output
//! back.

use std::{
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{self, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use super::{Environment, program, sample::Samples, split, tree::Tree};
use crate::{Request, Unavailable};

/// The placeholder of the path of one text's file.
pub(super) const FILE: &str = "{file}";
/// The placeholder of the paths of the files of all the texts of a run.
pub(super) const FILES: &str = "{files}";
/// The placeholder of the path of the settings file.
pub(super) const SETTINGS: &str = "{settings}";
/// The placeholder of the path of an empty file, which a preset names as the
/// ignore file of its formatter.
pub(super) const EMPTY: &str = "{empty}";
/// The folder of a run that holds a folder for each text.
pub(super) const TEXTS: &str = "texts";
/// The file of `EditorConfig`, which a run with a preset writes at the top of
/// its folder to end a formatter's search for others.
const EDITORCONFIG: &str = ".editorconfig";

/// The bytes of paths that one run with `{files}` takes at most, below the
/// 32,767 characters of a command line on Windows.
const PATHS_PER_RUN: usize = if cfg!(windows) { 24_000 } else { 200_000 };

// sokf:begin run
/// One program and its arguments, with the settings file to write beside
/// the texts, the limit of each run, the environment that it inherits, and
/// the samples of a preset, which tell a fault of a text from one of its
/// environment.
pub(crate) struct Run<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub settings: Option<&'a SettingsFile>,
    pub timeout: Duration,
    pub env: Environment,
    pub samples: Option<&'a Samples>,
    /// Whether the run is a preset's, which names an empty file as its
    /// formatter's ignore file, ends the search for an `.editorconfig`, and
    /// writes each file in place, so that a file that it leaves as it was
    /// is formatted.
    pub preset: bool,
}

/// The settings file that a run names with `{settings}`: one that it writes
/// at the top of its folder, by its name and content, or a file elsewhere
/// that it names by its absolute path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SettingsFile {
    Write { name: String, content: String },
    At(PathBuf),
}

/// What a run gave one text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The program's output for the text.
    Formed(String),
    /// The program failed on the text, or gave output that isn't UTF-8;
    /// `sampled` where the text ran alone after the sample of its language
    /// formatted, so that the fault is the text's.
    Failed { why: String, sampled: bool },
    /// The program ran longer than its limit, and the runner stopped it;
    /// `sampled` as for a failure.
    Hung { limit: Duration, sampled: bool },
    /// The program couldn't run, or its files couldn't be written or read.
    Unavailable(Unavailable),
}
// sokf:end run

// sokf-implements: NORM-3_AC-5
/// Runs the program on a batch of texts and gives one outcome for each
/// text, in the order of the batch: once for all the texts where the
/// arguments hold `{files}`, once for each text where they hold `{file}`,
/// and once for each text on its standard input otherwise.
pub(crate) fn run(run: &Run<'_>, texts: &[Request<'_>]) -> Vec<Outcome> {
    // sokf-implements: NORM-3_AC-13
    // An empty output for a text that holds more than whitespace is a
    // program that wrote its result elsewhere, such as a check, and two
    // such outputs would read as the same.
    outcomes(run, texts)
        .into_iter()
        .zip(texts)
        .map(|(outcome, request)| match outcome {
            Outcome::Formed(text) if text.trim().is_empty() && !request.text.trim().is_empty() => {
                Outcome::Failed {
                    why: "it gave no output for a text".to_owned(),
                    sampled: false,
                }
            }
            outcome => outcome,
        })
        .collect()
}

/// What a run of the batch shares: the run, its folder with the settings
/// file and the empty file, and the texts.
pub(super) struct Batch<'r, 't> {
    pub run: &'r Run<'r>,
    pub folder: PathBuf,
    pub settings: Option<PathBuf>,
    pub empty: Option<PathBuf>,
    pub texts: &'t [Request<'t>],
}

impl Batch<'_, '_> {
    /// An argument with its placeholders filled, with `file` for `{file}`.
    fn fill(&self, arg: &str, file: Option<&Path>) -> OsString {
        fill(arg, self.settings.as_deref(), self.empty.as_deref(), file)
    }

    /// The arguments of a run in files mode over `files`.
    pub(super) fn files_args(&self, files: &[&Path]) -> Vec<OsString> {
        let mut args = Vec::new();
        for arg in self.run.args {
            if arg == FILES {
                // sokf-implements: NORM-10_AC-1
                args.extend(files.iter().map(|path| path.as_os_str().to_owned()));
            } else {
                args.push(self.fill(arg, None));
            }
        }
        args
    }

    /// Runs the program with `args` in the folder of the batch.
    pub(super) fn exec(&self, args: &[OsString]) -> io::Result<Output> {
        exec(self.run, args, &self.folder, None)
    }
}

/// The outcome of each text of a run, as the program gave it.
fn outcomes(run: &Run<'_>, texts: &[Request<'_>]) -> Vec<Outcome> {
    let broken = |why: String| Outcome::Unavailable(Unavailable::Broken { why });
    // sokf-implements: NORM-3_AC-8
    // sokf-implements: NORM-10_AC-3
    let folder = match Folder::new() {
        Ok(folder) => folder,
        Err(error) => return vec![broken(format!("no temporary folder: {error}")); texts.len()],
    };
    let (settings, empty) = match files_of_the_run(run, &folder.path) {
        Ok(files) => files,
        Err(why) => return vec![broken(why); texts.len()],
    };
    let batch = Batch {
        run,
        folder: folder.path.clone(),
        settings,
        empty,
        texts,
    };
    let mut outcomes: Vec<Option<Outcome>> = vec![None; texts.len()];
    let mut paths: Vec<(usize, PathBuf)> = Vec::new();
    for (index, request) in texts.iter().enumerate() {
        match write_text(&folder.path.join(TEXTS), &index.to_string(), request) {
            Ok(path) => paths.push((index, path)),
            Err(why) => outcomes[index] = Some(broken(why)),
        }
    }
    let files_mode = run.args.iter().any(|arg| arg == FILES);
    if !files_mode && !run.args.iter().any(|arg| arg.contains(FILE)) {
        // sokf-implements: NORM-10_AC-2
        // Each text on the standard input of a run of its own, from its
        // file, so that no pipe of the caller's process breaks where the
        // program reads none of it.
        let args: Vec<OsString> = run.args.iter().map(|arg| batch.fill(arg, None)).collect();
        for (index, path) in &paths {
            outcomes[*index] = Some(after_a_hang(&outcomes, run.timeout).unwrap_or_else(|| {
                let output = exec(run, &args, &folder.path, Some(path));
                outcome(&output, run.timeout, |output| {
                    output.stdout.clone().map_err(|why| Outcome::Failed {
                        why,
                        sampled: false,
                    })
                })
            }));
        }
    } else if files_mode {
        for chunk in chunks(&paths, paths_per_run(run.program)) {
            // A text that hung alone ends the batch, so that the batch costs
            // its limit at most twice.
            if let Some(hung) = after_a_hang(&outcomes, run.timeout) {
                for (index, _) in chunk {
                    outcomes[*index] = Some(hung.clone());
                }
                continue;
            }
            let files: Vec<&Path> = chunk.iter().map(|(_, path)| path.as_path()).collect();
            let args = batch.files_args(&files);
            let output = batch.exec(&args);
            match &output {
                // sokf-implements: NORM-4_AC-7
                // sokf-implements: NORM_P-2
                Ok(done) if !done.success => {
                    split::settle(&batch, chunk, done.timed_out, &mut outcomes);
                }
                _ => {
                    for (index, path) in chunk {
                        outcomes[*index] = Some(outcome(&output, run.timeout, |output| {
                            formed(run, output, read(path)?, texts[*index].text)
                        }));
                    }
                }
            }
        }
    } else {
        for (index, path) in &paths {
            let text = texts[*index].text;
            outcomes[*index] = Some(after_a_hang(&outcomes, run.timeout).unwrap_or_else(|| {
                let args: Vec<OsString> = run
                    .args
                    .iter()
                    .map(|arg| batch.fill(arg, Some(path)))
                    .collect();
                let output = exec(run, &args, &folder.path, None);
                outcome(&output, run.timeout, |output| {
                    formed(run, output, read(path)?, text)
                })
            }));
        }
    }
    outcomes
        .into_iter()
        .map(|outcome| outcome.expect("each text has an outcome"))
        .collect()
}

/// Writes the files of a run beside its texts in `folder`, and gives the
/// paths of the settings file and of the empty file, where the run has them,
/// or why a file couldn't be written.
fn files_of_the_run(
    run: &Run<'_>,
    folder: &Path,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    let settings = match run.settings {
        Some(SettingsFile::Write { name, content }) => {
            let path = folder.join(name);
            fs::write(&path, content).map_err(|error| format!("the settings file: {error}"))?;
            Some(path)
        }
        Some(SettingsFile::At(path)) => Some(path.clone()),
        None => None,
    };
    // sokf-implements: NORM-11_AC-9
    // A formatter such as oxfmt reads an `.editorconfig` above its files for
    // each option that its configuration leaves unset, so a run with a
    // preset ends the search at the top of its folder.
    // A file system that ignores case holds one file of both names.
    let names_editorconfig = run.settings.is_some_and(|settings| match settings {
        SettingsFile::Write { name, .. } => {
            name == EDITORCONFIG
                || (cfg!(any(windows, target_os = "macos"))
                    && name.eq_ignore_ascii_case(EDITORCONFIG))
        }
        SettingsFile::At(_) => false,
    });
    if run.preset && !names_editorconfig {
        fs::write(folder.join(EDITORCONFIG), "root = true\n")
            .map_err(|error| format!("the file `{EDITORCONFIG}`: {error}"))?;
    }
    // Only a preset names an empty file, so a caller's `{empty}` stays as
    // written.
    let empty = if run.preset && run.args.iter().any(|arg| arg.contains(EMPTY)) {
        let path = folder.join(TEXTS).join("empty");
        fs::create_dir_all(folder.join(TEXTS))
            .and_then(|()| fs::write(&path, ""))
            .map_err(|error| format!("the empty file: {error}"))?;
        Some(path)
    } else {
        None
    };
    Ok((settings, empty))
}

/// The bytes of a file after a run, or why they don't read.
pub(super) fn read(path: &Path) -> Result<Vec<u8>, Outcome> {
    fs::read(path).map_err(|error| {
        Outcome::Unavailable(Unavailable::Broken {
            why: format!("{}: {error}", path.display()),
        })
    })
}

/// A hang for a text after a run of the batch hung, so that a program that
/// hangs costs its limit once for a batch, or none.
fn after_a_hang(outcomes: &[Option<Outcome>], limit: Duration) -> Option<Outcome> {
    outcomes
        .iter()
        .any(|outcome| matches!(outcome, Some(Outcome::Hung { .. })))
        .then_some(Outcome::Hung {
            limit,
            sampled: false,
        })
}

/// The file of a text after a run, or a failure where the program left the
/// file as it was and printed its output, as a program does that writes no
/// file in place; a preset's formatter writes in place and can print a
/// summary of the files that it left as they were.
pub(super) fn formed(
    run: &Run<'_>,
    output: &Output,
    file: Vec<u8>,
    text: &str,
) -> Result<Vec<u8>, Outcome> {
    if run.preset {
        return Ok(file);
    }
    let printed = output
        .stdout
        .as_ref()
        .is_ok_and(|stdout| !stdout.trim_ascii().is_empty());
    if printed && file == text.as_bytes() {
        return Err(Outcome::Failed {
            why: "it printed its output and left its file as it was".to_owned(),
            sampled: false,
        });
    }
    Ok(file)
}

/// The arguments of a program that prints its version, run in a temporary
/// folder of their own: the trimmed standard output, or the standard error
/// where the output is empty, or why the program gave none.
pub(crate) fn version(
    program: &Path,
    args: &[String],
    timeout: Duration,
    env: &Environment,
) -> Result<String, String> {
    let folder = Folder::new().map_err(|error| format!("no temporary folder: {error}"))?;
    let run = Run {
        program,
        args,
        settings: None,
        timeout,
        env: env.clone(),
        samples: None,
        preset: false,
    };
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let output = exec(&run, &args, &folder.path, None)
        .map_err(|error| format!("`{}` doesn't start: {error}", program.display()))?;
    if output.timed_out {
        return Err(format!("its version ran longer than {timeout:?}"));
    }
    if !output.success {
        return Err("its version arguments failed".to_owned());
    }
    let text = match output.stdout {
        Ok(stdout) if !stdout.trim_ascii().is_empty() => stdout,
        _ => output.stderr.unwrap_or_default(),
    };
    let version = String::from_utf8_lossy(text.trim_ascii()).into_owned();
    if version.is_empty() {
        Err("it printed no version".to_owned())
    } else {
        Ok(version)
    }
}

/// The environment of the calling process.
pub(crate) fn environment() -> Environment {
    std::env::vars_os().collect()
}

/// An argument with `{settings}`, `{empty}` and `{file}` replaced by their
/// paths in one pass, so that no path is read again for a placeholder, and
/// no path passes through text.
pub(super) fn fill(
    arg: &str,
    settings: Option<&Path>,
    empty: Option<&Path>,
    file: Option<&Path>,
) -> OsString {
    let mut filled = OsString::new();
    let mut rest = arg;
    loop {
        let next = [(SETTINGS, settings), (EMPTY, empty), (FILE, file)]
            .into_iter()
            .filter_map(|(placeholder, path)| Some((rest.find(placeholder)?, placeholder, path?)))
            .min_by_key(|(at, _, _)| *at);
        let Some((at, placeholder, path)) = next else {
            filled.push(rest);
            return filled;
        };
        filled.push(&rest[..at]);
        filled.push(path.as_os_str());
        rest = &rest[at + placeholder.len()..];
    }
}

/// The bytes of paths that one run with `{files}` takes at most: below the
/// 8,191 characters of `cmd.exe` for a `.cmd` or `.bat` file on Windows,
/// which runs through it.
fn paths_per_run(program: &Path) -> usize {
    let batch = program.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("cmd") || ending.eq_ignore_ascii_case("bat")
    });
    // The margin covers the escapes that a batch file's arguments take.
    if cfg!(windows) && batch {
        4_000
    } else {
        PATHS_PER_RUN
    }
}

// sokf-implements: NORM-3_AC-8
// sokf-implements: NORM-9_AC-2
/// Writes a text under its file name in a folder of its own, named by its
/// place in the batch, below `texts`, and gives its path, or why the name is
/// no file of its own on the system.
pub(super) fn write_text(
    texts: &Path,
    own: &str,
    request: &Request<'_>,
) -> Result<PathBuf, String> {
    if !program::plain_file_name(request.name) {
        return Err(format!("`{}` isn't a file name", request.name));
    }
    let own = texts.join(own);
    fs::create_dir_all(&own).map_err(|error| format!("{}: {error}", own.display()))?;
    let path = own.join(request.name);
    fs::write(&path, request.text).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path)
}

/// The paths of a batch in runs whose paths take at most `limit` bytes,
/// each run with at least one path.
pub(super) fn chunks(paths: &[(usize, PathBuf)], limit: usize) -> Vec<&[(usize, PathBuf)]> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (end, (_, path)) in paths.iter().enumerate() {
        let length = path.as_os_str().len() + 1;
        if end > start && bytes + length > limit {
            chunks.push(&paths[start..end]);
            start = end;
            bytes = 0;
        }
        bytes += length;
    }
    if start < paths.len() {
        chunks.push(&paths[start..]);
    }
    chunks
}

/// The outcome of one text of a run, from the run's output and the text's
/// output, which `text` takes from the run's standard output or from the
/// file of the text.
pub(super) fn outcome(
    output: &io::Result<Output>,
    limit: Duration,
    text: impl FnOnce(&Output) -> Result<Vec<u8>, Outcome>,
) -> Outcome {
    match output {
        Err(error) => Outcome::Unavailable(Unavailable::DoesntStart {
            why: error.to_string(),
        }),
        // sokf-implements: NORM-3_AC-9
        Ok(output) if output.timed_out => Outcome::Hung {
            limit,
            sampled: false,
        },
        Ok(output) if !output.success => Outcome::Failed {
            why: why_failed(output),
            sampled: false,
        },
        Ok(output) => match text(output) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => Outcome::Formed(text),
                Err(_) => Outcome::Failed {
                    why: "its output isn't UTF-8".to_owned(),
                    sampled: false,
                },
            },
            Err(outcome) => outcome,
        },
    }
}

/// The standard error of a failed run, as its reason.
pub(super) fn why_failed(output: &Output) -> String {
    String::from_utf8_lossy(output.stderr.as_deref().unwrap_or_default().trim_ascii()).into_owned()
}

/// What one run of a program gave: whether it succeeded, whether the
/// runner stopped it at its limit, and its standard output and error, or
/// why a pipe gave none.
pub(super) struct Output {
    pub success: bool,
    pub timed_out: bool,
    pub stdout: Result<Vec<u8>, String>,
    pub stderr: Result<Vec<u8>, String>,
}

// sokf-implements: NORM-3_AC-6
// sokf-implements: NORM-3_AC-7
// sokf-implements: NORM-10_AC-2
/// Runs the program with `args` in `folder`, with the file `stdin` on its
/// standard input, or none, and the environment of the run without the variables
/// whose names start with `GIT_`, stops it past the run's limit, and stops
/// every process that it started when the run ends.
fn exec(
    run: &Run<'_>,
    args: &[OsString],
    folder: &Path,
    stdin: Option<&Path>,
) -> io::Result<Output> {
    let mut command = process::Command::new(run.program);
    command
        .args(args)
        .current_dir(folder)
        .env_clear()
        .envs(
            run.env
                .iter()
                .filter(|(key, _)| {
                    !key.to_string_lossy()
                        .to_ascii_uppercase()
                        .starts_with("GIT_")
                })
                .map(|(key, value)| (key, value)),
        )
        .stdin(match stdin {
            Some(path) => Stdio::from(fs::File::open(path)?),
            None => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The tree stops the program and every process that it started when it
    // is dropped, also on an early return or in a panic.
    let mut tree = Tree::spawn(&mut command)?;
    let stdout = drain(tree.child().stdout.take())?;
    let stderr = drain(tree.child().stderr.take())?;
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    let status = loop {
        if let Some(status) = tree.child().try_wait()? {
            break status;
        }
        if start.elapsed() > run.timeout {
            // sokf-implements: NORM-3_AC-9
            drop(tree);
            // A process that left the program's group can hold the pipes
            // open, so the run reads no more of them.
            return Ok(Output {
                success: false,
                timed_out: true,
                stdout: Err("it ran past its limit".to_owned()),
                stderr: Err("it ran past its limit".to_owned()),
            });
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    };
    // A process that the program left behind can hold the pipes open, so the
    // run waits for their end no longer than the rest of its limit, and at
    // least a moment, and no more than a day.
    let left = run
        .timeout
        .saturating_sub(start.elapsed())
        .clamp(Duration::from_millis(100), Duration::from_secs(86_400));
    let deadline = Instant::now() + left;
    let read = |pipe: mpsc::Receiver<Result<Vec<u8>, String>>| {
        pipe.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|_| Err("its output didn't end".to_owned()))
    };
    let stdout = read(stdout);
    let stderr = read(stderr);
    // The processes that the program left end only after its output was
    // read, so that its output stays as it gave it.
    drop(tree);
    Ok(Output {
        success: status.success(),
        timed_out: false,
        stdout,
        stderr,
    })
}

/// Reads a pipe to its end on a thread of its own, so that a program that
/// writes much output never blocks on a full pipe, and sends the bytes when
/// the pipe ends; a thread that doesn't start fails the run.
fn drain<R: Read + Send + 'static>(
    pipe: Option<R>,
) -> io::Result<mpsc::Receiver<Result<Vec<u8>, String>>> {
    let (send, receive) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let read = match pipe {
            Some(mut pipe) => pipe
                .read_to_end(&mut bytes)
                .map(|_| bytes)
                .map_err(|error| format!("its output didn't read: {error}")),
            None => Ok(bytes),
        };
        let _ = send.send(read);
    })?;
    Ok(receive)
}

/// A new folder of a run in the system's temporary folder, which only its
/// owner can read on Unix, removed when it is dropped.
struct Folder {
    path: PathBuf,
}

impl Folder {
    // sokf-implements: NORM-10_AC-4
    fn new() -> io::Result<Folder> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = base()?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        loop {
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("same-same-{}-{nanos}-{next}", process::id()));
            match create_owned(&path) {
                Ok(()) => return Ok(Folder { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// The folder in which a run creates its own: the system's temporary
/// folder, absolute, because the program runs inside it and a relative
/// `TMPDIR` would point elsewhere from there, or the folder that a test set.
fn base() -> io::Result<PathBuf> {
    #[cfg(test)]
    if let Some(base) = BASE.with(|base| base.borrow().clone()) {
        return Ok(base);
    }
    std::path::absolute(std::env::temp_dir())
}

#[cfg(test)]
thread_local! {
    /// The folder in which the runs of this thread create their own.
    static BASE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Runs `body` with the runs of this thread in folders below `base`, so that
/// a test can put files above the folder of a run.
#[cfg(test)]
pub(crate) fn below<T>(base: &Path, body: impl FnOnce() -> T) -> T {
    /// Clears the folder of the thread's runs when it is dropped, also where
    /// the body panics.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BASE.with(|cell| *cell.borrow_mut() = None);
        }
    }
    BASE.with(|cell| *cell.borrow_mut() = Some(base.to_path_buf()));
    let _reset = Reset;
    body()
}

/// Creates a folder that only its owner can read and write.
#[cfg(unix)]
fn create_owned(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

/// Creates a folder, which the system's temporary folder of the user keeps
/// to the user on Windows.
#[cfg(not(unix))]
fn create_owned(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

impl Drop for Folder {
    // sokf-implements: NORM-10_AC-3
    // Windows ends a stopped process only after `TerminateProcess` returns,
    // and keeps its files open until then, so the removal tries again there
    // for up to a second.
    fn drop(&mut self) {
        let mut pause = Duration::from_millis(10);
        let mut waited = Duration::ZERO;
        while fs::remove_dir_all(&self.path).is_err()
            && cfg!(windows)
            && waited < Duration::from_secs(1)
            && self.path.exists()
        {
            thread::sleep(pause);
            waited += pause;
            pause = (pause * 2).min(Duration::from_millis(200));
        }
    }
}
