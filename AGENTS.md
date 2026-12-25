# AGENTS.md

**Reread this file often and never drop a rule from it.** This repository is public: write everything (code,
comments, docs, commits, issues, PRs) as neutral project text for any reader. No personal names, private hosts or
IPs, tokens, local setup details, or "you" addressed to a maintainer. Site-specific settings come from the
environment or a file under `~/.config/nowplaying/`, never from defaults in the code.

KDE Plasma 6 lyrics widget plus the daemon that feeds it. See [README.md](README.md).

## Check before every push

`./check.sh` (rustfmt, clippy with warnings as errors, tests, no private addresses or home paths) must
pass. CI runs it on every PR. After a QML change, run `plasmawindowed org.kde.nowplaying` to see errors the panel
hides.

## Rules

- No audio capture unless the chosen source or a visible visualizer needs it. `mpris` never captures.
- Nothing captured leaves the machine except Shazam fingerprints for the fingerprinting sources.
- The state file keys listed in the README are an interface: add keys, never rename or drop one.
- The daemon owns every decision (idle takeover, source, timing); UIs only render the state.
- One Rust binary. No unsafe code outside the dictionary's memory map.
- `data/pinyin-*.txt` stay sorted by code point; lookups search them as they are.

## Code

- Every function does what it says or fails with a clear error. No fake success, no silent fallback.
- Short functions and files, clear names, comments only where useful. No dead code. No TODOs: open an issue.

## GitHub workflow

- An issue for every task and bug. One branch per topic, one PR per branch with `Fixes #N`.
- Label every issue and PR (type, area, priority p0-p2) and put it in a milestone.
- Conventional Commits for commits and PR titles. PR body: What, Tested, checklist.
- Merge your own PR once CI passes and the diff review is clean.
- Docs change in the same commit as the code. Few, short markdown files; notes and logs go in the PR or issue.
- Author `milescoviello`. No emojis.
