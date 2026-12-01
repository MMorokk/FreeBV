# Releasing FreeBV

Releases are built by `.github/workflows/release.yml` when a version tag is
pushed. Each release has:

| System | Files |
|---|---|
| Linux x86_64 | `FreeBV-<version>-x86_64.AppImage`, `freebv-<version>-linux-x86_64.tar.gz` |
| Windows x86_64 | `freebv-<version>-windows-x86_64.zip` |
| macOS universal (Apple Silicon and Intel) | `freebv-<version>-macos-universal.dmg` and `.zip` |

plus a `SHA256SUMS` file. The macOS app is ad-hoc signed only, not notarized.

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
