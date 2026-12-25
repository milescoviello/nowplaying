use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process, test_kill_process};

use crate::config;

const PATIENCE: u32 = 30;

fn forget() {
    let _ = std::fs::remove_file(config::pid_path());
}

pub fn run() -> Result<(), String> {
    let Ok(written) = std::fs::read_to_string(config::pid_path()) else {
        println!("no daemon running");
        return Ok(());
    };
    let Some(pid) = written.trim().parse().ok().and_then(Pid::from_raw) else {
        forget();
        return Err("unreadable pidfile; removed".to_string());
    };
    match kill_process(pid, Signal::TERM) {
        Err(Errno::SRCH) => {
            forget();
            println!("daemon was not running (stale pidfile)");
            return Ok(());
        }
        Err(error) => return Err(format!("can't stop pid {pid}: {error}")),
        Ok(()) => {}
    }
    for _ in 0..PATIENCE {
        if test_kill_process(pid).is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    forget();
    let _ = std::fs::remove_file(config::socket_path());
    println!("daemon {pid} stopped");
    Ok(())
}
