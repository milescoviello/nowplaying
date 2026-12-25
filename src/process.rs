use std::io;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};

pub fn output(command: &mut Command, limit: Duration) -> io::Result<Output> {
    let child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let pid = Pid::from_child(&child);
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || done.send(child.wait_with_output()));
    finished.recv_timeout(limit).unwrap_or_else(|_| {
        let _ = kill_process(pid, Signal::KILL);
        Err(io::ErrorKind::TimedOut.into())
    })
}

pub fn text(program: &str, arguments: &[&str], limit: Duration) -> Option<String> {
    let output = output(Command::new(program).args(arguments), limit).ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_gives_its_output_or_runs_out_of_time() {
        assert_eq!(text("echo", &["hi"], Duration::from_secs(5)).as_deref(), Some("hi\n"));
        assert_eq!(text("false", &[], Duration::from_secs(5)), None);
        let late = output(Command::new("sleep").arg("30"), Duration::from_millis(50));
        assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
