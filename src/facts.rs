//! The host facts conditions and templates read as `facts`. See
//! [host facts](../docs/environment.md#host-facts).

mod c_library;

use std::collections::BTreeMap;
use std::env::consts::{ARCH, FAMILY, OS};
use std::path::Path;

use c_library::CLibrary;

/// Capture the host facts, keyed by the names `facts` reads them by: the OS, architecture,
/// family, and hostname from the platform, untruncated at a dot, and on Linux the C library
/// found under `/`. Every key is present; a fact that is unknown is empty.
pub(crate) fn capture() -> BTreeMap<String, String> {
    let c_library = if cfg!(target_os = "linux") {
        c_library::probe(Path::new("/"), ARCH)
    } else {
        CLibrary::Unknown
    };
    BTreeMap::from([
        ("os".to_owned(), OS.to_owned()),
        ("arch".to_owned(), ARCH.to_owned()),
        ("family".to_owned(), FAMILY.to_owned()),
        (
            "hostname".to_owned(),
            gethostname::gethostname().to_string_lossy().into_owned(),
        ),
        ("libc".to_owned(), c_library.name().to_owned()),
        ("glibc".to_owned(), c_library.glibc_version().to_owned()),
    ])
}
