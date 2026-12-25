mod audio;
mod client;
mod clock;
mod config;
mod daemon;
mod draft;
mod editor;
mod enrich;
mod files;
mod fingerprint;
mod fleet;
mod http;
mod lrclib;
mod lyrics;
mod mpris;
mod overlay;
mod own;
mod process;
mod recognizer;
mod spectrum;
mod state;
mod stop;
mod text;
mod translit;
mod tui;
mod visualizer;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use serde_json::json;

#[derive(Parser)]
#[command(version, about = "Detect the song that's playing and follow its lyrics in real time")]
struct Options {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Args)]
struct Listen {
    #[arg(
        long,
        default_value = "auto",
        help = "mpris | auto | loopback | mic | <pactl source name> (mpris never records; auto records when no player says what is on)"
    )]
    source: String,
}

#[derive(Subcommand)]
enum Action {
    #[command(about = "the popup in a terminal: lyrics, controls, source (default)")]
    Tui,
    #[command(about = "floating desktop HUD that stays on top")]
    Overlay {
        #[command(flatten)]
        listen: Listen,
        #[arg(long, help = "ignore the mouse (control it from the tray icon)")]
        click_through: bool,
        #[arg(long, help = "install the KWin rule that keeps it above other windows")]
        install_kwin_rule: bool,
    },
    #[command(about = "run the detection daemon in the foreground")]
    Daemon {
        #[command(flatten)]
        listen: Listen,
        #[arg(short, long)]
        verbose: bool,
    },
    #[command(about = "print the current state as JSON")]
    Status,
    #[command(about = "lyrics of your own for the track playing", subcommand)]
    Lyrics(OwnLyrics),
    #[command(about = "list the audio sources")]
    Sources,
    #[command(about = "stop a running daemon")]
    Stop,
}

#[derive(Subcommand)]
enum OwnLyrics {
    #[command(about = "write them, or fix the ones showing, in $EDITOR")]
    Edit,
    #[command(about = "use a .lrc or plain text file")]
    Import {
        file: PathBuf,
        #[arg(long, help = "replace lyrics of your own already saved")]
        force: bool,
    },
    #[command(about = "print the file they're kept in")]
    Path,
}

fn status() -> Result<(), String> {
    let state = client::now()?;
    let mut shown = serde_json::to_value(&state).map_err(|error| error.to_string())?;
    shown["lyrics"] = json!(format!("<{} synced lines>", state.lyrics.len()));
    shown["lyrics_original"] = json!(format!("<{} lines>", state.lyrics_original.len()));
    shown["lyrics_plain"] = json!(format!("<{} chars>", state.lyrics_plain.chars().count()));
    shown["lyrics_plain_original"] = json!(format!("<{} chars>", state.lyrics_plain_original.chars().count()));
    shown["position"] = json!((state.position() * 100.0).round() / 100.0);
    println!("{shown:#}");
    Ok(())
}

fn own_lyrics(action: &OwnLyrics) -> Result<(), String> {
    let state = client::now()?;
    let said = match action {
        OwnLyrics::Path => editor::target(&state)?.display().to_string(),
        OwnLyrics::Edit => editor::edit(&state)?,
        OwnLyrics::Import { file, force } => editor::import(&state, file, *force)?,
    };
    println!("{said}");
    Ok(())
}

fn sources() {
    let shown = |name: Option<String>| name.unwrap_or_else(|| "none".to_string());
    println!("default sink monitor : {}", shown(audio::default_monitor()));
    println!("default microphone   : {}", shown(audio::default_mic()));
    println!("sink currently busy  : {}", audio::sink_is_busy());
    let (chosen, why) = audio::resolve("auto");
    println!("auto would pick      : {}  ({why})\n\nall sources:", shown(chosen));
    for source in audio::sources() {
        println!("  [{:>3}] {:<7} {}", source.index, if source.monitor { "monitor" } else { "mic" }, source.name);
    }
}

fn run(options: &Options) -> Result<(), String> {
    match options.action.as_ref().unwrap_or(&Action::Tui) {
        Action::Tui => tui::run(),
        Action::Overlay { install_kwin_rule: true, .. } => overlay::install_rule(),
        Action::Overlay { listen, click_through, .. } => overlay::run(&listen.source, *click_through),
        Action::Daemon { listen, verbose } => daemon::run(&listen.source, *verbose),
        Action::Status => status(),
        Action::Lyrics(action) => own_lyrics(action),
        Action::Sources => {
            sources();
            Ok(())
        }
        Action::Stop => stop::run(),
    }
}

fn main() -> ExitCode {
    match run(&Options::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_applet_metadata_can_be_read() {
        let metadata: serde_json::Value = serde_json::from_str(include_str!("../plasmoid/metadata.json")).unwrap();
        assert_eq!(metadata["KPlugin"]["Id"], "org.kde.nowplaying");
    }
}
