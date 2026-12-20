//! Choosing a release's asset for this host by its name: the OS, architecture, C library, and
//! format it names. See [selecting an asset for the
//! host](../../../docs/repoformat.md#selecting-an-asset-for-the-host).

use std::collections::BTreeMap;
use std::fmt;

use thiserror::Error;

use super::{Libc, Version};

/// What a remote can install: an archive to unpack, or one file, as it comes or decompressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Consumes {
    /// A tar, compressed or not, or a zip: an archive remote.
    Archive,
    /// A file as it is: a file remote.
    File,
    /// A gzip, bzip2, xz, or zstd stream holding a file: a file remote with `decompress`.
    Compressed,
}

impl Consumes {
    /// The word a cache key records.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::File => "file",
            Self::Compressed => "compressed",
        }
    }
}

impl fmt::Display for Consumes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Archive => "an archive",
            Self::File => "a file",
            Self::Compressed => "a compressed file",
        })
    }
}

/// The facts selection reads, from the host's `facts`: `os`, `arch`, `libc`, and `glibc`;
/// and the host's byte order, which `facts.arch` does not say.
#[derive(Debug, Clone)]
pub(crate) struct Host {
    pub os: String,
    pub arch: String,
    /// `gnu`, `musl`, or empty when unknown.
    pub libc: String,
    /// glibc's version, when known.
    pub glibc: Option<Version>,
    pub little_endian: bool,
}

impl Host {
    /// The host `facts` describe; a missing fact is unknown.
    pub fn from_facts(facts: &BTreeMap<String, String>) -> Self {
        let fact = |name: &str| facts.get(name).cloned().unwrap_or_default();
        Self {
            os: fact("os"),
            arch: fact("arch"),
            libc: fact("libc"),
            glibc: Version::parse(&fact("glibc")),
            // Batfiles runs natively, so its own byte order is the host's.
            little_endian: cfg!(target_endian = "little"),
        }
    }

    /// The architecture as asset names tell it apart: `facts.arch`, except that a
    /// little-endian `powerpc64` is `powerpc64le`, whose executables a big-endian host cannot
    /// run, nor the reverse.
    pub fn architecture(&self) -> &str {
        match self.arch.as_str() {
            "powerpc64" if self.little_endian => "powerpc64le",
            arch => arch,
        }
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.os, self.architecture())?;
        if self.os != LINUX {
            return Ok(());
        }
        match (self.libc.as_str(), &self.glibc) {
            ("gnu", Some(version)) => write!(f, " with glibc {version}"),
            ("gnu", None) => f.write_str(" with glibc of an unknown version"),
            ("musl", _) => f.write_str(" with musl"),
            _ => f.write_str(" with an unknown C library"),
        }
    }
}

/// How the C library is chosen among Linux builds.
#[derive(Debug, Clone)]
pub(crate) struct LibcChoice {
    pub libc: Libc,
    /// The publisher's declared minimum glibc for its GNU build.
    pub glibc_min: Option<Version>,
}

/// Why no asset was chosen. Each lists the names a manifest's `asset` could choose among.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum SelectError {
    #[error("no asset fits {host} as {consumes}; its assets are {}", list(.assets))]
    NoneFits {
        host: String,
        consumes: Consumes,
        assets: Vec<String>,
    },

    #[error("no {family} build fits {host}; the assets that fit otherwise are {}", list(.fitting))]
    NoLibc {
        family: &'static str,
        host: String,
        fitting: Vec<String>,
    },

    #[error("{} fit {host} equally well", list(.tied))]
    Tied { host: String, tied: Vec<String> },
}

/// `names`, quoted and separated by commas.
fn list(names: &[String]) -> String {
    if names.is_empty() {
        return "none".to_owned();
    }
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    quoted.join(", ")
}

/// `facts.os` on Linux, the one OS whose builds differ by C library.
const LINUX: &str = "linux";

