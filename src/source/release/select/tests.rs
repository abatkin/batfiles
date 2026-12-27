use super::*;

fn host(os: &str, arch: &str, libc: &str, glibc: &str) -> Host {
    Host::from_facts(&BTreeMap::from([
        ("os".to_owned(), os.to_owned()),
        ("arch".to_owned(), arch.to_owned()),
        ("libc".to_owned(), libc.to_owned()),
        ("glibc".to_owned(), glibc.to_owned()),
    ]))
}

fn auto() -> LibcChoice {
    LibcChoice {
        libc: Libc::Auto,
        glibc_min: None,
    }
}

/// The name `select` chooses among `names`, or its error.
fn chosen<'a>(
    names: &[&'a str],
    host: &Host,
    consumes: Consumes,
    choice: &LibcChoice,
) -> Result<&'a str, SelectError> {
    select(names, host, consumes, choice).map(|index| names[index])
}

/// One of fzf's releases.
const FZF: &[&str] = &[
    "fzf-0.65.2-darwin_amd64.tar.gz",
    "fzf-0.65.2-darwin_arm64.tar.gz",
    "fzf-0.65.2-linux_amd64.tar.gz",
    "fzf-0.65.2-linux_arm64.tar.gz",
    "fzf-0.65.2-linux_armv6.tar.gz",
    "fzf-0.65.2-linux_armv7.tar.gz",
    "fzf-0.65.2-windows_amd64.zip",
    "fzf-0.65.2-windows_arm64.zip",
    "fzf_0.65.2_checksums.txt",
];

/// One of ripgrep's releases.
const RIPGREP: &[&str] = &[
    "ripgrep-14.1.1-aarch64-apple-darwin.tar.gz",
    "ripgrep-14.1.1-aarch64-apple-darwin.tar.gz.sha256",
    "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz",
    "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz.sha256",
    "ripgrep-14.1.1-x86_64-apple-darwin.tar.gz",
    "ripgrep-14.1.1-x86_64-pc-windows-gnu.zip",
    "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip",
    "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz",
    "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz.sha256",
    "ripgrep_14.1.1-1_amd64.deb",
    "ripgrep-14.1.1.tar.gz",
];

#[test]
fn an_archive_is_chosen_by_os_and_architecture() {
    for (facts, expected) in [
        (
            host("linux", "x86_64", "gnu", "2.39"),
            "fzf-0.65.2-linux_amd64.tar.gz",
        ),
        (
            host("linux", "aarch64", "musl", ""),
            "fzf-0.65.2-linux_arm64.tar.gz",
        ),
        (
            host("macos", "aarch64", "", ""),
            "fzf-0.65.2-darwin_arm64.tar.gz",
        ),
        (
            host("windows", "x86_64", "", ""),
            "fzf-0.65.2-windows_amd64.zip",
        ),
    ] {
        assert_eq!(
            chosen(FZF, &facts, Consumes::Archive, &auto()),
            Ok(expected),
            "{facts}"
        );
    }
}

#[test]
fn builds_that_fit_equally_are_refused_and_listed() {
    let error = chosen(
        FZF,
        &host("linux", "arm", "gnu", "2.39"),
        Consumes::Archive,
        &auto(),
    )
    .expect_err("armv6 and armv7 both fit");
    assert_eq!(
        error.to_string(),
        "`fzf-0.65.2-linux_armv6.tar.gz`, `fzf-0.65.2-linux_armv7.tar.gz` fit linux arm with \
         glibc 2.39 equally well"
    );
}

#[test]
fn nothing_fitting_lists_every_asset() {
    let error = chosen(
        FZF,
        &host("freebsd", "x86_64", "", ""),
        Consumes::Archive,
        &auto(),
    )
    .expect_err("no FreeBSD build");
    let message = error.to_string();
    assert!(
        message.starts_with("no asset fits freebsd x86_64 as an archive; its assets are"),
        "{message}"
    );
    assert!(message.contains("`fzf_0.65.2_checksums.txt`"), "{message}");
}

