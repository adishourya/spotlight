# Nix package; ~/root_nix_files takes this repo as a flake input and installs it with home-manager.
{ lib, rustPlatform, pkg-config, wrapGAppsHook4, gtk4, gtk4-layer-shell }:

rustPlatform.buildRustPackage {
  pname = "spotlight";
  version = "0.1.0";
  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ pkg-config wrapGAppsHook4 ];
  buildInputs = [ gtk4 gtk4-layer-shell ];

  meta = {
    description = "A spotlight-style launcher for Wayland: apps, files and a calculator";
    mainProgram = "spotlight";
    platforms = lib.platforms.linux;
  };
}
