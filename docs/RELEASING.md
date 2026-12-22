# Releasing FreeBV

Releases are built by `.github/workflows/release.yml` when a version tag is
pushed. Each release has:

| System | Files |
|---|---|
| Linux x86_64 | `FreeBV-<version>-x86_64.AppImage`, `freebv-<version>-linux-x86_64.tar.gz` |
| Windows x86_64 | `freebv-<version>-windows-x86_64-setup.exe` (installer), `freebv-<version>-windows-x86_64.zip` |
| macOS universal (Apple Silicon and Intel) | `freebv-<version>-macos-universal.dmg` and `.zip` |

plus a `SHA256SUMS` file and, once releases are signed, its signature
`SHA256SUMS.minisig`.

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

## Signing

FreeBV only installs an update whose `SHA256SUMS` is signed with a key listed
in `packaging/release.pub`, which is built into the app. While that file has
no key, releases are unsigned and only the checksums are checked.

Setting it up, once:

1. Make a key on your own computer: `freebv plugin keygen <folder>`. Keep a
   backup of `plugin.key` offline.
2. In the repository settings, add an environment named `release`. Under
   "Deployment branches and tags" allow only tags matching `v*`. Making
   yourself a required reviewer means that nobody can sign a release without
   your click.
3. Add the content of `plugin.key` to that environment as the secret
   `RELEASE_KEY`. Don't make it a repository secret: every workflow could
   read those.
4. Add the line in `plugin.pub` to `packaging/release.pub` and merge it.

From then on the release job signs, and fails if the secret is missing or
doesn't match. Copies of FreeBV from before the key accept both kinds.

To change the key, add the new public key on a second line and publish a
release signed with the **old** key. Swap the secret after that; copies that
skipped that release have to be updated by hand. If the secret key is lost,
every copy has to be updated by hand.

With that tag rule, rebuilding an existing tag from the Actions tab
has to be started with the tag itself picked under "Use workflow from".
