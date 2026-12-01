# Development shell for FreeBV.
#
#   nix-shell            # then: cargo build, cargo test, cargo run -p freebv-app
#
# The viewer loads its windowing, graphics and PDF libraries at run time,
# so they go on LD_LIBRARY_PATH rather than being linked in.
{ pkgs ? import <nixpkgs> { } }:

let
  # X11 libraries moved out of the xorg set in newer nixpkgs.
  x11 = name: old: pkgs.${name} or pkgs.xorg.${old};

  runtimeLibs = with pkgs; [
    # wgpu / winit
    vulkan-loader
    libGL
    wayland
    libxkbcommon
    (x11 "libx11" "libX11")
    (x11 "libxcursor" "libXcursor")
    (x11 "libxi" "libXi")
    (x11 "libxrandr" "libXrandr")
    # Schematic pane (pdfium-render binds to it at run time)
    pdfium
  ];
in
pkgs.mkShell {
  packages = with pkgs; [
    cargo
    rustc
    rustfmt
    clippy
    rust-analyzer
    pkg-config
  ];

  buildInputs = runtimeLibs;

  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;

  # Point FreeBV and its tests at the nixpkgs pdfium. Override it with a copy
  # from scripts/fetch-pdfium.sh to test against the pinned release.
  FREEBV_PDFIUM = "${pkgs.pdfium}/lib";

  RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
}