/// What a word in an asset's name says about the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    /// Built for this `facts.os`.
    Os(&'static str),
    /// Built for this `facts.arch`.
    Arch(&'static str),
    /// Platform-specific, but the host facts cannot establish ABI compatibility.
    UnsupportedArch,
    /// Built for every macOS architecture.
    Universal,
    Gnu,
    Musl,
    /// Linked with Microsoft's C runtime: the native Windows build.
    Msvc,
}

/// Words asset names use, each with what it says. Matched whole, between characters that are
/// not ASCII letters or digits, longest first, so `x86_64` is never read as `x86`.
const WORDS: &[(&str, &[Says])] = &[
    ("linux", &[Says::Os("linux")]),
    ("macos", &[Says::Os("macos")]),
    ("macosx", &[Says::Os("macos")]),
    ("darwin", &[Says::Os("macos")]),
    ("apple", &[Says::Os("macos")]),
    ("osx", &[Says::Os("macos")]),
    ("mac", &[Says::Os("macos")]),
    ("windows", &[Says::Os("windows")]),
    ("win", &[Says::Os("windows")]),
    ("win32", &[Says::Os("windows")]),
    ("win64", &[Says::Os("windows"), Says::Arch("x86_64")]),
    ("mingw", &[Says::Os("windows")]),
    ("mingw64", &[Says::Os("windows")]),
    ("freebsd", &[Says::Os("freebsd")]),
    ("netbsd", &[Says::Os("netbsd")]),
    ("openbsd", &[Says::Os("openbsd")]),
    ("dragonfly", &[Says::Os("dragonfly")]),
    ("illumos", &[Says::Os("illumos")]),
    ("solaris", &[Says::Os("solaris")]),
    ("android", &[Says::Os("android")]),
    ("androideabi", &[Says::Os("android"), Says::Arch("arm")]),
    ("x86_64", &[Says::Arch("x86_64")]),
    ("x86-64", &[Says::Arch("x86_64")]),
    ("amd64", &[Says::Arch("x86_64")]),
    ("x64", &[Says::Arch("x86_64")]),
    ("aarch64", &[Says::Arch("aarch64")]),
    ("arm64", &[Says::Arch("aarch64")]),
    ("armv8", &[Says::Arch("aarch64")]),
    ("i386", &[Says::Arch("x86")]),
    ("i486", &[Says::Arch("x86")]),
    ("i586", &[Says::Arch("x86")]),
    ("i686", &[Says::Arch("x86")]),
    ("x86", &[Says::Arch("x86")]),
    ("386", &[Says::Arch("x86")]),
    ("ia32", &[Says::Arch("x86")]),
    ("arm", &[Says::Arch("arm")]),
    ("armv5", &[Says::Arch("arm")]),
    ("armv6", &[Says::Arch("arm")]),
    ("armv6l", &[Says::Arch("arm")]),
    ("armv7", &[Says::Arch("arm")]),
    ("armv7l", &[Says::Arch("arm")]),
    ("armv7a", &[Says::Arch("arm")]),
    ("armhf", &[Says::Arch("arm")]),
    ("armel", &[Says::Arch("arm")]),
    ("gnueabi", &[Says::Arch("arm"), Says::Gnu]),
    ("gnueabihf", &[Says::Arch("arm"), Says::Gnu]),
    ("musleabi", &[Says::Arch("arm"), Says::Musl]),
    ("musleabihf", &[Says::Arch("arm"), Says::Musl]),
    ("riscv64", &[Says::Arch("riscv64")]),
    ("riscv64gc", &[Says::Arch("riscv64")]),
    ("mips", &[Says::UnsupportedArch]),
    ("mipsel", &[Says::UnsupportedArch]),
    ("mipsle", &[Says::UnsupportedArch]),
    ("mips64", &[Says::UnsupportedArch]),
    ("mips64el", &[Says::UnsupportedArch]),
    ("mips64le", &[Says::UnsupportedArch]),
    ("mipsr6", &[Says::UnsupportedArch]),
    ("mipsr6el", &[Says::UnsupportedArch]),
    ("mips64r6", &[Says::UnsupportedArch]),
    ("mips64r6el", &[Says::UnsupportedArch]),
    ("mipsisa32r6", &[Says::UnsupportedArch]),
    ("mipsisa32r6el", &[Says::UnsupportedArch]),
    ("mipsisa64r6", &[Says::UnsupportedArch]),
    ("mipsisa64r6el", &[Says::UnsupportedArch]),
    ("ppc", &[Says::Arch("powerpc")]),
    ("powerpc", &[Says::Arch("powerpc")]),
    ("ppc64le", &[Says::Arch("powerpc64le")]),
    ("ppc64el", &[Says::Arch("powerpc64le")]),
    ("powerpc64le", &[Says::Arch("powerpc64le")]),
    ("ppc64", &[Says::Arch("powerpc64")]),
    ("ppc64be", &[Says::Arch("powerpc64")]),
    ("powerpc64", &[Says::Arch("powerpc64")]),
    ("s390x", &[Says::Arch("s390x")]),
    ("loongarch64", &[Says::Arch("loongarch64")]),
    ("loong64", &[Says::Arch("loongarch64")]),
    ("universal", &[Says::Universal]),
    ("universal2", &[Says::Universal]),
    ("gnu", &[Says::Gnu]),
    ("glibc", &[Says::Gnu]),
    ("manylinux", &[Says::Os("linux"), Says::Gnu]),
    ("musl", &[Says::Musl]),
    ("msvc", &[Says::Msvc]),
];

/// Words naming a build that is not the program itself, or a variant of it, which selection
/// leaves out: debug symbols, special builds, installers, sources, and documents.
const LEFT_OUT: &[&str] = &[
    "debug",
    "dbg",
    "debuginfo",
    "symbols",
    "baseline",
    "fips",
    "installer",
    "setup",
    "source",
    "sources",
    "src",
    "sbom",
    "checksum",
    "checksums",
    "sha256sum",
    "sha256sums",
    "sha512sums",
    "md5sums",
    "signature",
    "signatures",
    "attestation",
    "provenance",
    "license",
    "readme",
    "changelog",
    "completions",
    "manpages",
];

/// Archive suffixes, in the order selection prefers them, those of one format together.
const ARCHIVES: &[&[&str]] = &[
    &[".tar.gz", ".tgz"],
    &[".tar.xz", ".txz"],
    &[".tar.zst", ".tzst"],
    &[".tar.bz2", ".tbz2", ".tbz"],
    &[".tar"],
    &[".zip"],
];

/// Compressed-file suffixes, in the order selection prefers them.
const COMPRESSED: &[&[&str]] = &[&[".gz"], &[".xz"], &[".zst"], &[".bz2"]];

/// Suffixes of files no remote installs: packages, other archive formats, signatures,
/// checksums, scripts, and documents.
const NOT_INSTALLED: &[&str] = &[
    ".7z",
    ".rar",
    ".lz",
    ".lz4",
    ".lzma",
    ".z",
    ".deb",
    ".rpm",
    ".apk",
    ".msi",
    ".msix",
    ".pkg",
    ".dmg",
    ".snap",
    ".flatpak",
    ".whl",
    ".jar",
    ".vsix",
    ".nupkg",
    ".txt",
    ".md",
    ".json",
    ".jsonl",
    ".yaml",
    ".yml",
    ".toml",
    ".xml",
    ".html",
    ".pdf",
    ".sig",
    ".asc",
    ".minisig",
    ".pem",
    ".crt",
    ".cert",
    ".pub",
    ".key",
    ".sha1",
    ".sha256",
    ".sha512",
    ".md5",
    ".sum",
    ".sums",
    ".b3",
    ".sbom",
    ".spdx",
    ".intoto",
    ".bundle",
    ".sigstore",
    ".pdb",
    ".sh",
    ".ps1",
    ".bat",
    ".cmd",
];

/// What an asset's name says about it.
#[derive(Debug, Default)]
struct Described {
    os: Vec<&'static str>,
    arch: Vec<&'static str>,
    unsupported_arch: bool,
    universal: bool,
    gnu: bool,
    musl: bool,
    msvc: bool,
    /// The least glibc its name says it needs, such as `manylinux_2_28`'s.
    glibc_min: Option<Version>,
    left_out: bool,
}

impl Described {
    /// What `stem`, a lowercase name without its format's suffix, says.
    fn of(stem: &str) -> Self {
        let glibc_min = glibc_min(stem);
        let mut described = Self {
            // A minimum glibc says GNU, though `glibc2.17` is not the word `glibc` alone.
            gnu: glibc_min.is_some(),
            glibc_min,
            ..Self::default()
        };
        let mut words: Vec<&(&str, &[Says])> = WORDS.iter().collect();
        words.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
        let mut taken = vec![false; stem.len()];
        for (word, says) in words {
            for (start, _) in stem.match_indices(word) {
                let end = start + word.len();
                let bounded = |at: Option<char>| at.is_none_or(|c| !c.is_ascii_alphanumeric());
                if taken[start..end].iter().any(|taken| *taken)
                    || !bounded(stem[..start].chars().next_back())
                    || !bounded(stem[end..].chars().next())
                {
                    continue;
                }
                taken[start..end].fill(true);
                for said in *says {
                    match said {
                        Says::Os(os) => described.os.push(os),
                        Says::Arch(arch) => described.arch.push(arch),
                        Says::UnsupportedArch => described.unsupported_arch = true,
                        Says::Universal => described.universal = true,
                        Says::Gnu => described.gnu = true,
                        Says::Musl => described.musl = true,
                        Says::Msvc => described.msvc = true,
                    }
                }
            }
        }
        // Android's target triples say `linux` too, as in `aarch64-linux-android`.
        if described.os.contains(&"android") {
            described.os.retain(|os| *os != LINUX);
        }
        described.left_out = stem
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| LEFT_OUT.contains(&word));
        described
    }

    /// Whether the name says nothing about the platform.
    fn says_no_platform(&self) -> bool {
        self.os.is_empty() && self.arch.is_empty() && !self.unsupported_arch && !self.universal
    }
}

