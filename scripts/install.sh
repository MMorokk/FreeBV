#!/usr/bin/env bash
# Installs FreeBV for the current user on Linux.
#
#   scripts/install.sh                 # latest release
#   scripts/install.sh --version 0.1.0-alpha.2
#   scripts/install.sh --appimage ./FreeBV-0.1.0-alpha.2-x86_64.AppImage
#   scripts/install.sh --default       # also make FreeBV the default app for boardview files
#   scripts/install.sh --uninstall
#
# What it does, by distribution:
#   NixOS        prints how to add FreeBV to your configuration (flake) and exits.
#   Everything else (Debian/Ubuntu/Mint, Fedora/RHEL, Arch/Manjaro, openSUSE,
#   Void, Alpine with glibc, ...): installs the AppImage under ~/.local, with a
#   launcher, menu entry, icon and file types. Nothing is written outside your
#   home directory and no root is needed. If FUSE 2 is missing the AppImage is
#   run in extract-and-run mode, and the script tells you which package adds
#   FUSE for faster start-up.
#
# Private repository: set GITHUB_TOKEN (or be logged in with the gh CLI) so
# the release can be downloaded.
set -euo pipefail

REPO="${FREEBV_REPO:-MMorokk/FreeBV}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_DIR="${FREEBV_BIN_DIR:-$HOME/.local/bin}"
LIB_DIR="$HOME/.local/lib/freebv"
APPIMAGE="$LIB_DIR/FreeBV.AppImage"
DESKTOP="$DATA_HOME/applications/freebv.desktop"
ICON="$DATA_HOME/icons/hicolor/scalable/apps/freebv.svg"
MIME_XML="$DATA_HOME/mime/packages/freebv.xml"

version=""
local_appimage=""
make_default=0
action=install

say() { printf '%s\n' "$*"; }
step() { printf '\033[1m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

usage() { sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p}' "$0"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="${2:?--version needs a value}"; version="${version#v}"; shift 2 ;;
    --appimage) local_appimage="${2:?--appimage needs a file}"; shift 2 ;;
    --default) make_default=1; shift ;;
    --uninstall) action=uninstall; shift ;;
    --nix-guide) action=nix-guide; shift ;;
    -h | --help) usage; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done

# --- distribution detection -------------------------------------------------

os_id=unknown
os_like=""
os_name="Linux"
if [ -r /etc/os-release ]; then
  # shellcheck disable=SC1091
  . /etc/os-release
  os_id="${ID:-unknown}"
  os_like="${ID_LIKE:-}"
  os_name="${PRETTY_NAME:-${NAME:-Linux}}"
fi

# One of: nixos debian fedora arch suse void alpine gentoo other
family() {
  for id in "$os_id" $os_like; do
    case "$id" in
      nixos) echo nixos; return ;;
      debian | ubuntu | linuxmint | pop | elementary | zorin | raspbian | kali | neon) echo debian; return ;;
      fedora | rhel | centos | rocky | almalinux | nobara | ultramarine | amzn) echo fedora; return ;;
      arch | manjaro | endeavouros | garuda | artix | cachyos) echo arch; return ;;
      opensuse* | suse | sles) echo suse; return ;;
      void) echo void; return ;;
      alpine) echo alpine; return ;;
      gentoo) echo gentoo; return ;;
    esac
  done
  echo other
}
fam=$(family)

nix_guide() {
  cat <<EOF
FreeBV on NixOS is installed through your Nix configuration, not this script.
The repository has a flake (flake.nix) with a package, a NixOS module and a
Home Manager module.

1. Add FreeBV as an input in /etc/nixos/flake.nix (or your config flake):

     inputs.freebv = {
       url = "github:$REPO";
       inputs.nixpkgs.follows = "nixpkgs";
     };

2. Pass it to your system and enable it:

     outputs = { nixpkgs, freebv, ... }: {
       nixosConfigurations.<your-host> = nixpkgs.lib.nixosSystem {
         modules = [
           ./configuration.nix
           freebv.nixosModules.default
           { programs.freebv.enable = true; }
         ];
       };
     };

   Or, without the module, in configuration.nix (with freebv in specialArgs):

     environment.systemPackages = [ freebv.packages.\${pkgs.system}.default ];

   Home Manager users: import freebv.homeManagerModules.default and set
   programs.freebv.enable = true.

3. Rebuild:

     sudo nixos-rebuild switch --flake /etc/nixos#<your-host>

Just trying it out:   nix run github:$REPO
Install for your user: nix profile install github:$REPO
Development shell:    nix develop   (in a clone; or nix-shell with shell.nix)

While the repository is private, Nix needs a GitHub token to fetch it. Add to
~/.config/nix/nix.conf:   access-tokens = github.com=<your token>
or use url = "git+ssh://git@github.com/$REPO" in step 1.

Updates: nix flake update freebv, then rebuild.
EOF
}

