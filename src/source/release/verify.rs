//! Verifying a resolved release's asset: gathering what each check claims, transferring the
//! payload hashed under the algorithms those claims use, and comparing. See
//! [verifying a release asset](../../../docs/repoformat.md#verifying-a-release-asset).

use std::io::Write;
use std::path::Path;

use super::resolve::ResolvedRelease;
use super::{Expected, Mismatch, Policy, ReleaseSource, ResolvedAsset, SignedRelease, Verified};
use crate::error::Error;
use crate::source::forge::Client;

/// What `release.payload` must be for `source`: the forge's digest and the remote's `sha256`,
/// and, when `source` names a checksum file, the entry for the payload in `release.checksums`,
/// fetched through `client` by its locator. `signed` is the verified bundle under
/// `verify = "packslip"`, whose signed digest and size come first, and `None` under `digest`.
pub(crate) fn expected(
    client: &Client,
    source: &ReleaseSource,
    release: &ResolvedRelease,
    signed: Option<&SignedRelease>,
) -> Result<Expected, Error> {
    debug_assert_eq!(
        matches!(source.policy, Policy::Packslip { .. }),
        signed.is_some(),
        "a Packslip source's asset is verified with its signed bundle, and only its"
    );
    let payload = &release.payload;
    let pin = source.policy.pin();
    let mut expected = match signed {
        Some(signed) => Expected::signed(payload, signed, pin),
        None => Expected::new(payload, pin),
    }
    .map_err(|mismatch| failed(payload, mismatch))?;
    if source.checksums().is_some() {
        let file = release
            .checksums
            .as_ref()
            .expect("resolution resolves the checksum file a source names, or fails");
        let text = super::checksums::fetch(client, file)?;
        let claim =
            super::checksums::claim(&file.asset, &text, &payload.asset.name).map_err(|source| {
                Error::Checksums {
                    file: file.asset.name.clone(),
                    tag: file.asset.release.tag.clone(),
                    source,
                }
            })?;
        expected.claim(claim);
    }
    Ok(expected)
}

/// Stream `payload` through `client` into `into`, the staging file at `built_at`, hashing it
/// under each algorithm `expected` claims, and verify it. Nothing is requested when nothing
/// vouches for it. Failure may leave partial content in the sink; the caller must discard it.
pub(crate) fn transfer(
    client: &Client,
    payload: &ResolvedAsset,
    expected: Expected,
    into: &mut impl Write,
    built_at: &Path,
) -> Result<Verified, Error> {
    expected
        .vouched()
        .map_err(|mismatch| failed(payload, mismatch))?;
    let transferred = client.asset(&payload.locator, &expected.algorithms(), into, built_at)?;
    expected
        .verify(&transferred)
        .map_err(|mismatch| failed(payload, mismatch))
}

fn failed(payload: &ResolvedAsset, mismatch: Mismatch) -> Error {
    Error::ReleaseVerify {
        asset: payload.asset.name.clone(),
        tag: payload.asset.release.tag.clone(),
        source: mismatch,
    }
}

#[cfg(test)]
mod tests;
