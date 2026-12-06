# Packslip prototype (issue #41)

This is a throwaway prototype, kept for reference, of verifying a GitHub
release with the [packslip](https://packslip.dev/docs/rust/) crate before
fetching an asset. It is a standalone crate, not part of the batfiles build.
Findings are in issue #41, and the deferred proposal is in
[enhancements](../../docs/contributing/enhancements.md#signed-release-bundles).

## What it does

`src/main.rs` follows the boundary a file or archive remote would use:

1. Downloads `releases/download/TAG/packslip.sigstore.json`. Leave out TAG to
   use the latest release.
2. Verifies the bundle offline with `verify_forge` against
   `github.com/OWNER/REPO`, using the Sigstore trust root built into the
   crate. A transparency-log entry is required.
3. Checks that the verified version is the one the tag names.
4. Selects this host's artifact from the verified statement with
   `select_artifact`. The candidates are limited to the formats batfiles 0.3.0
   unpacks.
5. Downloads the artifact's signed URL and compares its SHA-256 and size with
   the signed values, as a remote's `sha256` would. It then cross-checks the
   saved file with `verify_forge`.
6. Prints what a consumer must remember: the repository-ID pin, the signer
   workflow, and `pins_workflow`.

## Run it

```sh
cargo build --release
./target/release/packslip-poc jdx/hk v2.15.0 out
./target/release/packslip-poc survey jdx/hk jdx/mise 'OWNER/REPO@TAG#BUNDLE!SUBPATH'
./target/release/packslip-poc local BUNDLE.json github.com/jdx/hk [FILE...]
```

- The plain form runs every step from the list above for this host.
- `survey` verifies each bundle and reports the artifact that six hosts would
  select. `UNSUPPORTED(fmt)` means only a format batfiles can't unpack fits.
  `NONE` means nothing fits.
- `local` verifies a bundle already on disk, and optionally some files.

`survey.tsv` is the survey of the latest release of every adopter in
`data/adopters.toml` of jdx/packslip (`b0ba482`), run on 2026-12-06.

## Measure the cost to batfiles

`batfiles-cost.patch` adds the dependency to batfiles and one `verify_forge`
call to `main`, so the code is linked:

```sh
git apply poc/packslip/batfiles-cost.patch
cargo build --profile dist
cargo tree -e normal --prefix none | sed 's/ (\*)//' | sort -u | wc -l
cargo deny check
```

These are clean builds on four cores, against integration-0.3.0 (`8fe4e0e`):

| | batfiles | + packslip |
| --- | --- | --- |
| Normal dependency packages | 112 | 253 |
| Stripped x86_64 Linux dist binary | 9.10 MB | 11.04 MB |
| Clean dist build | 121 s | 156 s |
| `cargo deny` duplicate-version warnings | 1 | 9 |
