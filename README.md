# spotlight

A launcher for Wayland compositors with layer-shell (made for COSMIC): a search field over
everything, in the middle of the screen. Rust and GTK4 with gtk4-layer-shell; a port of the
spotlight from [glass](https://github.com/adishourya/glass), which was Quickshell.

- **Apps**: desktop entries, ranked by fuzzy match (nucleo, fzf's scoring) and by how often
  each one is launched from here.
- **Calculator**: `2pi/3`, `sin 30deg`, `5!`, `log(8, 2)`, `0xff`, `ans*2`; a leading `=` forces
  it (`=pi`). Enter copies the result.
- **Files and folders** (Tab): everything under `~` to depth 6, skipping hidden and .gitignored
  files, `.git` and `node_modules`. Enter opens, Ctrl+Enter (or middle click) shows it in the
  file manager, and rows can be dragged into other apps.

Colours follow COSMIC: dark/light mode and the accent are read from `~/.config/cosmic` every
time the panel opens.

## Use

```
spotlight                # start and show, or toggle the running one (bind this to a key)
spotlight --background   # start hidden (at login), so the first open is instant
spotlight --print fire   # print what a query finds, no window
spotlight --print --files cuda flake
```

Keys: type to search, ↑/↓ or Ctrl+N/P (Ctrl+J/K) to move, Enter to open, Tab to switch between
apps and files, Backspace on an empty field to go back to apps, Esc or a click outside to close.

Launch counts are kept in `~/.local/state/spotlight/usage.json`.

## Build

```
nix-shell --run 'cargo build --release'   # dev build: target/release/spotlight
nix-shell --run 'cargo test'              # calculator tests
nix-build -E 'with import <nixpkgs> {}; callPackage ./package.nix {}'
```

Installed from `~/root_nix_files` (flake input `spotlight`); after committing here, run
`nix flake update spotlight --flake ~/root_nix_files` and `rebuild`.
