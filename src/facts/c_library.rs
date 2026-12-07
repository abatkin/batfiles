//! Which C library a Linux machine's programs load, found by its dynamic loader at the path
//! the platform ABI fixes for it, and glibc's version from the banner in `libc.so.6`. Runs no
//! command and lists no directory. See
//! [the C library](../../docs/environment.md#the-c-library).

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// For each architecture, as `std::env::consts::ARCH` names it, where its glibc and its musl
/// loaders are, relative to the root.
const LOADERS: [(&str, &[&str], &[&str]); 8] = [
    (
        "x86_64",
        &["lib64/ld-linux-x86-64.so.2"],
        &["lib/ld-musl-x86_64.so.1"],
    ),
    (
        "aarch64",
        &["lib/ld-linux-aarch64.so.1"],
        &["lib/ld-musl-aarch64.so.1"],
    ),
    ("x86", &["lib/ld-linux.so.2"], &["lib/ld-musl-i386.so.1"]),
    (
        "arm",
        &["lib/ld-linux-armhf.so.3", "lib/ld-linux.so.3"],
        &["lib/ld-musl-armhf.so.1", "lib/ld-musl-arm.so.1"],
    ),
    (
        "riscv64",
        &[
            "lib/ld-linux-riscv64-lp64d.so.1",
            "lib/ld-linux-riscv64-lp64.so.1",
        ],
        &["lib/ld-musl-riscv64.so.1"],
    ),
    (
        "powerpc64",
        &["lib64/ld64.so.2", "lib64/ld64.so.1"],
        &["lib/ld-musl-powerpc64le.so.1", "lib/ld-musl-powerpc64.so.1"],
    ),
    ("s390x", &["lib/ld64.so.1"], &["lib/ld-musl-s390x.so.1"]),
    (
        "loongarch64",
        &["lib64/ld-linux-loongarch-lp64d.so.1"],
        &["lib/ld-musl-loongarch64.so.1"],
    ),
];

/// The most of a loader or of `libc.so.6` read looking for what it says.
const LIBRARY_LIMIT: u64 = 64 << 20;

/// What every musl loader's name holds, which a stand-in that starts musl's loader names and
/// glibc's loader never does.
const MUSL_LOADER: &[u8] = b"ld-musl-";

/// The C library a probe found.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CLibrary {
    /// GNU libc, and its release version if the banner in `libc.so.6` beside its loader gives
    /// one.
    Gnu(Option<String>),
    Musl,
    /// Neither loader, or an architecture with none known.
    Unknown,
}

impl CLibrary {
    /// The `libc` fact: `gnu`, `musl`, or empty.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Gnu(_) => "gnu",
            Self::Musl => "musl",
            Self::Unknown => "",
        }
    }

    /// The `glibc` fact: glibc's version, or empty.
    pub fn glibc_version(&self) -> &str {
        match self {
            Self::Gnu(Some(version)) => version,
            _ => "",
        }
    }
}

/// Probe under `root` for the C library of `arch`. A glibc loader is GNU libc unless it is a
/// stand-in for musl's: one of the musl loaders under another name, or a file that names a musl
/// loader, as the stub a glibc compatibility layer installs does to start it. Otherwise any musl
/// loader is musl. Loaders are probed in [`LOADERS`] order, and a symbolic link's target
/// resolves on the real filesystem, so one under `root` should be relative.
pub(super) fn probe(root: &Path, arch: &str) -> CLibrary {
    let Some((_, gnu, musl)) = LOADERS.iter().find(|(name, ..)| *name == arch) else {
        return CLibrary::Unknown;
    };
    let musl: Vec<PathBuf> = musl
        .iter()
        .filter_map(|path| loader(&root.join(path)))
        .collect();
    for path in *gnu {
        let named = root.join(path);
        if let Some(resolved) = loader(&named)
            && !musl.contains(&resolved)
            && !read(&resolved).is_some_and(|bytes| find(&bytes, MUSL_LOADER).is_some())
        {
            return CLibrary::Gnu(glibc_version(&resolved, &named));
        }
    }
    if musl.is_empty() {
        CLibrary::Unknown
    } else {
        CLibrary::Musl
    }
}

/// The file at `path` with every link resolved, if a file is there.
fn loader(path: &Path) -> Option<PathBuf> {
    let resolved = fs::canonicalize(path).ok()?;
    fs::metadata(&resolved).ok()?.is_file().then_some(resolved)
}

/// The version glibc's banner gives in `libc.so.6` beside the loader: in the directory its
/// links lead to, then in the one it is named in.
fn glibc_version(resolved: &Path, named: &Path) -> Option<String> {
    [resolved, named]
        .into_iter()
        .filter_map(Path::parent)
        .find_map(|directory| banner_version(&read(&directory.join("libc.so.6"))?))
}

