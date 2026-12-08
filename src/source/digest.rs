//! Digest algorithms, the digests they make, and hashing bytes under several algorithms at
//! once as they arrive. The algorithms are an allowlist: a digest under any other is not one
//! batfiles can check.
// Release verification, which names algorithms and parses digests, awaits its caller on this
// branch.
#![cfg_attr(not(test), expect(dead_code))]

use std::fmt::{self, Write as _};

use sha2::{Digest as _, Sha256};

/// An algorithm batfiles computes and checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Algorithm {
    Sha256,
}

impl Algorithm {
    /// Every algorithm batfiles computes and checks.
    pub const SUPPORTED: [Self; 1] = [Self::Sha256];

    /// The supported algorithm `name` names, ignoring ASCII case, as a digest's prefix does,
    /// such as `sha256`; `None` for any other name.
    pub fn named(name: &str) -> Option<Self> {
        Self::SUPPORTED
            .into_iter()
            .find(|algorithm| algorithm.name().eq_ignore_ascii_case(name))
    }

    /// Its name as a digest's prefix: `sha256`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
        }
    }

    /// How many hexadecimal digits its digests have.
    fn digits(self) -> usize {
        match self {
            Self::Sha256 => 64,
        }
    }
}

impl fmt::Display for Algorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Sha256 => "SHA-256",
        })
    }
}

/// A digest under a supported algorithm, as lowercase hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Digest {
    algorithm: Algorithm,
    hex: String,
}

impl Digest {
    /// `hex` as a digest under `algorithm`, lowercased; `None` unless it is exactly as many
    /// hexadecimal digits as the algorithm's digests have.
    pub fn parse(algorithm: Algorithm, hex: &str) -> Option<Self> {
        (hex.len() == algorithm.digits() && hex.bytes().all(|byte| byte.is_ascii_hexdigit())).then(
            || Self {
                algorithm,
                hex: hex.to_ascii_lowercase(),
            },
        )
    }

    pub fn algorithm(&self) -> Algorithm {
        self.algorithm
    }

    /// The digest as lowercase hexadecimal.
    pub fn hex(&self) -> &str {
        &self.hex
    }
}

/// `sha256:<hex>`.
impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.algorithm.name(), self.hex)
    }
}

/// Bytes being hashed under each of a set of algorithms, each computed once however many times
/// it was asked for.
pub(crate) struct Hashing(Vec<State>);

enum State {
    Sha256(Sha256),
}

impl Hashing {
    /// Hashing under each of `algorithms`; under none for an empty slice.
    pub fn new(algorithms: &[Algorithm]) -> Self {
        let mut wanted = algorithms.to_vec();
        wanted.sort_unstable();
        wanted.dedup();
        Self(
            wanted
                .into_iter()
                .map(|algorithm| match algorithm {
                    Algorithm::Sha256 => State::Sha256(Sha256::new()),
                })
                .collect(),
        )
    }

    pub fn update(&mut self, bytes: &[u8]) {
        for state in &mut self.0 {
            match state {
                State::Sha256(hasher) => hasher.update(bytes),
            }
        }
    }

    /// The digest of everything hashed, one for each algorithm, in [`Algorithm`] order.
    pub fn finish(self) -> Vec<Digest> {
        self.0
            .into_iter()
            .map(|state| match state {
                State::Sha256(hasher) => Digest {
                    algorithm: Algorithm::Sha256,
                    hex: hex(&hasher.finalize()),
                },
            })
            .collect()
    }
}

/// Encode digest bytes as lowercase hexadecimal.
fn hex(digest: &[u8]) -> String {
    digest.iter().fold(String::new(), |mut written, byte| {
        // Writing to a String cannot fail.
        let _ = write!(written, "{byte:02x}");
        written
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn an_algorithm_is_named_by_its_prefix_ignoring_case() {
        assert_eq!(Algorithm::named("sha256"), Some(Algorithm::Sha256));
        assert_eq!(Algorithm::named("SHA256"), Some(Algorithm::Sha256));
        for unsupported in ["sha512", "sha1", "sha-256", ""] {
            assert_eq!(Algorithm::named(unsupported), None, "{unsupported}");
        }
    }

    #[test]
    fn a_digest_is_exactly_its_algorithms_hexadecimal_length() {
        let digest = Digest::parse(Algorithm::Sha256, &EMPTY.to_uppercase()).expect("a digest");
        assert_eq!(digest.hex(), EMPTY, "lowercased");
        assert_eq!(digest.to_string(), format!("sha256:{EMPTY}"));
        for malformed in [
            &EMPTY[1..],
            &format!("{EMPTY}0"),
            &EMPTY.replace('e', "g"),
            "",
        ] {
            assert!(
                Digest::parse(Algorithm::Sha256, malformed).is_none(),
                "{malformed}"
            );
        }
    }

    #[test]
    fn every_byte_is_two_digits_wide() {
        assert_eq!(hex(&[0x00, 0x0f, 0xff]), "000fff");
    }

    #[test]
    fn hashing_computes_each_algorithm_once_and_none_unasked() {
        let mut hashing = Hashing::new(&[Algorithm::Sha256, Algorithm::Sha256]);
        hashing.update(b"");
        let digests = hashing.finish();
        assert_eq!(digests.len(), 1);
        assert_eq!(digests[0].hex(), EMPTY);
        assert!(Hashing::new(&[]).finish().is_empty());
    }
}
