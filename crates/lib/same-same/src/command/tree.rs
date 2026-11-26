//! The tree of a run: the program that the runner started and every process
//! that the program starts, which all end when the tree is dropped, at the
//! limit, after the program ended or failed, on an early return and in a
//! panic.
//!
//! On Unix the program joins a process group whose leader is a keeper, a
//! `/bin/sh` that waits for the end of its standard input, a pipe that only
//! the runner holds, and then kills its group with itself. The keeper holds
//! the group's id for the whole run, so the signal never reaches a group
//! that took the id after the program was reaped, and the kernel closes the
//! pipe when the caller's process ends in any way, which ends the group then
//! too. The runner never writes to the pipe, so a keeper that died raises
//! no `SIGPIPE` in the caller. A process that leaves the group, such as a
//! daemon that calls `setsid`, runs on.
//!
//! On Windows the tree stops a program that still runs with `taskkill /T`,
//! which ends each process whose parent still runs, and then kills the
//! program; it stops nothing after the program ended by itself.

use std::{
    io,
    process::{self, Child, ExitStatus},
    thread,
    time::{Duration, Instant},
};

/// The keeper's script: it ignores every signal that it can, which a
/// member of its group could send the whole group, all but KILL and STOP,
/// which no process can ignore, and the signals that the C library keeps for
/// its own use, such as 32 and 33 of glibc, says that it is ready with a line, waits for
/// the end of its standard input, and kills its process group, itself with
/// it. `command` keeps a signal that a shell can't ignore from ending it.
#[cfg(unix)]
const KEEPER: &str = "i=1; while [ $i -lt 65 ]; do \
                      case $i in 9) ;; *) command trap '' $i 2>/dev/null ;; esac; \
                      i=$((i+1)); done; \
                      echo; read line; kill -s KILL 0";

/// How long the tree waits at most for `taskkill`, or for a program that it
/// killed, before it gives up on it.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long the tree waits for the keeper, which ends at once when nothing
/// stopped it, before it kills the group itself.
#[cfg(unix)]
const KEEPER_PATIENCE: Duration = Duration::from_secs(1);

// sokf-implements: NORM-10_AC-5
// sokf-implements: NORM-10_AC-6
/// A program of a run with every process that it starts, which the tree
/// stops when it is dropped.
pub(super) struct Tree {
    child: Child,
    /// The leader of the program's process group, whose standard input the
    /// tree closes to kill the group.
    #[cfg(unix)]
    keeper: Child,
}

impl Tree {
    /// Starts `command` in a tree of its own.
    pub(super) fn spawn(command: &mut process::Command) -> io::Result<Tree> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let mut keeper = keeper()?;
            // The program starts only once the keeper ignores the signals
            // that a member of its group could send it.
            let ready = ready(&mut keeper);
            let group = ready.and_then(|()| i32::try_from(keeper.id()).map_err(io::Error::other));
            let child = group.and_then(|group| command.process_group(group).spawn());
            match child {
                Ok(child) => Ok(Tree { child, keeper }),
                Err(error) => {
                    end_keeper(&mut keeper);
                    Err(error)
                }
            }
        }
        #[cfg(not(unix))]
        {
            Ok(Tree {
                child: command.spawn()?,
            })
        }
    }

    /// The program that the tree started.
    pub(super) fn child(&mut self) -> &mut Child {
        &mut self.child
    }

    /// Closes the keeper's standard input as the end of the caller's
    /// process closes it, for a test.
    #[cfg(all(test, unix))]
    pub(super) fn close_keeper(&mut self) {
        drop(self.keeper.stdin.take());
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // sokf-implements: NORM-10_AC-7
        // The keeper kills the group, the program with it, once its pipe
        // closes, as the kernel closes it when the caller's process ends.
        #[cfg(unix)]
        drop(self.keeper.stdin.take());
        // `taskkill` finds no tree under a process that ended, and the
        // handle that the tree holds keeps the program's id from another
        // process until then.
        #[cfg(windows)]
        if matches!(self.child.try_wait(), Ok(None)) {
            taskkill(self.child.id());
        }
        // A program that left its group dies here; the standard library
        // signals no program that it already reaped.
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(unix)]
        end_keeper(&mut self.keeper);
    }
}

