# spotlight

A launcher for Wayland: apps, the clipboard history, files in `~`, maths and words, in one card
over the screen. Rust and GTK4 (gtk4-layer-shell); a standalone port of the launcher from the
rune shell (`hyprland-rune`, `quickshell/rune/Launcher.qml`), which was Quickshell.

Works on any compositor with layer-shell (COSMIC, Hyprland, niri, sway…); elsewhere it opens as
a plain window. It reads no desktop's settings: its own config is `~/.config/spotlight/config`.

## Tabs

Typing finds apps; a query that starts like a sum (`2+2`, `sqrt(2)`, `5 km to mi`) also asks qalc,
and its answer leads the list. `=` starts a sum, `/` a file search, `?` a word. Tab / Shift+Tab
switch tabs.

| tab | what | keys |
|---|---|---|
| **apps** | desktop entries, fuzzy-ranked; the most launched rise to the top | ↵ launch |
| **clip** | the clipboard history (cliphist), copied images as thumbnails | ↵ copy again, ⇧Del forget |
| **files** | everything in `~` (hidden files in; .gitignored, caches, toolchains and browser profiles out), matched like fzf, each with when it last changed | ↵ open, ⇧↵ copy the path, ^↵ open its folder, ^R / F2 rename, ⇧Del to the trash, drag out to copy |
| **calc** | qalc: sums, units, currencies | ↵ copy |
| **dict** | hunspell (en_GB) spelling and guesses; WordNet meanings, synonyms, near and wider words | ↵ copy, ^↵ or → look it up |

In files, clip and dict the selected one is previewed beside the list: an image, a PDF's first
page, a video frame, a folder's listing, a text file's first lines, copied text in full, a word's
meanings. The card is 60% of the screen, centred on each open; drag it by its header or footer.
↑/↓ or Ctrl+J/K/N/P move, PgUp/PgDn jump, Esc or a click outside closes.

## Running it

```
spotlight                 # toggle apps (the first run starts the resident process)
spotlight toggle clip     # open on a tab; on another tab, switch to it; on that tab, close
spotlight open files      # open on a tab: apps | clip | files | calc | dict
spotlight close
spotlight daemon          # start hidden at login, so the first open is instant
spotlight print dict happy    # what a query finds, as text (apps | files | clip | dict)
```

While it runs it keeps the clipboard history itself (`wl-paste --watch cliphist store`, for text
and images; the compositor needs the data-control protocol). Launch counts are kept in
`~/.local/state/spotlight/usage.json`, previews and clipboard thumbnails in `~/.cache/spotlight`.

## Config

`~/.config/spotlight/config`, read on each open:

```
accent = #8ab5f7        # the highlight colour
terminal = kitty -e     # for apps that run in a terminal; default: the first of ghostty,
                        # kitty, foot, alacritty, wezterm, cosmic-term that's installed
```

## Build

```
nix-shell --run 'cargo build --release'
nix-shell --run 'cargo test'
nix-build -E 'with import <nixpkgs> {}; callPackage ./package.nix {}'
```

`package.nix` wraps in what the tabs call: qalc (libqalculate), cliphist, wl-clipboard, hunspell
with en_GB, WordNet 3.0, pdftoppm (poppler) and ffmpeg. Built by hand, those need to be on PATH,
WordNet in `$SPOTLIGHT_WORDNET`, `~/.local/share/wordnet` or `/usr/share/wordnet`.

Installed from `~/root_nix_files` (flake input `spotlight`): after committing here, run
`nix flake update spotlight --flake ~/root_nix_files` and `rebuild`.