/// The least glibc a lowercase name says a build needs: `glibc2.17`, `glibc-2.28`, or
/// `glibc_2_31`; `manylinux_2_28`; or `manylinux2014`, `manylinux2010`, or `manylinux1`.
fn glibc_min(name: &str) -> Option<Version> {
    let numbered = |rest: &str| {
        let rest = rest.strip_prefix(['-', '_', '.']).unwrap_or(rest);
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_'))
            .unwrap_or(rest.len());
        let version = rest[..end].trim_end_matches(['.', '_']).replace('_', ".");
        version
            .contains('.')
            .then(|| Version::parse(&version))
            .flatten()
    };
    if let Some(at) = name.find("glibc") {
        return numbered(&name[at + "glibc".len()..]);
    }
    let rest = &name[name.find("manylinux")? + "manylinux".len()..];
    if rest.starts_with('_') {
        return numbered(rest);
    }
    let legacy = [("2014", "2.17"), ("2010", "2.12"), ("1", "2.5")];
    legacy
        .iter()
        .find(|(tag, _)| rest.starts_with(tag))
        .and_then(|(_, version)| Version::parse(version))
}

/// The preference rank of `name`'s format among those `consumes` takes on `host`, lower first,
/// and the name without the format's suffix; `None` if the remote cannot install it.
fn format(name: &str, consumes: Consumes, host: &Host) -> Option<(usize, String)> {
    let lower = name.to_ascii_lowercase();
    let ranked = |families: &[&[&str]]| {
        families.iter().enumerate().find_map(|(rank, suffixes)| {
            suffixes
                .iter()
                .find(|suffix| lower.ends_with(**suffix))
                .map(|suffix| (rank, lower[..lower.len() - suffix.len()].to_owned()))
        })
    };
    let archive = ranked(ARCHIVES);
    match consumes {
        Consumes::Archive => archive.map(|(rank, stem)| {
            // Windows publishes zips; prefer one there.
            let zip = ARCHIVES.len() - 1;
            let rank = match (host.os == "windows", rank == zip) {
                (true, true) => 0,
                (true, false) => rank + 1,
                (false, _) => rank,
            };
            (rank, stem)
        }),
        Consumes::Compressed if archive.is_none() => {
            // The stream holds one file, which must be one a file remote installs.
            let (rank, inner) = ranked(COMPRESSED)?;
            let (file_rank, stem) = file(&inner, host)?;
            Some((rank * 2 + file_rank, stem))
        }
        Consumes::File if archive.is_none() && ranked(COMPRESSED).is_none() => file(&lower, host),
        Consumes::Compressed | Consumes::File => None,
    }
}