# --- uninstall ----------------------------------------------------------------

refresh_desktop_dbs() {
  if have update-mime-database && [ -d "$DATA_HOME/mime" ]; then
    update-mime-database "$DATA_HOME/mime" >/dev/null 2>&1 || true
  fi
  if have update-desktop-database; then
    update-desktop-database "$DATA_HOME/applications" >/dev/null 2>&1 || true
  fi
  if have gtk-update-icon-cache && [ -f "$DATA_HOME/icons/hicolor/index.theme" ]; then
    gtk-update-icon-cache -q -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
  fi
}

uninstall() {
  step "Removing FreeBV from $HOME/.local"
  local launcher="$BIN_DIR/freebv"
  if [ -L "$launcher" ] || { [ -f "$launcher" ] && grep -q "FreeBV.AppImage" "$launcher" 2>/dev/null; }; then
    rm -f "$launcher"
  fi
  rm -rf "$LIB_DIR"
  rm -f "$DESKTOP" "$ICON" "$MIME_XML"
  # Drop FreeBV defaults from mimeapps.list; other apps' lines stay.
  local mimeapps="${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list"
  if [ -f "$mimeapps" ] && grep -q 'freebv\.desktop' "$mimeapps"; then
    sed -i -e 's/freebv\.desktop;\{0,1\}//g' -e '/^[^=[]*=$/d' "$mimeapps"
  fi
  refresh_desktop_dbs
  say "FreeBV is uninstalled. Your settings and notes were kept."
}

# --- download -----------------------------------------------------------------

auth_header=()
token="${GITHUB_TOKEN:-${GH_TOKEN:-}}"
if [ -z "$token" ] && have gh && gh auth status >/dev/null 2>&1; then
  token=$(gh auth token 2>/dev/null || true)
fi
if [ -n "$token" ]; then
  auth_header=(-H "Authorization: Bearer $token")
fi

api() {
  curl -fsSL "${auth_header[@]}" -H "Accept: application/vnd.github+json" \
    "https://api.github.com/repos/$REPO/$1"
}

# Prints the API URL of the release asset named $2 in release JSON $1.
asset_url() {
  printf '%s\n' "$1" | awk -v want="$2" '
    /"url": *"https:\/\/api\.github\.com\/repos\/.*\/releases\/assets\// {
      match($0, /https:[^"]*/); url = substr($0, RSTART, RLENGTH)
    }
    /"name":/ {
      line = $0; sub(/.*"name": *"/, "", line); sub(/".*/, "", line)
      if (line == want && url != "") { print url; exit }
    }'
}

download_asset() { # json name dest
  local url
  url=$(asset_url "$1" "$2")
  [ -n "$url" ] || die "release has no asset named $2"
  curl -fL --progress-bar "${auth_header[@]}" -H "Accept: application/octet-stream" -o "$3" "$url"
}

fetch_appimage() { # dest-dir -> prints path
  local dir="$1" json
  have curl || die "curl is needed to download FreeBV"
  if [ -n "$version" ]; then
    json=$(api "releases/tags/v$version") || die "no release v$version in $REPO (private repo? set GITHUB_TOKEN)"
  else
    # Newest release, including pre-releases (FreeBV is in alpha).
    json=$(api "releases?per_page=1") || die "cannot list releases of $REPO (private repo? set GITHUB_TOKEN)"
    version=$(printf '%s\n' "$json" | sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n1)
    [ -n "$version" ] || die "$REPO has no releases yet"
  fi
  local name="FreeBV-$version-x86_64.AppImage"
  step "Downloading $name" >&2
  download_asset "$json" "$name" "$dir/$name" >&2
  if asset_url "$json" SHA256SUMS | grep -q .; then
    download_asset "$json" SHA256SUMS "$dir/SHA256SUMS" 2>/dev/null >&2
    (cd "$dir" && grep " $name\$" SHA256SUMS | sha256sum -c --quiet -) >&2 \
      || die "checksum mismatch for $name"
    step "Checksum OK" >&2
  else
    warn "release has no SHA256SUMS; not verified"
  fi
  printf '%s\n' "$dir/$name"
}

# --- install ------------------------------------------------------------------

fuse_hint() {
  case "$fam" in
    debian)
      if apt-cache show libfuse2t64 >/dev/null 2>&1; then
        echo "sudo apt install libfuse2t64"
      else
        echo "sudo apt install libfuse2"
      fi
      ;;
    fedora) echo "sudo dnf install fuse-libs" ;;
    arch) echo "sudo pacman -S fuse2" ;;
    suse) echo "sudo zypper install libfuse2" ;;
    void) echo "sudo xbps-install fuse" ;;
    alpine) echo "sudo apk add fuse" ;;
    gentoo) echo "sudo emerge sys-fs/fuse:0" ;;
    *) echo "install FUSE 2 (libfuse.so.2) with your package manager" ;;
  esac
}