/// Up to [`LIBRARY_LIMIT`] bytes of the file at `path`, if it can be read.
fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(LIBRARY_LIMIT)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// The version in the first glibc banner in `bytes` that gives one:
/// `GNU C Library <package> release version <version>`, ended by `.` or `,` on the same line,
/// where the version is two or more dot-separated numbers.
fn banner_version(bytes: &[u8]) -> Option<String> {
    const BANNER: &[u8] = b"GNU C Library ";
    const VERSION: &[u8] = b" release version ";
    let mut rest = bytes;
    while let Some(start) = find(rest, BANNER) {
        rest = &rest[start + BANNER.len()..];
        let line = &rest[..rest
            .iter()
            .position(|&byte| byte == b'\n' || byte == 0)
            .unwrap_or(rest.len())];
        let Some(at) = find(line, VERSION) else {
            continue;
        };
        let after = &line[at + VERSION.len()..];
        let end = after
            .iter()
            .position(|&byte| !(byte.is_ascii_digit() || byte == b'.'))
            .unwrap_or(after.len());
        let version = std::str::from_utf8(&after[..end])
            .unwrap_or_default()
            .trim_end_matches('.');
        if version.split('.').count() >= 2 && version.split('.').all(|part| !part.is_empty()) {
            return Some(version.to_owned());
        }
    }
    None
}

