//! The Unix permissions a manifest gives a file, as `mode = "0755"` writes them.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};

/// Permission bits from `0000` through `0777`, written as four octal digits in quotes. A number
/// is refused: TOML would read an unquoted `755` as decimal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileMode(u32);

impl FileMode {
    /// The permission bits, as `chmod` takes them.
    pub fn bits(self) -> u32 {
        self.0
    }

    fn parse(written: &str) -> Option<Self> {
        let digits = written.strip_prefix('0')?;
        let octal = digits.len() == 3 && digits.bytes().all(|digit| matches!(digit, b'0'..=b'7'));
        octal
            .then(|| u32::from_str_radix(digits, 8).ok().map(Self))
            .flatten()
    }
}

impl<'de> Deserialize<'de> for FileMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FileModeVisitor;

        impl Visitor<'_> for FileModeVisitor {
            type Value = FileMode;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("four octal digits in quotes, from `\"0000\"` through `\"0777\"`")
            }

            fn visit_str<E: de::Error>(self, written: &str) -> Result<FileMode, E> {
                FileMode::parse(written)
                    .ok_or_else(|| E::invalid_value(de::Unexpected::Str(written), &self))
            }
        }

        deserializer.deserialize_any(FileModeVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_is_exactly_four_octal_digits_with_no_special_bits() {
        for (written, bits) in [
            ("0000", 0),
            ("0600", 0o600),
            ("0755", 0o755),
            ("0777", 0o777),
        ] {
            assert_eq!(FileMode::parse(written), Some(FileMode(bits)), "{written}");
        }
        for written in [
            "", "755", "00755", "1755", "4755", "0o755", "0788", "+755", "0+55", "rwx", " 0755",
        ] {
            assert_eq!(FileMode::parse(written), None, "{written}");
        }
    }
}