/// The preference rank of `lower`, a lowercase name that is neither an archive nor compressed,
/// as a file a file remote installs on `host`, and the name without any `.exe`; `None` if it is
/// another archive format, a package, a signature, a checksum, a script, a document, or off
/// Windows an `.exe`.
fn file(lower: &str, host: &Host) -> Option<(usize, String)> {
    let archive = ARCHIVES
        .iter()
        .chain(COMPRESSED)
        .flat_map(|suffixes| suffixes.iter())
        .any(|suffix| lower.ends_with(suffix));
    if archive || NOT_INSTALLED.iter().any(|suffix| lower.ends_with(suffix)) {
        return None;
    }
    match lower.strip_suffix(".exe") {
        Some(stem) if host.os == "windows" => Some((0, stem.to_owned())),
        Some(_) => None,
        None => Some((1, lower.to_owned())),
    }
}

/// One asset that fits the host, with how well.
struct Candidate {
    index: usize,
    format: usize,
    /// How much the name says that matches the host.
    score: u32,
    described: Described,
}

/// The index in `names` of the asset that fits `host` best as what `consumes` takes, choosing
/// among Linux builds by `choice`.
///
/// An asset fits when its format is one `consumes` takes, its name names no variant left out,
/// and each OS, architecture, and (on Linux) C library it names is the host's or unnamed;
/// once any asset names an OS or architecture, one naming neither does not fit. Among those,
/// the one naming the most that matches wins, then the preferred format; a tie fails.
pub(crate) fn select(
    names: &[&str],
    host: &Host,
    consumes: Consumes,
    choice: &LibcChoice,
) -> Result<usize, SelectError> {
    let installable: Vec<Candidate> = names
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let (format, stem) = format(name, consumes, host)?;
            let described = Described::of(&stem);
            (!described.left_out).then_some(Candidate {
                index,
                format,
                score: 0,
                described,
            })
        })
        .collect();
    let any_platform = installable
        .iter()
        .any(|candidate| !candidate.described.says_no_platform());
    let mut fitting: Vec<Candidate> = installable
        .into_iter()
        .filter_map(|mut candidate| {
            let described = &candidate.described;
            if described.unsupported_arch || (any_platform && described.says_no_platform()) {
                return None;
            }
            let os = if described.os.is_empty() {
                0
            } else if described.os.contains(&host.os.as_str()) {
                2
            } else {
                return None;
            };
            let arch = if described.arch.contains(&host.architecture()) {
                2
            } else if described.arch.is_empty() && !described.universal {
                0
            } else if described.universal && described.arch.is_empty() && host.os == "macos" {
                1
            } else {
                return None;
            };
            let msvc = if host.os == "windows" && described.msvc {
                2
            } else {
                0
            };
            candidate.score = os + arch + msvc;
            Some(candidate)
        })
        .collect();
    let host_text = host.to_string();
    let named = |candidates: &[Candidate]| -> Vec<String> {
        candidates
            .iter()
            .map(|candidate| names[candidate.index].to_owned())
            .collect()
    };
    if fitting.is_empty() {
        return Err(SelectError::NoneFits {
            host: host_text,
            consumes,
            assets: names.iter().map(|name| (*name).to_owned()).collect(),
        });
    }
    if host.os == LINUX {
        fitting =
            by_libc(fitting, host, choice).map_err(|(family, fitting)| SelectError::NoLibc {
                family,
                host: host_text.clone(),
                fitting: named(&fitting),
            })?;
    }
    let rank = |candidate: &Candidate| (std::cmp::Reverse(candidate.score), candidate.format);
    let top = fitting.iter().map(rank).min();
    let tied: Vec<Candidate> = fitting
        .into_iter()
        .filter(|candidate| Some(rank(candidate)) == top)
        .collect();
    match &tied[..] {
        [chosen] => Ok(chosen.index),
        _ => Err(SelectError::Tied {
            host: host_text,
            tied: named(&tied),
        }),
    }
}

