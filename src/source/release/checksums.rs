//! A publisher's checksum file in GNU `sha256sum` format, fetched within its limit, and the
//! entry it holds for an asset. See
//! [verifying a release asset](../../../docs/repoformat.md#verifying-a-release-asset).

use std::io::{self, Write};
use std::path::Path;

use thiserror::Error;

use super::{AssetIdentity, Claim, Evidence, ResolvedAsset};
use crate::error::Error;
use crate::source::digest::{Algorithm, Digest};
use crate::source::forge::Client;

/// The most bytes a checksum file may hold: 1 MiB.
pub(crate) const LIMIT: u64 = 1024 * 1024;

/// The algorithm the format's records are under.
const ALGORITHM: Algorithm = Algorithm::Sha256;

/// The bytes of `file`, a checksum file, fetched through `client` by its locator, and never
/// by name. One larger than [`LIMIT`], as the forge describes it or as it arrives, fails.
pub(crate) fn fetch(client: &Client, file: &ResolvedAsset) -> Result<Vec<u8>, Error> {
    let too_large = || Error::Checksums {
        file: file.asset.name.clone(),
        tag: file.asset.release.tag.clone(),
        source: ChecksumError::TooLarge,
    };
    if file.size > LIMIT {
        return Err(too_large());
    }
    let mut sink = Bounded {
        bytes: Vec::new(),
        exceeded: false,
    };
    // Writing to memory fails only past the limit, so no diagnostic names `built_at`.
    let fetched = client.asset(
        &file.locator,
        &[],
        &mut sink,
        Path::new(&file.locator.browser_url),
    );
    if sink.exceeded {
        return Err(too_large());
    }
    fetched?;
    Ok(sink.bytes)
}

/// A sink in memory that refuses to hold more than [`LIMIT`] bytes.
struct Bounded {
    bytes: Vec<u8>,
    exceeded: bool,
}

impl Write for Bounded {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.bytes.len() as u64 + buf.len() as u64 > LIMIT {
            self.exceeded = true;
            return Err(io::Error::other("the checksum file exceeds its limit"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What `text`, the bytes of the checksum file `file`, claims for the asset `name`: the
/// SHA-256 of its one entry for exactly that name. Lines end at a line feed, after an optional
/// carriage return. A record is 64 hexadecimal digits, a space, a space or `*`, and the name.
/// No entry, more than one even if they agree, or a line that ends in the name after a space,
/// a tab, or `*` without being a record, fails.
pub(crate) fn claim(file: &AssetIdentity, text: &[u8], name: &str) -> Result<Claim, ChecksumError> {
    let mut entries: Vec<(usize, &[u8], Digest)> = Vec::new();
    for (index, line) in text.split(|byte| *byte == b'\n').enumerate() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let number = index + 1;
        match record(line) {
            Some((digest, named)) if named == name.as_bytes() => {
                entries.push((number, line, digest));
            }
            Some(_) => {}
            None if mentions(line, name) => {
                return Err(ChecksumError::Malformed {
                    name: name.to_owned(),
                    line: number,
                });
            }
            None => {}
        }
    }
    match &entries[..] {
        [(line, entry, digest)] => Ok(Claim {
            digest: digest.clone(),
            evidence: Evidence::ChecksumFile {
                asset: file.clone(),
                line: *line,
                entry: String::from_utf8_lossy(entry).into_owned(),
            },
        }),
        [] => Err(ChecksumError::NoEntry {
            name: name.to_owned(),
        }),
        _ => Err(ChecksumError::Duplicate {
            name: name.to_owned(),
            lines: entries.iter().map(|(line, ..)| *line).collect(),
        }),
    }
}

/// The digest and file name of `line`, if it is a record.
fn record(line: &[u8]) -> Option<(Digest, &[u8])> {
    let (hex, rest) = line.split_at_checked(64)?;
    let digest = Digest::parse(ALGORITHM, std::str::from_utf8(hex).ok()?)?;
    match rest {
        [b' ', b' ' | b'*', named @ ..] => Some((digest, named)),
        _ => None,
    }
}

/// Whether `line` ends in `name` after a space, a tab, or `*`, as a record for it might.
fn mentions(line: &[u8], name: &str) -> bool {
    line.strip_suffix(name.as_bytes())
        .and_then(<[u8]>::last)
        .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'*'))
}

/// Why a checksum file vouches for no asset.
#[derive(Debug, Error)]
pub(crate) enum ChecksumError {
    #[error("it is larger than the {LIMIT} bytes a checksum file may be")]
    TooLarge,

    #[error("it has no entry for `{name}`")]
    NoEntry { name: String },

    #[error(
        "it has more than one entry for `{name}`, on lines {}",
        lines.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    )]
    Duplicate { name: String, lines: Vec<usize> },

    #[error(
        "line {line} names `{name}` but is not a record: 64 hexadecimal digits, a space, a space \
         or `*`, and the name"
    )]
    Malformed { name: String, line: usize },
}

#[cfg(test)]
mod tests;
