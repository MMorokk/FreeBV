<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/logo/freebv-logo-dark-bg.svg">
    <img src="docs/logo/freebv-logo.svg" alt="FreeBV" width="416">
  </picture>
</h1>

<p align="center"><b>A free boardview viewer for repairing electronics.</b></p>

FreeBV opens the boardview files that show where every part, pin and
connection sits on a circuit board, so you can find the right test point in
seconds. Open the board's PDF schematic beside it and the two are linked:
click a part on one side and FreeBV finds it on the other.

It is free, open source, and runs on Windows, Linux and macOS.

![FreeBV with a board open and a net selected](docs/screenshots/readme-board.png)

> FreeBV is still in **alpha**. Everything described here works, but expect
> rough edges, and please [report anything odd](https://github.com/MMorokk/FreeBV/issues).

## Download

Go to the **[Releases page](https://github.com/MMorokk/FreeBV/releases)**.
The newest version is at the top. Under **Assets**, download the file for
your computer:

| Your computer | Download this file |
|---|---|
| Windows 10 or 11 | `freebv-…-windows-x86_64-setup.exe` |
| Linux (most distributions) | `FreeBV-…-x86_64.AppImage` |
| Mac (Apple Silicon or Intel) | `freebv-…-macos-universal.dmg` |

The `…` is the version number, for example `0.1.0-alpha.9`. You can ignore
the other files.

### Install on Windows

1. Double-click the `setup.exe` you downloaded.
2. Windows may show **"Windows protected your PC"**, because FreeBV is new
   and not yet signed. Click **More info**, then **Run anyway**.
3. Click through the installer. No administrator password is needed. On the
   way you can tick **Open these files with FreeBV** so boardview files open
   with a double-click.
4. Start FreeBV from the Start menu.

Prefer not to install anything? Download the `.zip` instead, unzip it, and
run `freebv.exe` from the folder.

### Install on Linux

**Easiest:** open a terminal and paste this line. It installs FreeBV for
your user only (no password needed) and adds it to your app menu:

```sh
curl -fsSL https://raw.githubusercontent.com/MMorokk/FreeBV/main/scripts/install.sh | bash
```

**Without a terminal:** download the `.AppImage`, right-click it, open
**Properties > Permissions**, tick **Allow executing file as program**, and
double-click it.

On NixOS, see [docs/NIX.md](docs/NIX.md).

### Install on a Mac

1. Open the `.dmg` and drag **FreeBV** into **Applications**.
2. The first time, macOS blocks it because FreeBV is not yet registered with
   Apple. Open FreeBV once (it will refuse), then go to
   **System Settings > Privacy & Security**, scroll down and click
   **Open Anyway** next to the FreeBV message. On older macOS versions you
   can instead right-click FreeBV in Applications and choose **Open**.
3. After that it opens normally.

More detail, uninstalling and fixes for common problems:
[Installing FreeBV](docs/INSTALL.md).

## Updating

FreeBV checks for new versions once a day and tells you when one is out.
Choose **Help > Check for updates** to check now. On Windows and Linux,
click **Update** and FreeBV installs the new version and restarts. On a Mac
it downloads the new `.dmg`; drag FreeBV into Applications again to replace
the old one.

## First steps

1. Start FreeBV and click **Open…**, or drag a board file onto the window.
2. **Click a pin** to light up everything it connects to. The
   **Inspector** on the right lists the parts and pins on that net and
   suggests the easiest place to probe it.
3. Press **Ctrl+F** (**⌘F** on a Mac) or `/` and type a part name like
   `U7000` or a net like `PP3V3`. Press **Enter** to jump to it.
4. Use **Top**, **Bottom** and **Both** in the toolbar (or press **Space**
   and **B**) to look at either side or both at once, and **F** to fit the
   whole board back on screen. **Back** and **Forward** return to where
   you were.
5. Got the schematic? Open the PDF with **Schematic > Open PDF…** (or name it
   like the board, e.g. `board.pdf`, and it opens by itself). **Alt+click**
   (**Option-click** on a Mac) a part on the board to find it in the
   schematic, or right-click it for everything else you can do with it.

Scroll or pinch on a trackpad to pan and zoom; a mouse wheel zooms. Press
**F1** in FreeBV to see every keyboard shortcut.

![Board and schematic side by side](docs/screenshots/readme-schematic.png)

![Both sides at once, with the selected net joined across them](docs/screenshots/readme-butterfly.png)

## What it can do

- **Opens most boardview and CAD formats:** BRD, BRD2, BDV, BVR, FZ, CAE, XZZ, CST,
  TVW, GenCAD, KiCad, Eagle, PADS, HyperLynx, IPC-2581, Allegro, Altium,
  EasyEDA Pro and more.
  [Full list](docs/FORMATS.md).
- **Linked PDF schematics:** find a part or net from the board in the PDF,
  and the other way round.
- **Fast search** that forgives typos and missing underscores.
- **Net tracing** through resistors, coils and fuses to related nets.
- **Notes and meter readings** on parts, pins and nets, saved per board,
  with an optional live link to a logging multimeter.
- **Library** to find any board or schematic in your folders by name.
- **Repair jobs** to keep track of the boards on your bench.
- **Step-by-step diagnostic guides** you can write and share as text files.
- **AI help** (optional, off by default, **Ctrl+K**): ask Claude about the
  open board with your own Anthropic API key. Names in answers are links,
  Claude can mark parts, nets and pins on the board, look at photos you
  add, and guide you through measurements step by step.
- **Butterfly view:** both sides of the board at once. The selected net is
  joined across the halves by one line, and pointing at a pad shows where
  it continues on the other side.
- A labelled toolbar, an Inspector panel, layer presets (Repair,
  Everything, Minimal), board photos, light, dark or system appearance,
  colour-blind-safe pin colours with an on-board legend, adjustable text
  size and keys you can change.

## Help

- [User guide](docs/USER_GUIDE.md): everything FreeBV can do, step by step.
- [Keyboard shortcuts](docs/SHORTCUTS.md)
- [Supported file formats](docs/FORMATS.md)
- [Installing, uninstalling and troubleshooting](docs/INSTALL.md)
- Found a bug or have an idea? [Open an issue](https://github.com/MMorokk/FreeBV/issues).

## For developers

Building from source, running the tests and how the code is laid out:
[docs/BUILDING.md](docs/BUILDING.md). Making a release:
[docs/RELEASING.md](docs/RELEASING.md).

FreeBV is written from scratch in Rust. File formats are implemented from
open documentation, sample files and other open source parsers
(OpenBoardView, MIT). No code or assets come from FlexBV or any other
closed-source viewer, and no binaries are decompiled.

## License

FreeBV is free software under the GNU General Public License, version 3 or
later. See [LICENSE](LICENSE).

Plugins are an exception: a plugin that talks to FreeBV only through the
plugin interface may use any licence, open or closed. The exact terms are
in [LICENSE-PLUGIN-EXCEPTION](LICENSE-PLUGIN-EXCEPTION); FreeBV itself, and
any change to it, stays under the GPL.
