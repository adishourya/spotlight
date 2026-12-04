# Nix package; ~/root_nix_files takes this repo as a flake input and installs it with home-manager.
# Everything the tabs call is wrapped in, so the launcher needs nothing else installed.
{ lib, rustPlatform, pkg-config, wrapGAppsHook4, gtk4, gtk4-layer-shell
, libqalculate, cliphist, wl-clipboard, hunspell, hunspellDicts, wordnet, poppler-utils, ffmpeg-headless }:

rustPlatform.buildRustPackage {
  pname = "spotlight";
  version = "0.2.0";
  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ pkg-config wrapGAppsHook4 ];
  buildInputs = [ gtk4 gtk4-layer-shell ];

  preFixup = ''
    gappsWrapperArgs+=(
      --prefix PATH : ${lib.makeBinPath [ libqalculate cliphist wl-clipboard hunspell poppler-utils ffmpeg-headless ]}
      --prefix DICPATH : ${hunspellDicts.en_GB-ise}/share/hunspell
      --set-default SPOTLIGHT_WORDNET ${wordnet}/dict
    )
  '';

  meta = {
    description = "A launcher for Wayland: apps, clipboard history, files, maths and words";
    mainProgram = "spotlight";
    platforms = lib.platforms.linux;
  };
}