/// Starts the keeper of a run's process group, the leader of a new group.
#[cfg(unix)]
fn keeper() -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let keeper = process::Command::new("/bin/sh")
        .args(["-c", KEEPER])
        .current_dir("/")
        .env_clear()
        .stdin(process::Stdio::piped())
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("`/bin/sh`, which stops the processes of a run, doesn't start: {error}"),
            )
        })?;
    #[cfg(test)]
    GROUPS.with(|groups| groups.borrow_mut().push(keeper.id()));
    Ok(keeper)
}

/// Waits for the keeper's line that says that it ignores the signals, for
/// as long as the tree waits for any process, on a thread of its own, which
/// ends when the keeper ends.
#[cfg(unix)]
fn ready(keeper: &mut Child) -> io::Result<()> {
    use std::io::Read;
    let mut output = keeper
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("the keeper has no output"))?;
    let (send, line) = std::sync::mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut byte = [0_u8];
        let _ = send.send(output.read_exact(&mut byte));
    })?;
    match line.recv_timeout(PATIENCE) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(io::Error::other(format!(
            "the keeper of the run didn't start: {error}"
        ))),
        Err(_) => Err(io::Error::other(
            "the keeper of the run didn't start in time",
        )),
    }
}

/// Closes the keeper's standard input and waits for it to kill its group.
/// Where a signal of a member stopped the keeper, or ended it otherwise than
/// by its own KILL, the tree kills the group by its id: a keeper that it
/// hasn't reaped keeps the id from any other group, a group that still has
/// members keeps its id too, and a new group could take the id of an empty
/// one only after the system went round all its ids in that moment. A
/// keeper that something else killed with KILL alone reads as one that
/// killed its group.
#[cfg(unix)]
fn end_keeper(keeper: &mut Child) {
    use std::os::unix::process::ExitStatusExt;
    /// The number of `SIGKILL`, which is 9 on every Unix.
    const KILL: i32 = 9;
    drop(keeper.stdin.take());
    let ended = ended_within(keeper, KEEPER_PATIENCE);
    if ended.is_some_and(|status| status.signal() == Some(KILL)) {
        return;
    }
    kill_group(keeper.id());
    if ended.is_none() {
        let _ = keeper.kill();
        let _ = keeper.wait();
    }
}

/// Sends KILL to the process group `group` with the `kill` of `/bin/sh`.
#[cfg(unix)]
fn kill_group(group: u32) {
    // A group of 0 or 1 would name the caller's own group or every process.
    if group <= 1 {
        return;
    }
    let started = process::Command::new("/bin/sh")
        .args(["-c", "kill -s KILL -- \"-$1\"", "sh", &group.to_string()])
        .current_dir("/")
        .env_clear()
        .stdin(process::Stdio::null())
        .stdout(process::Stdio::null())
        .stderr(process::Stdio::null())
        .spawn();
    if let Ok(mut kill) = started
        && ended_within(&mut kill, PATIENCE).is_none()
    {
        let _ = kill.kill();
        let _ = kill.wait();
    }
}

/// Stops the process `pid` and every process whose parent it is, with
/// `taskkill` from the system's own folder.
#[cfg(windows)]
fn taskkill(pid: u32) {
    use std::os::windows::process::CommandExt;
    /// Starts a console program without a window of its own.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let program = std::path::Path::new(&root)
        .join("System32")
        .join("taskkill.exe");
    let started = process::Command::new(program)
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(process::Stdio::null())
        .stdout(process::Stdio::null())
        .stderr(process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Ok(mut taskkill) = started
        && ended_within(&mut taskkill, PATIENCE).is_none()
    {
        let _ = taskkill.kill();
        let _ = taskkill.wait();
    }
}

/// How a child ended, where it ends within `patience`, which reaps it.
fn ended_within(child: &mut Child, patience: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < patience => {}
            _ => return None,
        }
        thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

#[cfg(all(test, unix))]
thread_local! {
    /// The process groups of the runs of this thread.
    static GROUPS: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The process groups of the runs that this thread started since it last
/// asked, for a test.
#[cfg(all(test, unix))]
pub(super) fn groups_started_here() -> Vec<u32> {
    GROUPS.with(|groups| std::mem::take(&mut *groups.borrow_mut()))
}