/// A Linux build's C library, as its name says: one family, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Gnu,
    Musl,
}

/// The Linux builds among `fitting` that `choice` allows on `host`, each naming the C library
/// wanted scoring higher; or, if none, the words for the family wanted and every build that
/// fit otherwise.
///
/// An explicit family takes only its builds. `auto` on a GNU host takes GNU builds and those
/// naming no C library, falling back to musl builds if there are none; on a musl host, musl
/// builds and those naming none; with the C library unknown, every build, scoring none higher.
/// A GNU build whose minimum glibc, the higher of `choice`'s and its name's, exceeds the
/// host's known version never fits; one with either unknown does.
fn by_libc(
    fitting: Vec<Candidate>,
    host: &Host,
    choice: &LibcChoice,
) -> Result<Vec<Candidate>, (&'static str, Vec<Candidate>)> {
    let family = |candidate: &Candidate| match (candidate.described.gnu, candidate.described.musl) {
        (true, false) => Some(Family::Gnu),
        (false, true) => Some(Family::Musl),
        _ => None,
    };
    let runs = |candidate: &Candidate| {
        let needs = choice
            .glibc_min
            .clone()
            .max(candidate.described.glibc_min.clone());
        !matches!((&host.glibc, needs), (Some(has), Some(needs)) if needs > *has)
    };
    // The family wanted; whether builds naming none are kept too; and the words for it.
    let (family_wanted, unnamed_too, words) = match (choice.libc, host.libc.as_str()) {
        (Libc::Gnu, _) => (Family::Gnu, false, "GNU"),
        (Libc::Musl, _) => (Family::Musl, false, "musl"),
        (Libc::Auto, "gnu") => (Family::Gnu, true, "suitable"),
        (Libc::Auto, "musl") => (Family::Musl, true, "musl"),
        (Libc::Auto, _) => return Ok(fitting),
    };
    let is_musl = |candidate: &Candidate| family(candidate) == Some(Family::Musl);
    let wanted = |candidate: &Candidate| {
        family(candidate) == Some(family_wanted)
            && (family_wanted == Family::Musl || runs(candidate))
    };
    let unnamed = |candidate: &Candidate| unnamed_too && family(candidate).is_none();
    let mut kept: Vec<usize> = (0..fitting.len())
        .filter(|at| wanted(&fitting[*at]) || unnamed(&fitting[*at]))
        .collect();
    if kept.is_empty() && unnamed_too && family_wanted == Family::Gnu {
        kept = (0..fitting.len())
            .filter(|at| is_musl(&fitting[*at]))
            .collect();
    }
    if kept.is_empty() {
        return Err((words, fitting));
    }
    Ok(fitting
        .into_iter()
        .enumerate()
        .filter(|(at, _)| kept.contains(at))
        .map(|(_, mut candidate)| {
            if wanted(&candidate) {
                candidate.score += 2;
            }
            candidate
        })
        .collect())
}

#[cfg(test)]
mod tests;
