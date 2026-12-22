# Installing FreeBV

Every version of FreeBV is on the
[Releases page](https://github.com/MMorokk/FreeBV/releases), newest first.
FreeBV is in alpha, so each version is marked **Pre-release**; that is
expected.

| File | What it is |
|---|---|
| `freebv-<version>-windows-x86_64-setup.exe` | Windows installer (recommended for Windows) |
| `freebv-<version>-windows-x86_64.zip` | Windows portable version, nothing to install |
| `FreeBV-<version>-x86_64.AppImage` | Linux app in a single file (recommended for Linux) |
| `install.sh` | Linux script that downloads and installs the AppImage for you |
| `freebv-<version>-linux-x86_64.tar.gz` | Linux plain files, for packagers |
| `freebv-<version>-macos-universal.dmg` | Mac disk image (recommended for Mac) |
| `freebv-<version>-macos-universal.zip` | The same Mac app in a zip |
| `SHA256SUMS` | Checksums, to confirm a download is intact |
| `SHA256SUMS.minisig` | [minisign](https://jedisct1.github.io/minisign/) signature of the checksums, in signed releases. The key is in [`packaging/release.pub`](../packaging/release.pub) |

FreeBV needs a 64-bit PC (x86_64) on Windows and Linux. The Mac version runs
on both Apple Silicon and Intel Macs.

## Windows

### Installer

1. Download `freebv-<version>-windows-x86_64-setup.exe` and double-click it.
2. If you see **"Windows protected your PC"**, click **More info** and then
   **Run anyway**. Windows shows this for programs that are not yet signed
   with a paid certificate.
3. The installer installs for your user only, so it does not ask for an
   administrator password. It offers three optional ticks:
   - **Create a desktop shortcut**
   - **Boardview files**: double-clicking a `.brd`, `.bvr`, `.fz`, `.cad` and
     other board files opens them in FreeBV.
   - **PDF files**: adds FreeBV to the **Open with** menu for PDFs. Windows
     then lets you pick FreeBV as the default PDF app in its Settings if you
     want that.
4. Start FreeBV from the Start menu.

**Uninstall:** Windows Settings > Apps > Installed apps > FreeBV >
Uninstall.

### Portable zip

Unzip `freebv-<version>-windows-x86_64.zip` anywhere (a USB stick works)
and run `freebv.exe`. Keep `pdfium.dll` next to it: FreeBV needs it to show
PDF schematics. To remove it, delete the folder.

## Linux

### With the install script (recommended)

Open a terminal and run:

```sh
curl -fsSL https://raw.githubusercontent.com/MMorokk/FreeBV/main/scripts/install.sh | bash
```

The script downloads the newest AppImage and puts it under `~/.local`, with
an app menu entry, an icon and file types. It writes nothing outside your
home folder and does not need `sudo`. It works on Ubuntu, Debian, Mint,
Fedora, Arch, Manjaro, openSUSE and most other distributions.

Options (put them after `bash -s --` when piping, or download the script and
run `bash install.sh ...`):

| Option | What it does |
|---|---|
| `--default` | Also makes FreeBV the default app for boardview files |
| `--version 0.1.0-alpha.2` | Installs that version instead of the newest |
| `--appimage FILE` | Installs an AppImage you already downloaded |
| `--uninstall` | Removes FreeBV again |

For example: `curl -fsSL https://raw.githubusercontent.com/MMorokk/FreeBV/main/scripts/install.sh | bash -s -- --default`

### Just the AppImage

1. Download `FreeBV-<version>-x86_64.AppImage`.
2. Right-click it, choose **Properties > Permissions**, and tick **Allow
   executing file as program** (or run `chmod +x FreeBV-*.AppImage`).
3. Double-click it.

To make it open board files on double-click, choose **File > Default app
for file types** inside FreeBV.

### NixOS and Nix

FreeBV is a Nix flake. See [NIX.md](NIX.md).

## Mac

1. Download `freebv-<version>-macos-universal.dmg` and open it.
2. Drag **FreeBV** onto the **Applications** folder.
3. Open FreeBV from Applications. The first time, macOS says it cannot check
   FreeBV for malicious software, because FreeBV is not yet registered
   (notarized) with Apple. To allow it:
   - **macOS 15 Sequoia and newer:** click **Done**, open **System Settings >
     Privacy & Security**, scroll to the bottom and click **Open Anyway**
     next to the FreeBV message. Confirm with your password.
   - **macOS 14 and older:** right-click (or Control-click) FreeBV in
     Applications, choose **Open**, then **Open** again.
4. From then on FreeBV opens normally.

If macOS says FreeBV **"is damaged and can't be opened"**, the download was
quarantined more strictly. Open **Terminal** and run:

```sh
xattr -cr /Applications/FreeBV.app
```

**Uninstall:** drag FreeBV from Applications to the Trash.

## Updates

FreeBV looks for a new version once a day when it starts, and you can check
any time with **Help > Check for updates**. Turn the daily check off in
**Settings > General > Updates**.

- **Windows (installer or zip) and Linux AppImage:** click **Update**.
  FreeBV downloads the new version, checks it against the release's
  checksums, installs it and restarts.
- **Mac:** click **Download**. FreeBV opens the new `.dmg`; drag FreeBV into
  Applications again and choose **Replace**.
- **Nix:** FreeBV only tells you about the new version; update it through
  Nix.

## Your data

Notes, meter readings, repair jobs, the library index, diagnostic guides and
crash reports are kept in one folder, so uninstalling FreeBV does not delete
them:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\FreeBV` |
| Linux | `~/.local/share/freebv` |
| Mac | `~/Library/Application Support/FreeBV` |

The list of servers you added is in `servers.json` in the same folder. It
holds your sign-in sessions (never passwords), so keep it private; on Linux
and Mac only your user can read it.

To keep them somewhere else (a synced folder, a USB stick), set the
environment variable `FREEBV_DATA_DIR` to that folder before starting
FreeBV.

## Troubleshooting

**The window is blank or FreeBV closes right away.** FreeBV draws with your
graphics card through Vulkan, DirectX 12 or Metal. Update your graphics
driver. If that does not help, please
[open an issue](https://github.com/MMorokk/FreeBV/issues) with your graphics
card and system.

**The schematic pane says pdfium is missing.** PDF schematics need the
pdfium library, which the release packages include. If you moved
`freebv.exe` out of its folder, move `pdfium.dll` with it.

**Linux: drag and drop does nothing.** Drag and drop does not work on
Wayland yet. Choose **File > Default app for file types** and switch FreeBV
to X11, or start it with `FREEBV_WINDOW_SYSTEM=x11`.

**Linux: the AppImage starts slowly or complains about FUSE.** Install FUSE
2: `sudo apt install libfuse2t64` on Ubuntu 24.04 and newer, `libfuse2` on
older Ubuntu and Debian, `sudo dnf install fuse-libs` on Fedora,
`sudo pacman -S fuse2` on Arch. `install.sh` tells you the
right package for your system.

**FreeBV crashed.** The next time it starts, it offers the crash report.
Please click **Copy the report** and paste it into a
[new issue](https://github.com/MMorokk/FreeBV/issues).
