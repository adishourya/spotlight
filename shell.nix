# Build environment: `nix-shell --run 'cargo build --release'`, then `./install.sh`.
{ pkgs ? import <nixpkgs> { } }:
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer pkg-config patchelf ];
  buildInputs = with pkgs; [ gtk4 gtk4-layer-shell ];
}
