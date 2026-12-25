mod accent;
mod actions;
mod bars;
mod keys;
mod row;
mod screen;
mod sheet;
mod sync;
mod view;

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::draft::Draft;
use crate::spectrum::{self, Listener, Spectrum};
use crate::state::State;
use crate::{client, editor};
use accent::PLAIN;
use keys::{Key, Keyboard};
use row::Rgb;
use screen::Screen;
use sheet::Wrapped;
use view::View;

const FPS: u32 = 15;
const RETRY: Duration = Duration::from_secs(2);
// The daemon sends its state every 5 s even when nothing changes.
const STALE: Duration = Duration::from_secs(20);
const FLASH: Duration = Duration::from_secs(3);

struct Heard {
    state: Arc<State>,
    alive: Option<bool>,
    at: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    Connecting,
    Down,
    Quiet,
    Up,
}

struct Tui {
    heard: Arc<Mutex<Heard>>,
    flash: Option<(String, Instant)>,
    requested: Option<(String, Instant)>,
    pinned: bool,
    original: bool,
    help: bool,
    editing: bool,
    quit: bool,
    scroll: Option<usize>,
    scrolled_at: Instant,
    sheet: (String, usize, View),
    top: usize,
    room: usize,
    wrapped: Wrapped,
    draft: Option<Draft>,
    seeking: Option<(f64, Instant)>,
    confirm: Option<(Key, Instant)>,
    accent: Rgb,
    cover: String,
    visualizer: bool,
    listener: Listener,
    spectrum: Spectrum,
    due: Instant,
}

fn held(heard: &Mutex<Heard>) -> MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// It never starts a daemon: the default source would open the microphone as soon as nothing plays.
fn follow_daemon(heard: &Mutex<Heard>) {
    loop {
        for state in client::connect().into_iter().flat_map(client::states) {
            *held(heard) = Heard { state: Arc::new(state), alive: Some(true), at: Instant::now() };
        }
        held(heard).alive = Some(false);
        std::thread::sleep(RETRY);
    }
}

impl Tui {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            heard: Arc::new(Mutex::new(Heard { state: Arc::default(), alive: None, at: now })),
            flash: None,
            requested: None,
            pinned: false,
            original: false,
            help: false,
            editing: false,
            quit: false,
            scroll: None,
            scrolled_at: now,
            sheet: (String::new(), 0, View::Message),
            top: 0,
            room: 0,
            wrapped: Wrapped::default(),
            draft: None,
            seeking: None,
            confirm: None,
            accent: PLAIN,
            cover: String::new(),
            visualizer: false,
            listener: Listener::default(),
            spectrum: Spectrum::new(),
            due: now,
        }
    }

    fn daemon(&self) -> (Arc<State>, Link) {
        let heard = held(&self.heard);
        let link = match heard.alive {
            None => Link::Connecting,
            Some(false) => Link::Down,
            Some(true) if heard.at.elapsed() > STALE => Link::Quiet,
            Some(true) => Link::Up,
        };
        (Arc::clone(&heard.state), link)
    }

    fn say(&mut self, text: impl Into<String>) {
        self.flash = Some((text.into(), Instant::now() + FLASH));
    }

    fn edit(&mut self, screen: &mut Screen, keyboard: &Keyboard) -> io::Result<()> {
        let (state, _) = self.daemon();
        screen.leave()?;
        keyboard.give_back();
        let said = editor::edit(&state).unwrap_or_else(|problem| problem);
        keyboard.take();
        screen.enter()?;
        self.say(said);
        Ok(())
    }

    fn pause(&mut self) -> Duration {
        let rate = if self.listener.started() { spectrum::FPS } else { FPS };
        let now = Instant::now();
        self.due = (self.due + Duration::from_secs(1) / rate).max(now);
        self.due - now
    }

    fn run(&mut self, stopped: &AtomicBool) -> io::Result<()> {
        let keyboard = Keyboard::open()?;
        let mut screen = Screen::open()?;
        while !self.quit && !stopped.load(Ordering::Relaxed) {
            if std::mem::take(&mut self.editing) {
                self.edit(&mut screen, &keyboard)?;
            }
            let (width, height) = screen.size();
            screen.show(self.render(width, height))?;
            let pause = self.pause();
            for key in keyboard.wait(pause)? {
                self.press(key);
            }
        }
        Ok(())
    }
}

pub fn run() -> Result<(), String> {
    let stopped = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(signal, Arc::clone(&stopped)).map_err(|error| error.to_string())?;
    }
    let mut tui = Tui::new();
    let heard = Arc::clone(&tui.heard);
    std::thread::spawn(move || follow_daemon(&heard));
    tui.run(&stopped).map_err(|error| error.to_string())
}
