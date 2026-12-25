use std::io::{self, IsTerminal, stdin};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::termios::{LocalModes, OptionalActions, SpecialCodeIndex, Termios, tcgetattr, tcsetattr};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Backspace,
    Escape,
    Letter(char),
}

pub struct Keyboard {
    before: Option<Termios>,
    unbuffered: Option<Termios>,
}

fn sequence_length(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('\x1b')?;
    if let Some(rest) = rest.strip_prefix('[') {
        let end = rest.find(|letter: char| !(' '..='?').contains(&letter))?;
        return ('@'..='~').contains(&rest[end..].chars().next()?).then_some(end + 3);
    }
    rest.strip_prefix('O')?.chars().next().map(|letter| 2 + letter.len_utf8())
}

fn named(sequence: &str) -> Option<Key> {
    Some(match &sequence[1..] {
        "[A" | "OA" => Key::Up,
        "[B" | "OB" => Key::Down,
        "[C" | "OC" => Key::Right,
        "[D" | "OD" => Key::Left,
        "[5~" => Key::PageUp,
        "[6~" => Key::PageDown,
        "[H" | "OH" | "[1~" | "[7~" => Key::Home,
        "[F" | "OF" | "[4~" | "[8~" => Key::End,
        _ => return None,
    })
}

pub fn parse(mut text: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    while let Some(letter) = text.chars().next() {
        if let Some(length) = sequence_length(text) {
            keys.extend(named(&text[..length]));
            text = &text[length..];
            continue;
        }
        keys.push(match letter {
            '\x1b' => Key::Escape,
            '\r' | '\n' => Key::Enter,
            '\x7f' | '\x08' => Key::Backspace,
            _ => Key::Letter(letter),
        });
        text = &text[letter.len_utf8()..];
    }
    keys
}

impl Keyboard {
    pub fn open() -> io::Result<Self> {
        if !stdin().is_terminal() {
            return Ok(Self { before: None, unbuffered: None });
        }
        let before = tcgetattr(stdin())?;
        let mut unbuffered = before.clone();
        unbuffered.local_modes.remove(LocalModes::ECHO | LocalModes::ICANON);
        unbuffered.special_codes[SpecialCodeIndex::VMIN] = 1;
        unbuffered.special_codes[SpecialCodeIndex::VTIME] = 0;
        let keyboard = Self { before: Some(before), unbuffered: Some(unbuffered) };
        keyboard.take();
        Ok(keyboard)
    }

    pub fn take(&self) {
        if let Some(modes) = &self.unbuffered {
            let _ = tcsetattr(stdin(), OptionalActions::Flush, modes);
        }
    }

    pub fn give_back(&self) {
        if let Some(modes) = &self.before {
            let _ = tcsetattr(stdin(), OptionalActions::Drain, modes);
        }
    }

    pub fn wait(&self, pause: Duration) -> io::Result<Vec<Key>> {
        if self.before.is_none() {
            std::thread::sleep(pause);
            return Ok(Vec::new());
        }
        let stdin = stdin();
        let mut ready = [PollFd::new(&stdin, PollFlags::IN)];
        let pause = pause.try_into().map_err(|_| io::ErrorKind::InvalidInput)?;
        if poll(&mut ready, Some(&pause)).unwrap_or(0) == 0 {
            return Ok(Vec::new());
        }
        let mut bytes = [0; 1024];
        match rustix::io::read(&stdin, &mut bytes) {
            Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => Ok(parse(&String::from_utf8_lossy(&bytes[..count]))),
            Err(Errno::INTR) => Ok(Vec::new()),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.give_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequences_are_read_whole() {
        assert_eq!(parse("\x1b[Aj\x1bOB"), [Key::Up, Key::Letter('j'), Key::Down]);
        assert_eq!(parse("\x1b[1;5Cq"), [Key::Letter('q')]);
        assert_eq!(parse("\x1b[5~\x1b[8~\r\x7f"), [Key::PageUp, Key::End, Key::Enter, Key::Backspace]);
        assert_eq!(parse("\x1bé"), [Key::Escape, Key::Letter('é')]);
    }
}
