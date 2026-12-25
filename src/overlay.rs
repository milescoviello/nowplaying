use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::editor::found_in_path;
use crate::{client, config, process};

const PAGE: &str = include_str!("../overlay/Overlay.qml");
const TRAY_ICON: &str = include_str!("../overlay/tray.svg");
const RULE: &str = "nowplaying-overlay";
const RULES_FILE: &str = "kwinrulesrc";
const CHECK: Duration = Duration::from_millis(500);
const CHECKS_PER_REVIVAL: u32 = 4;
const PATIENCE: Duration = Duration::from_secs(5);
// The overlay runs in Qt's own QML program, so KWin has to know it by its title.
const RULE_SETTINGS: [(&str, &str); 9] = [
    ("Description", "nowplaying overlay: keep above"),
    ("above", "true"),
    ("aboverule", "2"),
    ("skiptaskbar", "true"),
    ("skiptaskbarrule", "2"),
    ("skippager", "true"),
    ("skippagerrule", "2"),
    ("title", "nowplaying overlay"),
    ("titlematch", "1"),
];

fn qml_runtime() -> Result<PathBuf, String> {
    if found_in_path("qml6") {
        return Ok(PathBuf::from("qml6"));
    }
    let places = ["/usr/lib64/qt6/bin/qml", "/usr/lib/qt6/bin/qml", "/usr/lib/x86_64-linux-gnu/qt6/bin/qml"];
    let found = places.iter().map(PathBuf::from).find(|path| path.is_file());
    found.ok_or_else(|| "the overlay needs Qt's qml program (qt6-declarative)".to_string())
}

fn start_daemon(source: &str) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut daemon = Command::new(program);
    daemon.args(["daemon", "--source", source]).process_group(0);
    daemon.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut daemon = daemon.spawn().map_err(|error| format!("could not start the daemon: {error}"))?;
    std::thread::spawn(move || daemon.wait());
    Ok(())
}

fn open(click_through: bool) -> Result<Child, String> {
    let page = config::overlay_page_path();
    let written = std::fs::write(&page, PAGE).and_then(|()| std::fs::write(page.with_extension("svg"), TRAY_ICON));
    written.map_err(|error| format!("{}: {error}", page.display()))?;
    std::fs::create_dir_all(config::config_dir()).map_err(|error| error.to_string())?;
    let url = |path: PathBuf| format!("file://{}", path.display());
    let mut qml = Command::new(qml_runtime()?);
    qml.args(["--apptype", "widget"]).arg(&page).arg("--");
    qml.args([url(config::state_file()), url(config::config_dir().join("overlay.json"))]);
    qml.arg(if click_through { "click-through" } else { "" });
    qml.env("QML_XHR_ALLOW_FILE_READ", "1").env("QML_XHR_ALLOW_FILE_WRITE", "1");
    qml.spawn().map_err(|error| format!("could not start the overlay: {error}"))
}

pub fn run(source: &str, click_through: bool) -> Result<(), String> {
    let mut window = open(click_through)?;
    for check in 0_u32.. {
        if let Some(status) = window.try_wait().map_err(|error| error.to_string())? {
            return if status.success() { Ok(()) } else { Err(format!("the overlay ended with {status}")) };
        }
        if check % CHECKS_PER_REVIVAL == 0 && client::connect().is_err() {
            start_daemon(source)?;
        }
        std::thread::sleep(CHECK);
    }
    Ok(())
}

fn kconfig(program: &str, group: &str, arguments: &[&str]) -> Result<String, String> {
    let fixed = ["--file", RULES_FILE, "--group", group, "--key"];
    let output = process::text(program, &[&fixed[..], arguments].concat(), PATIENCE);
    output.ok_or_else(|| format!("{program} failed; is this Plasma 6?"))
}

pub fn install_rule() -> Result<(), String> {
    for (key, value) in RULE_SETTINGS {
        kconfig("kwriteconfig6", RULE, &[key, value])?;
    }
    let known = kconfig("kreadconfig6", "General", &["rules"])?;
    let mut rules: Vec<&str> = known.trim().split(',').filter(|rule| !rule.is_empty()).collect();
    if !rules.contains(&RULE) {
        rules.push(RULE);
    }
    kconfig("kwriteconfig6", "General", &["rules", &rules.join(",")])?;
    kconfig("kwriteconfig6", "General", &["count", &rules.len().to_string()])?;
    println!("KWin rule '{RULE}' installed");
    let reloaded = process::text("qdbus6", &["org.kde.KWin", "/KWin", "reconfigure"], PATIENCE).is_some();
    println!("{}", if reloaded { "KWin reloaded" } else { "run 'qdbus6 org.kde.KWin /KWin reconfigure' to apply" });
    Ok(())
}