#[test]
fn a_platformless_asset_fits_only_when_no_asset_names_a_platform() {
    // ripgrep's source tarball names no platform; it is never taken for FreeBSD's build.
    assert!(matches!(
        chosen(
            RIPGREP,
            &host("freebsd", "x86_64", "", ""),
            Consumes::Archive,
            &auto()
        ),
        Err(SelectError::NoneFits { .. })
    ));
    let plain = ["vim-plugin.tar.gz", "vim-plugin.zip", "notes.txt"];
    assert_eq!(
        chosen(
            &plain,
            &host("linux", "x86_64", "gnu", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("vim-plugin.tar.gz"),
        "the preferred format breaks the tie"
    );
}

#[test]
fn windows_prefers_its_native_build_and_a_zip() {
    assert_eq!(
        chosen(
            RIPGREP,
            &host("windows", "x86_64", "", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("ripgrep-14.1.1-x86_64-pc-windows-msvc.zip")
    );
    let both = ["t-windows-x64.tar.gz", "t-windows-x64.zip"];
    assert_eq!(
        chosen(
            &both,
            &host("windows", "x86_64", "", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("t-windows-x64.zip")
    );
    assert_eq!(
        chosen(
            &both,
            &host("linux", "x86_64", "", ""),
            Consumes::Archive,
            &auto()
        )
        .map_err(|error| error.to_string()),
        Err(
            "no asset fits linux x86_64 with an unknown C library as an archive; its assets \
             are `t-windows-x64.tar.gz`, `t-windows-x64.zip`"
                .to_owned()
        )
    );
}

#[test]
fn a_gnu_host_falls_back_to_a_sole_musl_build() {
    assert_eq!(
        chosen(
            RIPGREP,
            &host("linux", "x86_64", "gnu", "2.39"),
            Consumes::Archive,
            &auto()
        ),
        Ok("ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz")
    );
    assert_eq!(
        chosen(
            RIPGREP,
            &host("linux", "aarch64", "gnu", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz"),
        "a GNU build is assumed to run when the host's version is unknown"
    );
}

/// A release with a GNU and a musl build for Linux.
const BOTH: &[&str] = &[
    "tool-x86_64-unknown-linux-gnu.tar.gz",
    "tool-x86_64-unknown-linux-musl.tar.gz",
    "tool-aarch64-apple-darwin.tar.gz",
];

#[test]
fn auto_prefers_the_host_c_library() {
    for (libc, expected) in [
        ("gnu", "tool-x86_64-unknown-linux-gnu.tar.gz"),
        ("musl", "tool-x86_64-unknown-linux-musl.tar.gz"),
    ] {
        assert_eq!(
            chosen(
                BOTH,
                &host("linux", "x86_64", libc, ""),
                Consumes::Archive,
                &auto()
            ),
            Ok(expected),
            "{libc}"
        );
    }
    let error = chosen(
        BOTH,
        &host("linux", "x86_64", "", ""),
        Consumes::Archive,
        &auto(),
    )
    .expect_err("an unknown C library cannot choose");
    assert!(matches!(error, SelectError::Tied { ref tied, .. } if tied.len() == 2));
}

#[test]
fn a_musl_host_never_takes_a_gnu_build() {
    let gnu_only = [
        "tool-x86_64-unknown-linux-gnu.tar.gz",
        "tool-aarch64-apple-darwin.tar.gz",
    ];
    let error = chosen(
        &gnu_only,
        &host("linux", "x86_64", "musl", ""),
        Consumes::Archive,
        &auto(),
    )
    .expect_err("no musl build");
    assert_eq!(
        error.to_string(),
        "no musl build fits linux x86_64 with musl; the assets that fit otherwise are \
         `tool-x86_64-unknown-linux-gnu.tar.gz`"
    );
}

#[test]
fn an_explicit_family_is_required() {
    let musl = LibcChoice {
        libc: Libc::Musl,
        glibc_min: None,
    };
    assert_eq!(
        chosen(
            BOTH,
            &host("linux", "x86_64", "gnu", "2.39"),
            Consumes::Archive,
            &musl
        ),
        Ok("tool-x86_64-unknown-linux-musl.tar.gz")
    );
    let gnu = LibcChoice {
        libc: Libc::Gnu,
        glibc_min: None,
    };
    let error = chosen(
        RIPGREP,
        &host("linux", "x86_64", "gnu", "2.39"),
        Consumes::Archive,
        &gnu,
    )
    .expect_err("ripgrep has no GNU build for x86_64");
    assert!(
        matches!(error, SelectError::NoLibc { family: "GNU", ref fitting, .. }
            if fitting == &["ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz"]),
        "{error}"
    );
}

#[test]
fn a_gnu_build_needing_a_newer_glibc_gives_way_to_musl() {
    let declared = LibcChoice {
        libc: Libc::Auto,
        glibc_min: Version::parse("2.31"),
    };
    let old = host("linux", "x86_64", "gnu", "2.28");
    assert_eq!(
        chosen(BOTH, &old, Consumes::Archive, &declared),
        Ok("tool-x86_64-unknown-linux-musl.tar.gz")
    );
    assert_eq!(
        chosen(
            BOTH,
            &host("linux", "x86_64", "gnu", "2.31"),
            Consumes::Archive,
            &declared
        ),
        Ok("tool-x86_64-unknown-linux-gnu.tar.gz")
    );

    // The name's minimum counts too, and the higher of the two wins.
    let named = [
        "tool-linux-x86_64-glibc2.32.tar.gz",
        "tool-linux-x86_64-musl.tar.gz",
    ];
    let lower = LibcChoice {
        libc: Libc::Auto,
        glibc_min: Version::parse("2.17"),
    };
    assert_eq!(
        chosen(
            &named,
            &host("linux", "x86_64", "gnu", "2.31"),
            Consumes::Archive,
            &lower
        ),
        Ok("tool-linux-x86_64-musl.tar.gz")
    );
    assert_eq!(
        chosen(
            &named,
            &host("linux", "x86_64", "gnu", "2.39.9000"),
            Consumes::Archive,
            &lower
        ),
        Ok("tool-linux-x86_64-glibc2.32.tar.gz")
    );

    let gnu_only = ["tool-x86_64-unknown-linux-gnu.tar.gz"];
    let error = chosen(&gnu_only, &old, Consumes::Archive, &declared)
        .expect_err("the only build needs a newer glibc");
    assert!(
        error
            .to_string()
            .starts_with("no suitable build fits linux x86_64 with glibc 2.28"),
        "{error}"
    );
}

#[test]
fn a_name_states_its_minimum_glibc_in_several_spellings() {
    for (name, expected) in [
        ("tool-glibc2.17-x86_64", Some("2.17")),
        ("tool-glibc-2.28-x86_64", Some("2.28")),
        ("tool_glibc_2_31_x86_64", Some("2.31")),
        ("tool-manylinux_2_28_x86_64", Some("2.28")),
        ("tool-manylinux2014_x86_64", Some("2.17")),
        ("tool-glibc-x86_64", None),
        ("tool-linux-gnu", None),
    ] {
        assert_eq!(glibc_min(name), expected.and_then(Version::parse), "{name}");
    }
}

#[test]
fn a_file_remote_takes_a_bare_binary_and_decompress_a_compressed_one() {
    let release = [
        "tool-linux-amd64",
        "tool-linux-amd64.gz",
        "tool-linux-amd64.tar.gz",
        "tool-linux-amd64.sha256",
        "tool-linux-amd64.sig",
        "tool-windows-amd64.exe",
        "tool-linux-amd64-debug",
        "SHA256SUMS",
    ];
    let linux = host("linux", "x86_64", "gnu", "2.39");
    assert_eq!(
        chosen(&release, &linux, Consumes::File, &auto()),
        Ok("tool-linux-amd64")
    );
    assert_eq!(
        chosen(&release, &linux, Consumes::Compressed, &auto()),
        Ok("tool-linux-amd64.gz")
    );
    assert_eq!(
        chosen(
            &release,
            &host("windows", "x86_64", "", ""),
            Consumes::File,
            &auto()
        ),
        Ok("tool-windows-amd64.exe")
    );
}

#[test]
fn a_universal_macos_build_gives_way_to_one_for_the_architecture() {
    let release = ["t-macos-universal.tar.gz", "t-macos-arm64.tar.gz"];
    let mac = |arch| host("macos", arch, "", "");
    assert_eq!(
        chosen(&release, &mac("aarch64"), Consumes::Archive, &auto()),
        Ok("t-macos-arm64.tar.gz")
    );
    assert_eq!(
        chosen(&release, &mac("x86_64"), Consumes::Archive, &auto()),
        Ok("t-macos-universal.tar.gz")
    );
}

#[test]
fn variants_are_left_out() {
    let release = [
        "tool-linux-x64-baseline.tar.gz",
        "tool-linux-x64.tar.gz",
        "tool-linux-x64-debug.tar.gz",
        "tool-src.tar.gz",
    ];
    assert_eq!(
        chosen(
            &release,
            &host("linux", "x86_64", "gnu", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("tool-linux-x64.tar.gz")
    );
}

#[test]
fn a_compressed_file_must_hold_a_file_a_file_remote_installs() {
    let linux = host("linux", "x86_64", "gnu", "2.39");
    let both = ["tool-linux-x64.gz", "tool-linux-x64.sha256.gz"];
    assert_eq!(
        chosen(&both, &linux, Consumes::Compressed, &auto()),
        Ok("tool-linux-x64.gz")
    );
    let checksum_only = ["tool-linux-x64.sha256.gz", "tool-linux-x64.tar.gz"];
    assert!(
        matches!(
            chosen(&checksum_only, &linux, Consumes::Compressed, &auto()),
            Err(SelectError::NoneFits { .. })
        ),
        "a compressed checksum is never the payload"
    );
    let windows = host("windows", "x86_64", "", "");
    let exe = ["tool-windows-x64.exe.gz", "tool-windows-x64.zip"];
    assert_eq!(
        chosen(&exe, &windows, Consumes::Compressed, &auto()),
        Ok("tool-windows-x64.exe.gz")
    );
    assert!(chosen(&exe, &linux, Consumes::Compressed, &auto()).is_err());
}

#[test]
fn an_android_build_is_not_a_linux_build() {
    let release = [
        "tool-aarch64-linux-android.tar.gz",
        "tool-armv7-linux-androideabi.tar.gz",
        "tool-linux.tar.gz",
    ];
    assert_eq!(
        chosen(
            &release,
            &host("linux", "aarch64", "gnu", "2.39"),
            Consumes::Archive,
            &auto()
        ),
        Ok("tool-linux.tar.gz")
    );
    assert_eq!(
        chosen(
            &release,
            &host("android", "aarch64", "", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("tool-aarch64-linux-android.tar.gz")
    );
    assert_eq!(
        chosen(
            &release,
            &host("android", "arm", "", ""),
            Consumes::Archive,
            &auto()
        ),
        Ok("tool-armv7-linux-androideabi.tar.gz")
    );
}

#[test]
fn powerpc_builds_are_chosen_by_the_host_byte_order() {
    let release = [
        "tool-linux-ppc64le.tar.gz",
        "tool-linux-ppc64.tar.gz",
        "tool-linux-powerpc.tar.gz",
    ];
    assert_eq!(
        chosen(
            &release,
            &host("linux", "powerpc", "gnu", "2.39"),
            Consumes::Archive,
            &auto()
        ),
        Ok("tool-linux-powerpc.tar.gz")
    );
    let powerpc = |little_endian| Host {
        little_endian,
        ..host("linux", "powerpc64", "gnu", "2.39")
    };
    assert_eq!(
        chosen(&release, &powerpc(true), Consumes::Archive, &auto()),
        Ok("tool-linux-ppc64le.tar.gz")
    );
    assert_eq!(
        chosen(&release, &powerpc(false), Consumes::Archive, &auto()),
        Ok("tool-linux-ppc64.tar.gz")
    );
    let error = chosen(
        &["tool-linux-ppc64.tar.gz"],
        &powerpc(true),
        Consumes::Archive,
        &auto(),
    )
    .expect_err("a little-endian host cannot run a big-endian build");
    assert!(
        error
            .to_string()
            .starts_with("no asset fits linux powerpc64le with glibc 2.39"),
        "{error}"
    );
}

#[test]
fn recognized_foreign_file_builds_never_stand_in_for_a_missing_build() {
    let linux = host("linux", "x86_64", "gnu", "2.41");
    let pick = |names: &[&'static str]| chosen(names, &linux, Consumes::File, &auto());
    for foreign in [
        "jq-linux-mips",
        "jq-linux-mipsel",
        "jq-linux-mips64",
        "jq-linux-mips64el",
        "jq-linux-mipsr6",
        "jq-linux-mipsr6el",
        "jq-linux-mips64r6",
        "jq-linux-mips64r6el",
        "tool_linux_mipsle",
        "tool_linux_mips64le",
        "tool_Linux_mipsle_softfloat",
        "tool-mipsisa32r6-unknown-linux-gnu",
        "tool-mipsisa32r6el-unknown-linux-gnu",
        "tool-mipsisa64r6-unknown-linux-gnuabi64",
        "tool-mipsisa64r6el-unknown-linux-gnuabi64",
        "jq-linux-powerpc",
        "jq-linux-ppc",
        "jq-linux-s390x",
    ] {
        let arm = "jq-linux-arm64";
        let error = pick(&[arm, foreign]).expect_err(foreign).to_string();
        assert!(
            error.starts_with("no asset fits") && error.contains(arm) && error.contains(foreign),
            "{error}"
        );
        let native = "jq-linux-amd64";
        let mut names = [native, arm, foreign];
        for _ in 0..names.len() {
            assert_eq!(pick(&names), Ok(native));
            names.rotate_left(1);
        }
    }
    let generic = "mipstool-1.8.2";
    assert_eq!(pick(&[generic]), Ok(generic));
    assert!(pick(&[generic, "tool-MIPS64"]).is_err());
    let tied = ["tool-linux-amd64", "tool-linux-x86_64"];
    let error = pick(&tied).unwrap_err().to_string();
    assert!(
        error.contains("equally well") && tied.iter().all(|name| error.contains(name)),
        "{error}"
    );
    let musl = "tool-linux-amd64-musl";
    assert_eq!(pick(&["tool-linux-x86_64-glibc2.99", musl]), Ok(musl));
}

#[test]
fn mips_names_do_not_establish_native_compatibility() {
    for arch in ["mips", "mips64"] {
        let linux = host("linux", arch, "gnu", "2.41");
        let name = format!("jq-linux-{arch}");
        assert!(chosen(&[&name], &linux, Consumes::File, &auto()).is_err());
    }
}
