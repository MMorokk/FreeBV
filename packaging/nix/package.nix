# Nix package for FreeBV, used by flake.nix.
#
# The viewer opens its windowing, graphics and PDF libraries at run time, so
# the binary is wrapped with LD_LIBRARY_PATH (same list as shell.nix) and
# FREEBV_PDFIUM pointing at the nixpkgs pdfium.
{
  lib,
  rustPlatform,
  makeWrapper,
  pkg-config,
  vulkan-loader,
  libGL,
  wayland,
  libxkbcommon,
  pdfium,
  zstd,
  aws-lc,
  pkgs,
}:

let
  # X11 libraries moved out of the xorg set in newer nixpkgs.
  x11 = name: old: pkgs.${name} or pkgs.xorg.${old};

  runtimeLibs = [
    vulkan-loader
    libGL
    wayland
    libxkbcommon
    (x11 "libx11" "libX11")
    (x11 "libxcursor" "libXcursor")
    (x11 "libxi" "libXi")
    (x11 "libxrandr" "libXrandr")
    pdfium
  ];

  root = ../..;
  cargoToml = lib.importTOML (root + "/Cargo.toml");
in
rustPlatform.buildRustPackage {
  pname = "freebv";
  inherit (cargoToml.workspace.package) version;

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/crates")
      (root + "/packaging")
      # WIT files the plugin host compiles its bindings from.
      (root + "/wit")
      # The plugin template `freebv plugin new` writes out.
      (root + "/plugins/template/src")
      (root + "/plugins/template/plugin.toml")
    ];
  };

  cargoLock = {
    lockFile = root + "/Cargo.lock";
    # freebv-client comes from the FreeBV_SRV repository, pinned by commit
    # in Cargo.lock, so fetching it needs no extra hash here.
    allowBuiltinFetchGit = true;
  };
  cargoBuildFlags = [ "-p" "freebv-app" ];
  # The test suite needs the sample boards in tests/ and is run by CI.
  doCheck = false;

  nativeBuildInputs = [
    makeWrapper
    pkg-config
  ];
  # zstd-sys links the system libzstd under Nix (packs are tar + zstd).
  # aws-lc-sys (TLS for FreeBV servers, through freebv-client) is told by
  # nixpkgs to use the system AWS-LC instead of building its own.
  buildInputs = runtimeLibs ++ [
    zstd
    aws-lc
  ];

  # Tells the app it is managed by a package manager, so it only notifies
  # about new versions instead of updating itself.
  env.FREEBV_PACKAGED = "nix";

  postInstall = ''
    install -Dm644 packaging/linux/freebv.desktop $out/share/applications/freebv.desktop
    install -Dm644 packaging/freebv.svg $out/share/icons/hicolor/scalable/apps/freebv.svg
    if [ -f packaging/linux/freebv-mime.xml ]; then
      install -Dm644 packaging/linux/freebv-mime.xml $out/share/mime/packages/freebv.xml
    fi
    wrapProgram $out/bin/freebv \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs} \
      --set-default FREEBV_PDFIUM ${pdfium}/lib
  '';

  meta = {
    description = "Free and open source PCB boardview viewer";
    homepage = "https://github.com/MMorokk/FreeBV";
    license = lib.licenses.gpl3Plus;
    mainProgram = "freebv";
    platforms = lib.platforms.linux;
  };
}