/// Where `needle` first occurs in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEBIAN: &[u8] = b"\x7fELF\0\0GNU C Library (Debian GLIBC 2.41-12+deb13u5) stable \
        release version 2.41.\nCopyright (C) 2025 Free Software Foundation, Inc.\n\0";

    /// A root holding each of `files`, a relative path and its contents.
    fn root(files: &[(&str, &[u8])]) -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("a temporary root");
        for (path, contents) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().expect("a parent")).expect("parents");
            fs::write(path, contents).expect("a fixture file");
        }
        root
    }

    fn probe_x86_64(files: &[(&str, &[u8])]) -> CLibrary {
        probe(root(files).path(), "x86_64")
    }

    #[test]
    fn the_banner_gives_the_release_version_in_every_style() {
        let cases: [(&[u8], Option<&str>); 9] = [
            (DEBIAN, Some("2.41")),
            (
                b"GNU C Library (GNU libc) stable release version 2.28.\n",
                Some("2.28"),
            ),
            (
                b"GNU C Library (GNU libc) stable release version 2.17, by Roland McGrath et al.\n",
                Some("2.17"),
            ),
            (
                b"GNU C Library (GNU libc) development release version 2.39.9000.\n",
                Some("2.39.9000"),
            ),
            (
                b"GNU C Library is mentioned\0GNU C Library (GNU libc) release version 2.31.",
                Some("2.31"),
            ),
            (
                b"GNU C Library (GNU libc) stable release version 2.\n",
                None,
            ),
            (
                b"GNU C Library (GNU libc) stable release version two.\n",
                None,
            ),
            (
                b"GNU C Library (GNU libc)\nstable release version 2.39.\n",
                None,
            ),
            (b"stable release version 2.39.\n", None),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                banner_version(bytes).as_deref(),
                expected,
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    #[test]
    fn the_glibc_loader_and_its_libc_give_gnu_and_its_version() {
        let found = probe_x86_64(&[
            ("lib64/ld-linux-x86-64.so.2", b"loader"),
            ("lib64/libc.so.6", DEBIAN),
        ]);
        assert_eq!(found, CLibrary::Gnu(Some("2.41".to_owned())));
        assert_eq!((found.name(), found.glibc_version()), ("gnu", "2.41"));
    }

    #[test]
    fn a_glibc_loader_without_a_readable_version_is_gnu_of_unknown_version() {
        for libc in [None, Some(&b"no banner here"[..])] {
            let mut files: Vec<(&str, &[u8])> = vec![("lib64/ld-linux-x86-64.so.2", b"loader")];
            files.extend(libc.map(|contents| ("lib64/libc.so.6", contents)));
            let found = probe_x86_64(&files);
            assert_eq!(found, CLibrary::Gnu(None));
            assert_eq!((found.name(), found.glibc_version()), ("gnu", ""));
        }
    }

    #[test]
    fn the_musl_loader_alone_is_musl() {
        let found = probe_x86_64(&[("lib/ld-musl-x86_64.so.1", b"musl")]);
        assert_eq!((found.name(), found.glibc_version()), ("musl", ""));
    }

    #[test]
    fn a_glibc_loader_beside_the_musl_loader_is_gnu_whichever_was_made_first() {
        let glibc: (&str, &[u8]) = ("lib64/ld-linux-x86-64.so.2", b"loader");
        let libc: (&str, &[u8]) = ("lib64/libc.so.6", DEBIAN);
        let musl: (&str, &[u8]) = ("lib/ld-musl-x86_64.so.1", b"musl");
        for files in [[glibc, libc, musl], [musl, libc, glibc]] {
            assert_eq!(probe_x86_64(&files), CLibrary::Gnu(Some("2.41".to_owned())));
        }
        assert_eq!(probe_x86_64(&[musl, glibc]), CLibrary::Gnu(None));
    }

    /// A stand-in loader, as gcompat builds one: a musl program that starts the musl loader.
    const GCOMPAT_LOADER: &[u8] = b"\x7fELF\0/lib/ld-musl-x86_64.so.1\0\0";

    #[test]
    fn a_glibc_loader_that_starts_the_musl_loader_is_musl() {
        let found = probe_x86_64(&[
            ("lib/ld-musl-x86_64.so.1", b"musl"),
            ("lib64/ld-linux-x86-64.so.2", GCOMPAT_LOADER),
            ("lib64/libc.so.6", b"libgcompat"),
        ]);
        assert_eq!((found.name(), found.glibc_version()), ("musl", ""));
    }

    #[test]
    fn no_loader_an_unlisted_architecture_or_a_directory_is_unknown() {
        assert_eq!(probe_x86_64(&[]), CLibrary::Unknown);
        let both = root(&[
            ("lib64/ld-linux-x86-64.so.2", b"loader"),
            ("lib/ld-musl-x86_64.so.1", b"musl"),
        ]);
        assert_eq!(probe(both.path(), "sparc64"), CLibrary::Unknown);
        assert_eq!(probe(both.path(), "aarch64"), CLibrary::Unknown);
        let directory = root(&[("lib64/ld-linux-x86-64.so.2/inside", b"")]);
        assert_eq!(probe(directory.path(), "x86_64"), CLibrary::Unknown);
        assert_eq!(CLibrary::Unknown.name(), "");
    }

    #[test]
    fn each_architecture_probes_its_own_loaders() {
        let aarch64 = root(&[
            ("lib/ld-linux-aarch64.so.1", b"loader"),
            ("lib/libc.so.6", DEBIAN),
        ]);
        assert_eq!(
            probe(aarch64.path(), "aarch64"),
            CLibrary::Gnu(Some("2.41".to_owned()))
        );
        let armhf = root(&[("lib/ld-musl-armhf.so.1", b"musl")]);
        assert_eq!(probe(armhf.path(), "arm"), CLibrary::Musl);
    }

    #[cfg(unix)]
    mod links {
        use std::os::unix::fs::symlink;

        use super::*;

        #[test]
        fn the_version_is_read_beside_the_file_the_loader_links_to() {
            let root = root(&[
                ("lib/x86_64-linux-gnu/ld-linux-x86-64.so.2", b"loader"),
                ("lib/x86_64-linux-gnu/libc.so.6", DEBIAN),
            ]);
            fs::create_dir(root.path().join("lib64")).expect("lib64");
            symlink(
                "../lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
                root.path().join("lib64/ld-linux-x86-64.so.2"),
            )
            .expect("a link");
            assert_eq!(
                probe(root.path(), "x86_64"),
                CLibrary::Gnu(Some("2.41".to_owned()))
            );
        }

        #[test]
        fn a_glibc_loader_that_is_the_musl_loader_is_musl() {
            let root = root(&[("lib/ld-musl-x86_64.so.1", b"musl")]);
            fs::create_dir(root.path().join("lib64")).expect("lib64");
            symlink(
                "../lib/ld-musl-x86_64.so.1",
                root.path().join("lib64/ld-linux-x86-64.so.2"),
            )
            .expect("a link");
            assert_eq!(probe(root.path(), "x86_64"), CLibrary::Musl);
        }

        /// Alpine's `gcompat` package: its own loader in `/lib`, linked from `/lib64`, and
        /// `libc.so.6` linked to `libgcompat.so.0`.
        #[test]
        fn alpine_gcompat_as_packaged_is_musl() {
            let root = root(&[
                ("lib/ld-musl-x86_64.so.1", b"musl"),
                ("lib/ld-linux-x86-64.so.2", GCOMPAT_LOADER),
                ("lib/libgcompat.so.0", b"libgcompat"),
            ]);
            fs::create_dir(root.path().join("lib64")).expect("lib64");
            symlink(
                "../lib/ld-linux-x86-64.so.2",
                root.path().join("lib64/ld-linux-x86-64.so.2"),
            )
            .expect("a link");
            symlink("libgcompat.so.0", root.path().join("lib/libc.so.6")).expect("a link");
            let found = probe(root.path(), "x86_64");
            assert_eq!((found.name(), found.glibc_version()), ("musl", ""));
        }

        #[test]
        fn a_dangling_glibc_loader_is_no_evidence() {
            let root = root(&[("lib/ld-musl-x86_64.so.1", b"musl")]);
            fs::create_dir(root.path().join("lib64")).expect("lib64");
            symlink("absent", root.path().join("lib64/ld-linux-x86-64.so.2")).expect("a link");
            assert_eq!(probe(root.path(), "x86_64"), CLibrary::Musl);
        }
    }
}
