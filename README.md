# nowplaying

A KDE Plasma 6 panel widget that scrolls the **lyrics of the playing track** through the taskbar, line by line, in
time with the music, and shows **homelab health** when nothing is playing.

```
♪  I watch how the moon sits in the sky in the dark night ← the line being sung
   Shining with the light from the sun                    ← the line coming next
```

```
▤  all 88 services up
   homelab healthy
```

Left-click opens the whole lyrics sheet in a popup: album art, the sung line highlighted and followed, previous /
play-pause / next with a progress bar, and a switch for where the track comes from
([Choosing the source](#choosing-the-source)). Middle-click pins the homelab readout over the lyrics until the next
middle-click. On the desktop the widget lays the lyrics across the wallpaper ([On the desktop](#on-the-desktop)).
Lyrics that are wrong, out of time or missing can be written and tapped into time by hand
([Own lyrics](#own-lyrics)).

## How it works

A daemon works out what is playing and writes a small JSON state file; the widget reads and renders it. The widget
stays trivial and several UIs share one detector.

```
                 ┌── MPRIS (playerctl) ──┐
                 │   what + where + when │
  daemon ────────┤                       ├──> state.json ──> Plasma applet
                 │   Plex / iTunes       │                   (QML)
                 └── LRCLIB (.lrc) ──────┘
```

**The track comes from MPRIS.** `playerctl` reports the title, duration and exact position with no audio capture.
Capturing audio, even a monitor of the speaker output, lights Plasma's microphone indicator.

**MPRIS metadata is a hint, not the truth.** Browsers publish only a page title such as
`▶ Some Artist - Some Song (Official Video)`, so the title is cleaned (play glyph, `(Official Video)`, `- YouTube`)
and split on the dash.

**Real metadata comes from Plex** (`/status/sessions`): artist, album, track and cover art. Plex's answer is accepted
only when its title matches the MPRIS hint, because Plex reports what the server plays, not necessarily what this
machine plays. Otherwise the iTunes Search API (public, no auth) fills in album and artwork.

**Lyrics come from [LRCLIB](https://lrclib.net)** (free, no key). Matching uses artist, title, album and duration;
duration is what separates a radio edit from the album cut. Results are cached on disk, so a repeat play is instant
and works offline. A local lyrics file for the track wins over all of it.

### Choosing the source

| Source | Where the track comes from | Audio capture |
|---|---|---|
| `mpris` | player metadata only | never |
| `auto` | player metadata; failing that, fingerprinting the speaker output while something plays here, else the mic | whenever no player describes the track |
| `loopback` | fingerprinting the speaker output | always |
| `mic` | fingerprinting the room | always |

Fingerprinting sends audio fingerprints to Shazam, and holding the device open keeps Plasma's recording indicator
on, which is why the autostart entry runs `mpris`. The visualizers are the one exception to "never": when turned on
they listen to the speaker output while a track plays. Nothing leaves the machine, and both are off by default.

The source can be switched while the daemon runs, from the popup or by writing one of those words to
`~/.config/nowplaying/source`; the daemon picks it up within a few seconds and keeps it across restarts. **A saved
choice wins over `--source`**, because autostart passes the same `--source` at every login; `--source` applies only
while nothing is saved.

### Timing

Each line is found by binary search over the `.lrc` timestamps and positioned by the music, not a fixed scroll speed:

- A line slides up **before** it is sung (300 ms by default) so it settles on the downbeat.
- A line wider than the strip creeps sideways just far enough to show its tail as the line ends.
- Rapid-fire lines shrink their own lead-in instead of jumping in early.

### When nothing is playing

The widget shows homelab health from [Uptime Kuma](https://github.com/louislam/uptime-kuma): a rack glyph and
`all N services up`, or the names of whatever is down in the theme's error colour. Kuma has no unauthenticated
status API without a published status page, and `/metrics` needs an API key, so instead of storing another
credential the daemon reads `kuma.db` **read-only** over existing SSH:

```
this machine ──ssh──> Proxmox node ──pct exec──> sqlite3 (read-only)
```

The daemon decides when the idle display takes over (no player, nothing identified, or paused or silent for more
than 15 s) and publishes one `idle_active` flag that every UI obeys.

## On the desktop

On the desktop the lyrics sheet sits on the wallpaper: the sung line a little above the middle, the rest fading
towards the edges, the track and cover above and a progress hairline below.

- White text with a soft shadow; *Show background* in the edit handle adds a frame and theme colours for busy
  wallpapers.
- The type scales with the widget.
- Hover shows elapsed time, previous / play-pause / next, and the original-script switch for transliterated lyrics.
- Lyrics without timings are shown whole, to scroll by hand.
- The homelab readout and middle-click pinning work as in the panel.
- An optional visualizer (off by default) draws bars along the bottom.

QML has no audio capture, so the daemon listens for the visualizer and streams the bars over localhost while the
widget watches. It answers on a random port, only to requests carrying the token in
`$XDG_RUNTIME_DIR/nowplaying.vis` (readable by the user only), so a web page cannot switch capture on. Capture stops
within seconds of the widget hanging up.

## Own lyrics

Own lyrics are kept one file per track in `~/.local/share/nowplaying/lyrics/`; a track with a file there never asks
LRCLIB.

```
~/.local/share/nowplaying/lyrics/
  Some Artist - Some Song.lrc      ← synced: a [mm:ss.xx] before each line
  Other Artist - Other Song.txt    ← plain text, no timings
```

- Files match by name loosely (case, punctuation and spacing ignored), so files from another player work as they
  are. With both, the `.lrc` wins.
- Timings make it synced; none make it a plain sheet; an empty file marks the track instrumental. `[offset:]` is
  honoured.
- Adding, changing or removing a file takes effect within a second or so. Remove it to go back to LRCLIB.

The file name is the artist and title after Plex or iTunes filled them in, so the reliable way is to let nowplaying
create it:

| Command | |
|---|---|
| `nowplaying lyrics edit` | the playing track's lyrics in `$EDITOR`: its own file, or the lyrics showing now with their timings |
| `nowplaying lyrics import FILE` | a `.lrc` or plain text file as the track's lyrics (`--force` replaces saved ones) |
| `nowplaying lyrics path` | where the track's lyrics are kept, or would be |

`e` in the TUI does the same as `lyrics edit`. Lyrics shown in Latin letters are saved in their own script.

### Syncing lyrics to the track

`s` in the TUI syncs the showing lyrics as the track plays: press enter as each line starts.

- Synced lyrics keep their timings and the marker starts at the next line to be sung, so only the stretch that is off
  needs tapping. A sheet off by a constant amount needs only `-` or `+`.
- A plain sheet starts from the top. The blank between stanzas is a line too.
- A tap that puts other lines out of order clears their times for re-tapping; backspace restores them.
- `w` saves once every line with words has a time. Every UI follows the new timings from then on.

| Key while syncing | |
|---|---|
| `enter` | the marked line starts now |
| `backspace` | undo the last tap |
| `↑` `↓` `j` `k` | move the marker |
| `←` `→` | track back or forward 5 s |
| `0` | track back to the start |
| `-` `+` | every line 0.1 s earlier or later |
| `w` | save |
| `esc` | leave without saving (twice with unsaved taps) |

Timings use the same clock the lyrics are shown by. Seeking needs a local player; after a seek, a tap waits until
the daemon has seen it land.

## Install

Requires a Rust toolchain, KDE Plasma 6 and `playerctl`; `parec` only for fingerprinting and the visualizers, and
Qt's `qml` program only for the overlay.

```bash
git clone https://github.com/milescoviello/nowplaying && cd nowplaying
cargo build --release
install -Dm755 target/release/nowplaying ~/.local/bin/nowplaying
kpackagetool6 --type Plasma/Applet --install plasmoid   # the widget
nowplaying daemon --source mpris
```

Add the widget to a panel or the desktop. For start at login, put a `.desktop` file running
`nowplaying daemon --source mpris` in `~/.config/autostart/`.

### Optional: Plex metadata

`~/.config/nowplaying/plex.env` (mode 600):

```
PLEX_URL=http://plex-host:32400
PLEX_TOKEN=token
```

Without it, album and artwork come from iTunes.

### Lyrics in Latin letters

Lyrics in other scripts are shown transliterated (not translated): pinyin for Chinese, AnyAscii for the rest. Latin
text inside a line is left as written, and the original is published as `lyrics_original` for the popup's
character-set button. `NOWPLAYING_TRANSLITERATE=0` turns it off.

Japanese needs a dictionary, because context picks a kanji's reading (250 MB, read from disk as needed); without it
Japanese is left as is:

```bash
mkdir -p ~/.local/share/nowplaying/unidic
curl -L https://files.pythonhosted.org/packages/source/u/unidic-lite/unidic-lite-1.0.8.tar.gz |
  tar xz --strip-components=3 -C ~/.local/share/nowplaying/unidic unidic-lite-1.0.8/unidic_lite/dicdir
```

`NOWPLAYING_UNIDIC` names another folder.

### Optional: homelab health

Set in the environment or in `~/.config/nowplaying/fleet.env` (`KEY=value` lines):

| Variable | Default |
|---|---|
| `NOWPLAYING_PVE_HOST` | none: SSH target of the Proxmox node, e.g. `root@pve-node` |
| `NOWPLAYING_KUMA_CTID` | none: the Kuma LXC's container id |
| `NOWPLAYING_KUMA_DB` | `file:/opt/uptime-kuma/data/kuma.db?mode=ro` |
| `NOWPLAYING_FLEET_POLL` | `120` (seconds) |

Needs passwordless SSH to the node. Unset or unreachable, the widget says so and carries on.

## Commands

| Command | |
|---|---|
| `nowplaying daemon --source mpris` | run the detector (no audio capture) |
| `nowplaying daemon --source auto` | MPRIS first, fingerprinting as fallback |
| `nowplaying status` | current state as JSON |
| `nowplaying sources` | list audio sources |
| `nowplaying tui` | the popup in a terminal (also plain `nowplaying`) |
| `nowplaying lyrics edit` / `import FILE` / `path` | own lyrics for the playing track |
| `nowplaying overlay` | floating desktop HUD |
| `nowplaying stop` | stop the daemon |

`nowplaying tui` reads the daemon's socket and never starts one, so a stopped daemon shows as not running instead of
being replaced by one that listens.

| Key | |
|---|---|
| `space` `n` `p` | play/pause, next, previous (only when a local player has the track) |
| `1` `2` `3` `4` | source: Player, Auto, Speaker, Mic |
| `o` | original script or Latin letters |
| `h` | pin the homelab readout |
| `v` | spectrum visualizer (listens to the speaker output while shown; nothing leaves the machine) |
| `e` | write or fix the lyrics in `$EDITOR` |
| `s` | sync the lyrics to the track |
| `↑` `↓` `j` `k` `PgUp` `PgDn` `Home` `End` | scroll; following resumes 4 s later |
| `?` | keys and sources |
| `q` | quit |

## Fingerprinting

The `auto`, `loopback` and `mic` sources identify audio no player describes (a game, a stream, a phone across the
room) through Shazam, and recover the **playback position** as well as the track. The fingerprint covers a 10 s
window from the middle of the clip and Shazam reports `offset`, where that window starts in the track, so for a clip
of length `L`:

```
position at end of clip = offset + L/2 + SEGMENT/2 + capture_latency
```

Measured against playback from a known offset, this lands within **±0.01 s**. `CLIP_SECONDS` must stay
≥ `SEGMENT_SECONDS`. Repetitive passages can make Shazam match a different occurrence of the same music, so a
measurement more than 3 s off the running clock needs a second one to confirm it; a miss mid-track keeps the current
track.

## Notes

**QML cannot read local files over `XMLHttpRequest`** unless the session exports `QML_XHR_ALLOW_FILE_READ=1`, so the
applet reads the state file through a `Plasma5Support` executable poll. A `?t=` cache-buster on a `file://` URL
becomes part of the file name.

**plasmashell caches applet QML.** After `kpackagetool6 --upgrade` the panel keeps the old copy until plasmashell
restarts. `plasmawindowed org.kde.nowplaying` shows the QML errors the panel swallows.

## The state file is an interface

The daemon writes its state atomically to `~/.cache/nowplaying/state.json` on every change. These keys are stable:

| Key | |
|---|---|
| `artist` `title` `album` | current track |
| `anchor_wall` `anchor_pos` | position anchor (below) |
| `playing` `duration` | transport state |
| `source_pref` | `mpris` `auto` `loopback` `mic`, or a device name from `--source` |
| `player` | playerctl instance playing it, for `playerctl --player`; empty when nothing local plays it |
| `lyrics` | `[[seconds, text], ...]`, sorted; Latin letters when transliterated |
| `lyrics_original` | same timings in the original script when transliterated, else `[]` |
| `lyrics_synced` | false = plain text only |
| `lyrics_plain` | the whole text without timings |
| `lyrics_plain_original` | the same in the original script when transliterated, else empty |
| `lyrics_source` | `lrclib` or `own`, either with `-instrumental`; empty when none were found |
| `lyrics_file` | where the track's own lyrics are kept, or would be |
| `cover_file` | local path to artwork, or empty |
| `idle_active` `idle_kind` `idle_line1` `idle_line2` `idle_ok` | idle display |
| `vis_listening` | the daemon is listening for the desktop visualizer |

**Position is an anchor, not a ticking number.** The daemon writes `(anchor_wall, anchor_pos)` and each reader
interpolates, which keeps the file quiet and lets every UI animate at its own frame rate:

```
position = playing ? anchor_pos + (now - anchor_wall) : anchor_pos
```

## Layout

```
src/
  main.rs             command line
  daemon/             detection loop, timing, loading, unix socket
  state.rs            shared state, anchor-based position
  mpris.rs            playerctl source and title cleanup
  enrich.rs           Plex / iTunes metadata and artwork
  lyrics.rs, lrclib.rs, own.rs     LRC parser, LRCLIB client and cache, own files
  editor.rs, draft.rs              own lyrics in $EDITOR, and the terminal view's sync
  translit/           other scripts in Latin letters: pinyin, MeCab dictionary reader, romaji
  fleet.rs            Uptime Kuma health via ssh and sqlite
  audio.rs            capture and loudness (fingerprinting)
  fingerprint.rs, recognizer.rs    Shazam signatures, lookups and offset maths
  spectrum.rs, visualizer.rs       the visualizers' listener, bar maths and feed
  tui/, overlay.rs    optional UIs
overlay/              the overlay's window (QML)
plasmoid/             the Plasma 6 applet (QML)
data/                 pinyin tables and third-party licences
check.sh              format, lints, tests and a scan for private addresses
```

More projects: [milescoviello.com](https://milescoviello.com)