has_fuse2() {
  { have ldconfig && ldconfig -p 2>/dev/null | grep -q 'libfuse\.so\.2'; } \
    || ls /usr/lib*/libfuse.so.2 /usr/lib/*/libfuse.so.2 /lib*/libfuse.so.2 /lib/*/libfuse.so.2 >/dev/null 2>&1
}

set_defaults() {
  local types=""
  [ -f "$MIME_XML" ] && types=$(grep -o 'type="[^"]*"' "$MIME_XML" | sed 's/type="\(.*\)"/\1/' | sort -u)
  [ -n "$types" ] || { warn "this FreeBV version lists no file types; skipping --default"; return; }
  step "Making FreeBV the default app for boardview files"
  if have xdg-mime; then
    # shellcheck disable=SC2086
    xdg-mime default freebv.desktop $types
  else
    # Same result as xdg-mime: entries under [Default Applications].
    local mimeapps="${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list" t
    mkdir -p "$(dirname "$mimeapps")"
    touch "$mimeapps"
    grep -q '^\[Default Applications\]' "$mimeapps" || printf '[Default Applications]\n' >>"$mimeapps"
    for t in $types; do
      sed -i "\\|^$t=|d" "$mimeapps"
      sed -i "/^\\[Default Applications\\]/a $t=freebv.desktop" "$mimeapps"
    done
  fi
  say "PDFs were left alone. To open PDFs with FreeBV: xdg-mime default freebv.desktop application/pdf"
}

do_install() {
  [ "$(uname -s)" = Linux ] || die "this script is for Linux; on Windows use the setup.exe from the release, on macOS the .dmg"
  [ "$(uname -m)" = x86_64 ] || die "FreeBV releases are x86_64 only for now ($(uname -m) found); build from source with cargo"

  step "Installing FreeBV for ${USER:-$(id -un)} on $os_name"
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT

  local src
  if [ -n "$local_appimage" ]; then
    [ -f "$local_appimage" ] || die "no such file: $local_appimage"
    src="$local_appimage"
  else
    src=$(fetch_appimage "$tmp")
  fi
  # FreeBV-<version>-x86_64.AppImage
  version=$(basename "$src" | sed -n 's/^FreeBV-\(.*\)-x86_64\.AppImage$/\1/p')

  mkdir -p "$LIB_DIR" "$BIN_DIR" "$(dirname "$DESKTOP")" "$(dirname "$ICON")" "$(dirname "$MIME_XML")"
  install -m 755 "$src" "$APPIMAGE.new"
  mv -f "$APPIMAGE.new" "$APPIMAGE"

  # Desktop file, icon and MIME types come from inside the AppImage, so they
  # always match the installed version. Extracting needs no FUSE.
  step "Adding the menu entry, icon and file types"
  (cd "$tmp" && "$APPIMAGE" --appimage-extract >/dev/null 2>&1) \
    || die "could not unpack $APPIMAGE"
  local root="$tmp/squashfs-root"
  sed "s|^Exec=freebv|Exec=$BIN_DIR/freebv|" "$root/freebv.desktop" >"$DESKTOP"
  install -m 644 "$root/freebv.svg" "$ICON"
  if [ -f "$root/usr/share/mime/packages/freebv.xml" ]; then
    install -m 644 "$root/usr/share/mime/packages/freebv.xml" "$MIME_XML"
  fi

  local launcher="$BIN_DIR/freebv"
  rm -f "$launcher"
  if has_fuse2; then
    ln -s "$APPIMAGE" "$launcher"
  else
    cat >"$launcher" <<EOF
#!/bin/sh
# FUSE 2 was not found when FreeBV was installed, so the AppImage unpacks
# itself on each start. Install FUSE 2 and re-run install.sh to start faster.
APPIMAGE_EXTRACT_AND_RUN=1 exec "$APPIMAGE" "\$@"
EOF
    chmod 755 "$launcher"
    warn "FUSE 2 is missing, so FreeBV will start a little slower. To fix: $(fuse_hint)"
  fi

  refresh_desktop_dbs
  [ "$make_default" = 1 ] && set_defaults

  say ""
  say "FreeBV${version:+ $version} is installed."
  say "  Start it from your applications menu, or run: freebv"
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) say "  $BIN_DIR is not on your PATH; add it in your shell profile to run 'freebv' from a terminal." ;;
  esac
  [ "$make_default" = 1 ] || say "  To open boardview files with FreeBV by default, re-run with --default (or use Settings in the app)."
  say "  To remove it: $0 --uninstall"
}

case "$action" in
  nix-guide) nix_guide ;;
  uninstall) uninstall ;;
  install)
    if [ "$fam" = nixos ]; then
      nix_guide
      exit 0
    fi
    do_install
    ;;
esac
