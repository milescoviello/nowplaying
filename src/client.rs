use std::io::{self, BufRead, BufReader};
use std::os::unix::net::UnixStream;

use crate::config;
use crate::state::State;

pub fn connect() -> io::Result<UnixStream> {
    UnixStream::connect(config::socket_path())
}

pub fn states(stream: UnixStream) -> impl Iterator<Item = State> {
    let lines = BufReader::new(stream).lines().map_while(Result::ok);
    lines.filter_map(|line| serde_json::from_str(&line).ok())
}

pub fn now() -> Result<State, String> {
    let stream = connect().map_err(|_| format!("daemon not running ({})", config::START_HINT))?;
    states(stream).next().ok_or_else(|| "no state received".to_string())
}
