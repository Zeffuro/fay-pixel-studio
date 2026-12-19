# Building release packages

The **Desktop** workflow runs formatting, Clippy and tests on Windows, Ubuntu, Apple silicon and Intel Macs for branch pushes and pull requests. The **Stream Deck plugin** workflow also checks the plugin when its files or Studio controls change.

## Test a build

Run **Actions → Desktop → Run workflow** on a branch with the draft option off. After all checks pass, download the archives and plugin from that run. Windows and macOS builds include the plugin installer. Each archive contains Studio, the command-line player, North Pole, a user guide and license notices.

For a local build with PowerShell 7.2 or newer, start at the repository root. See [Getting started](getting-started.md#run) for native prerequisites and [Stream Deck](../integrations/stream-deck/README.md) for the optional plugin.

```powershell
rustup component add rust-docs
./scripts/build-release.ps1
./scripts/package.ps1
```

The script checks the sample with the bundled player before writing to `target/packages`. It refuses to overwrite an existing archive.

## Dependency changes

Run `cargo deny --locked --all-features check licenses` with cargo-deny installed. Review new license terms, embedded assets and nested notices, then regenerate [the index](../THIRD-PARTY.txt) with `node scripts/notices.mjs`. Desktop CI checks it against the lockfile. The generator uses the upstream files in each crate and supplemental texts in `scripts/notices` where a package omits them. Review alternative licensing and source obligations in [Distribution notices](../THIRD_PARTY.md) before updating. Keep the source tag available alongside each release.

## Prepare a draft

1. Check the notices in each archive and test the unsigned packages on their target systems, including permissions for Bluetooth and audio.
2. Set the optional repository variable `FAY_TWITCH_CLIENT_ID` to the public desktop application ID. Keep client secrets, tokens and personal settings out of builds.
3. Use an existing tag matching the workspace version, such as `v0.1.1`. Run the Desktop workflow from that tag with the draft option enabled. For example, with GitHub CLI installed and authenticated, run `gh workflow run desktop.yml --ref v0.1.1 -f draft=true`.
4. Review the four platform archives, Stream Deck installer, SHA-256 checksums and generated notes in the draft. Publishing is a separate manual step.

Keep the archive names and internal directory layout stable for the desktop updater. Mark test releases as prereleases on GitHub, even for version numbers without a suffix.

## Verify a download

Starting with v0.1.1, the Desktop workflow creates GitHub build attestations for the four archives, Stream Deck installer and `SHA256SUMS`. To verify a file with [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify), substitute its local path in this command.

```sh
gh attestation verify FILE --repo Zeffuro/fay-pixel-studio --signer-workflow Zeffuro/fay-pixel-studio/.github/workflows/desktop.yml
```

Check the source tag in the result. This verifies build provenance. Studio's built-in updater checks the size and SHA-256 digest supplied by the GitHub Releases API. Windows publisher signing is separate.
