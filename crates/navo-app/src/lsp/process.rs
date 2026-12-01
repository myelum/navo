//! Subprocess lifecycle for one opt-in language server: spawns directly without a shell, confines
//! the process tree (process group on Unix, kill-on-close Job Object on Windows), and guarantees
//! unconditional termination + reaping when the client drops.

use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::client::LspError;

/// Poll interval while waiting for a graceful `exit` after `shutdown`.
const EXIT_POLL: Duration = Duration::from_millis(10);

/// Owns a spawned language server process and its OS process-tree handle.
pub struct LspProcess {
    child: Child,
    reaped: bool,
    #[cfg(windows)]
    job: navo_shell::KillJob,
}

impl LspProcess {
    /// Spawns `exe` with `args` in `cwd`, piping stdin/stdout and discarding stderr so verbose
    /// server logs can never deadlock a full pipe buffer.
    pub fn spawn(
        exe: &Path,
        args: &[String],
        cwd: &Path,
    ) -> Result<(Self, ChildStdin, ChildStdout), LspError> {
        let mut command = Command::new(exe);
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut process = spawn_confined(&mut command)?;
        let Some(stdin) = process.child.stdin.take() else {
            process.terminate(Duration::ZERO);
            return Err(LspError::Spawn("lsp child stdin was not piped".to_owned()));
        };
        let Some(stdout) = process.child.stdout.take() else {
            process.terminate(Duration::ZERO);
            return Err(LspError::Spawn("lsp child stdout was not piped".to_owned()));
        };
        Ok((process, stdin, stdout))
    }

    /// Returns the OS process id of the spawned server.
    #[cfg(test)]
    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Waits up to `grace` for the server to exit cleanly, then kills the entire process tree
    /// and reaps the child so it can never outlive the viewer or leave a zombie behind.
    pub fn terminate(&mut self, grace: Duration) {
        if self.reaped {
            return;
        }
        let deadline = Instant::now() + grace;
        let mut exited = false;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    exited = true;
                    break;
                }
                Ok(None) if Instant::now() < deadline => thread::sleep(EXIT_POLL),
                _ => break,
            }
        }
        kill_tree(self);
        if !exited {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        self.reaped = true;
    }
}

impl Drop for LspProcess {
    fn drop(&mut self) {
        self.terminate(Duration::ZERO);
    }
}

#[cfg(unix)]
fn spawn_confined(command: &mut Command) -> Result<LspProcess, LspError> {
    use std::os::unix::process::CommandExt as _;
    command.process_group(0);
    let child = command
        .spawn()
        .map_err(|error| LspError::Spawn(error.to_string()))?;
    Ok(LspProcess {
        child,
        reaped: false,
    })
}

#[cfg(windows)]
fn spawn_confined(command: &mut Command) -> Result<LspProcess, LspError> {
    let (mut child, job) = navo_shell::spawn_in_kill_job(command)
        .map_err(|error| LspError::Spawn(error.to_string()))?;
    let Some(job) = job else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(LspError::Spawn(
            "the LSP server could not be placed in a Job Object".to_owned(),
        ));
    };
    Ok(LspProcess {
        child,
        reaped: false,
        job,
    })
}

#[cfg(unix)]
fn kill_tree(process: &LspProcess) {
    if let Ok(pid) = libc::pid_t::try_from(process.child.id()) {
        // SAFETY: kill takes no pointers; negative pid targets the server's process group.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(windows)]
fn kill_tree(process: &LspProcess) {
    let _ = process.job.terminate();
}
