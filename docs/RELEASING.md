# Releasing FreeBV

Releases are built by `.github/workflows/release.yml` when a version tag is
pushed. Each release has:

| System | Files |
|---|---|
| Linux x86_64 | `FreeBV-<version>-x86_64.AppImage`, `freebv-<version>-linux-x86_64.tar.gz` |
| Windows x86_64 | `freebv-<version>-windows-x86_64-setup.exe` (installer), `freebv-<version>-windows-x86_64.zip` |
| macOS universal (Apple Silicon and Intel) | `freebv-<version>-macos-universal.dmg` and `.zip` |

plus a `SHA256SUMS` file.

The Windows installer is built with Inno Setup from
`packaging/windows/freebv.iss`. It installs per user by default (no admin
prompt; "all users" is offered), adds a Start menu entry and an uninstaller,
and offers unticked tasks for a desktop shortcut and for opening boardview
files and PDFs with FreeBV. The release job installs it silently, checks the
files and registry keys, and uninstalls it again. Its registry keys match
the ones the app's own file-association setting writes, so the two can be
mixed. Silent install: `setup.exe /VERYSILENT /CURRENTUSER /TASKS=assocboards`. The macOS app is ad-hoc signed only, not notarized.

## Versions

FreeBV is in alpha. Versions are `0.1.0-alpha.N`, counting up from 1. Any
version with a `-` suffix is published as a GitHub pre-release.

## Cutting a release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, and the
   `version` of the `freebv-*` entries under `[workspace.dependencies]`, to
   the new version. Run `cargo update -w` to refresh `Cargo.lock`.
2. Merge that change to `main`.
3. Tag the merge commit and push the tag:

   ```sh
   git tag v0.1.0-alpha.2
   git push origin v0.1.0-alpha.2
   ```

The workflow refuses a tag that does not match the version in `Cargo.toml`.
To rebuild an existing tag, run the Release workflow by hand from the
Actions tab and give it the tag; it replaces the files on that release.
