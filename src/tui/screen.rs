use std::io::{self, IsTerminal, Write, stdout};

use rustix::termios::tcgetwinsize;

use super::row::{Colours, Row};

const ENTER: &str = "\x1b[?1049h\x1b[?25l\x1b[H\x1b[2J";
const LEAVE: &str = "\x1b[?25h\x1b[?1049l";

pub struct Screen {
    colours: Colours,
    shown: Vec<String>,
    size: (usize, usize),
}

fn colours() -> Colours {
    let set = |name: &str| std::env::var(name).unwrap_or_default().to_lowercase();
    match (set("COLORTERM").as_str(), set("TERM").as_str()) {
        _ if !set("NO_COLOR").is_empty() => Colours::None,
        (_, "dumb") => Colours::None,
        ("truecolor" | "24bit", _) => Colours::All,
        _ => Colours::Indexed,
    }
}

fn write(text: &str) -> io::Result<()> {
    let mut out = stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}

impl Screen {
    pub fn open() -> io::Result<Self> {
        let mut screen = Self { colours: colours(), shown: Vec::new(), size: (0, 0) };
        screen.enter()?;
        Ok(screen)
    }

    pub fn enter(&mut self) -> io::Result<()> {
        self.shown.clear();
        if stdout().is_terminal() { write(ENTER) } else { Ok(()) }
    }

    pub fn leave(&self) -> io::Result<()> {
        if stdout().is_terminal() { write(LEAVE) } else { Ok(()) }
    }

    pub fn size(&self) -> (usize, usize) {
        let size = tcgetwinsize(stdout()).ok().filter(|size| size.ws_col > 0 && size.ws_row > 0);
        size.map_or((80, 24), |size| (usize::from(size.ws_col), usize::from(size.ws_row)))
    }

    pub fn show(&mut self, rows: Vec<Row>) -> io::Result<()> {
        let size = self.size();
        let mut out = String::new();
        if size != self.size {
            self.size = size;
            self.shown.clear();
            out.push_str("\x1b[2J");
        }
        let rows: Vec<String> = rows.iter().map(|row| row.encoded(self.colours)).collect();
        for (index, row) in rows.iter().enumerate().filter(|(index, row)| self.shown.get(*index) != Some(row)) {
            out.push_str(&format!("\x1b[{};1H{row}", index + 1));
        }
        self.shown = rows;
        write(&out)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}
