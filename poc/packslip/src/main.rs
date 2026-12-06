//! Packslip PoC for batfiles issue #41.
//!
//! Usage: packslip-poc OWNER/REPO [TAG] [OUTDIR]
//!
//! 1. Download `packslip.sigstore.json` from the release (TAG, or latest).
//! 2. Verify it with `verify_forge` against `github.com/OWNER/REPO`, using
//!    the trust root built into the crate. No artifact is passed yet.
//! 3. Check the verified version against the tag.
//! 4. Select this host's artifact from the *verified* statement, limited to
//!    the formats batfiles 0.3.0 can unpack.
//! 5. Hand (url, sha256) to a batfiles-shaped transfer: download and compare
//!    the bytes' SHA-256 with the signed digest, as `sha256 = ...` does.
//! 6. Cross-check by passing the downloaded file back to `verify_forge`.
//!
//! Prints what batfiles would need to remember (signer, pin) as JSON.

use std::error::Error;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use packslip::forge::{Continuity, Expected};
use packslip::{Host, Options};
use sha2::{Digest, Sha256};

/// What batfiles 0.3.0's archive and file paths can take, best first.
const FORMATS: &[&str] = &[
    "tar.zst", "tar.xz", "tar.gz", "tgz", "tar.bz2", "tar", "zip", "zst", "xz", "gz", "bz2", "raw",
];

fn host() -> Host<'static> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86" => "i686",
        other => other,
    };
    let libc = if os == "linux" {
        Some(if cfg!(target_env = "musl") {
            "musl"
        } else {
            "gnu"
        })
    } else {
        None
    };
    Host { os, arch, libc }
}

fn get(url: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    use ureq::tls::{RootCerts, TlsConfig};
    // As batfiles' own transfer does: the platform's roots.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut body = Vec::new();
    agent
        .get(url)
        .call()?
        .into_body()
        .into_reader()
        .take(512 * 1024 * 1024)
        .read_to_end(&mut body)?;
    Ok(body)
}

/// `survey OWNER/REPO[@TAG][#BUNDLE] ...`: verify each bundle and report the
/// artifact each batfiles release host would select. Downloads no artifact.
fn survey(entries: &[String]) -> Result<(), Box<dyn Error>> {
    let root = packslip::sigstore::trusted_root(None)?;
    let options = Options {
        require_log: true,
        trusted_root: &root,
    };
    let hosts = [
        Host {
            os: "linux",
            arch: "x86_64",
            libc: Some("gnu"),
        },
        Host {
            os: "linux",
            arch: "x86_64",
            libc: Some("musl"),
        },
        Host {
            os: "linux",
            arch: "aarch64",
            libc: Some("gnu"),
        },
        Host {
            os: "darwin",
            arch: "aarch64",
            libc: None,
        },
        Host {
            os: "darwin",
            arch: "x86_64",
            libc: None,
        },
        Host {
            os: "windows",
            arch: "x86_64",
            libc: None,
        },
    ];
    for entry in entries {
        let (entry, subpath) = entry
            .split_once('!')
            .map_or((entry.as_str(), None), |(e, s)| (e, Some(s)));
        let (entry, bundle_name) = entry
            .split_once('#')
            .unwrap_or((entry, "packslip.sigstore.json"));
        let (repo, tag) = entry
            .split_once('@')
            .map_or((entry, None), |(r, t)| (r, Some(t)));
        let project = match subpath {
            Some(s) => format!("github.com/{repo}/{s}"),
            None => format!("github.com/{repo}"),
        };
        let url = match tag {
            Some(tag) => format!("https://github.com/{repo}/releases/download/{tag}/{bundle_name}"),
            None => format!("https://github.com/{repo}/releases/latest/download/{bundle_name}"),
        };
        let bundle = match get(&url).map(String::from_utf8) {
            Ok(Ok(b)) => b,
            Ok(Err(e)) => {
                println!("{repo}\tFETCH\t{e}");
                continue;
            }
            Err(e) => {
                println!("{repo}\tFETCH\t{e}");
                continue;
            }
        };
        let accepted = match packslip::verify_forge(&bundle, &Expected::new(&project), options, &[])
        {
            Ok(a) => a,
            Err(e) => {
                let claimed = packslip::peek_unverified(&bundle)
                    .map(|c| c.project)
                    .unwrap_or_default();
                println!("{repo}\tREFUSED\t{e} (claims {claimed})");
                continue;
            }
        };
        let v = &accepted.verified;
        let artifacts: Vec<_> = v.artifacts.iter().map(|a| a.artifact.clone()).collect();
        let all_formats: std::collections::BTreeSet<_> =
            artifacts.iter().filter_map(|a| a.format.clone()).collect();
        let mut picks = Vec::new();
        for host in &hosts {
            let label = format!(
                "{}-{}{}",
                host.os,
                host.arch,
                host.libc.map(|l| format!("-{l}")).unwrap_or_default()
            );
            let ours = packslip::select_artifact(&artifacts, host, None, FORMATS);
            let any = packslip::select_artifact(&artifacts, host, None, ALL_FORMATS);
            picks.push(match (ours, any) {
                (Ok(a), _) => format!("{label}={}", a.format.as_deref().unwrap_or("?")),
                (Err(_), Ok(a)) => format!(
                    "{label}=UNSUPPORTED({})",
                    a.format.as_deref().unwrap_or("?")
                ),
                (Err(e), Err(_)) => format!("{label}=NONE({e})"),
            });
        }
        let url_kind = if artifacts.iter().all(|a| {
            a.url.as_deref().is_some_and(|u| {
                u.starts_with(&format!("https://github.com/{repo}/releases/download/"))
            })
        }) {
            "gh-urls"
        } else if artifacts.iter().all(|a| a.url.is_some()) {
            "other-urls"
        } else {
            "no-urls"
        };
        println!(
            "{repo}\tOK\t{} {:?} pin_workflow={} logged={} {url_kind} formats={:?}\t{}",
            v.version,
            v.attested_by,
            accepted.check.pins_workflow(),
            v.logged_at.is_some(),
            all_formats,
            picks.join(" ")
        );
    }
    Ok(())
}

const ALL_FORMATS: &[&str] = &[
    "tar.gz", "tgz", "tar.bz2", "tar", "zip", "gz", "bz2", "raw", "tar.xz", "tar.zst", "xz", "zst",
    "7z",
];

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("local") {
        // local BUNDLE_PATH PROJECT [FILE...]: verify a bundle on disk.
        let bundle = std::fs::read_to_string(&args[1])?;
        let root = packslip::sigstore::trusted_root(None)?;
        let options = Options {
            require_log: true,
            trusted_root: &root,
        };
        let files: Vec<&Path> = args[3..].iter().map(Path::new).collect();
        return match packslip::verify_forge(&bundle, &Expected::new(&args[2]), options, &files) {
            Ok(a) => {
                println!("accepted {} {}", a.verified.project, a.verified.version);
                Ok(())
            }
            Err(e) => {
                println!("refused: {e}");
                Ok(())
            }
        };
    }
    if args.first().map(String::as_str) == Some("survey") {
        return survey(&args[1..]);
    }
    let repo = args
        .first()
        .ok_or("usage: packslip-poc OWNER/REPO [TAG] [OUTDIR]")?;
    let tag = args.get(1).filter(|t| !t.is_empty() && *t != "latest");
    let outdir = PathBuf::from(args.get(2).map_or("out", String::as_str));
    let project = format!("github.com/{repo}");

    let bundle_url = match tag {
        Some(tag) => {
            format!("https://github.com/{repo}/releases/download/{tag}/packslip.sigstore.json")
        }
        None => {
            format!("https://github.com/{repo}/releases/latest/download/packslip.sigstore.json")
        }
    };
    eprintln!("bundle: {bundle_url}");
    let bundle = String::from_utf8(get(&bundle_url)?)?;

    let started = Instant::now();
    let root = packslip::sigstore::trusted_root(None)?;
    let options = Options {
        require_log: true,
        trusted_root: &root,
    };
    let expected = Expected::new(&project);
    let accepted = packslip::verify_forge(&bundle, &expected, options, &[])?;
    eprintln!("verified bundle in {:?}", started.elapsed());

    let verified = &accepted.verified;
    if let Some(tag) = tag {
        let named = packslip::tag_version(tag, &project).ok_or("the tag names no version")?;
        if named != verified.version {
            return Err(format!("tag {tag} names {named}, bundle is {}", verified.version).into());
        }
    }
    if let Continuity::Renamed { signed, .. } = &accepted.check.continuity {
        eprintln!("note: signed as {signed}");
    }

    let artifacts: Vec<_> = verified
        .artifacts
        .iter()
        .map(|a| a.artifact.clone())
        .collect();
    let host = host();
    let chosen = packslip::select_artifact(&artifacts, &host, None, FORMATS)?;
    let signed_sha256 = &verified
        .artifacts
        .iter()
        .find(|a| a.artifact.name == chosen.name)
        .expect("selected from this list")
        .sha256;
    let url = chosen.url.clone().unwrap_or_else(|| {
        format!(
            "https://github.com/{repo}/releases/download/{}/{}",
            tag.map_or("", String::as_str),
            chosen.name
        )
    });
    eprintln!(
        "host {host:?} -> {} ({:?}) {url}",
        chosen.name, chosen.format
    );

    // The batfiles boundary: a URL and a sha256, as a remote with `sha256` has.
    let bytes = get(&url)?;
    let actual = hex(&Sha256::digest(&bytes));
    if &actual != signed_sha256 || bytes.len() as u64 != chosen.size {
        return Err(format!("{}: sha256 {actual}, signed {signed_sha256}", chosen.name).into());
    }
    eprintln!("bytes match the signed digest {signed_sha256}");

    // Cross-check through the crate's own by-name file check.
    std::fs::create_dir_all(&outdir)?;
    let path: PathBuf = outdir.join(&chosen.name);
    std::fs::write(&path, &bytes)?;
    packslip::verify_forge(&bundle, &expected, options, &[Path::new(&path)])?;
    eprintln!("verify_forge accepted {}", path.display());

    let remember = serde_json::json!({
        "project": verified.project,
        "version": verified.version,
        "logged_at": verified.logged_at,
        "attested_by": format!("{:?}", verified.attested_by),
        "signer": verified.key_id,
        "pins_workflow": accepted.check.pins_workflow(),
        "pin": accepted.check.pin.as_ref().map(|p| serde_json::json!({
            "project": p.project, "repository_id": p.repository_id,
        })),
        "artifact": { "name": chosen.name, "format": chosen.format, "bin": chosen.bin.iter().map(|b| format!("{b:?}")).collect::<Vec<_>>(), "url": url, "sha256": signed_sha256 },
        "formats_published": verified.artifacts.iter().filter_map(|a| a.artifact.format.clone()).collect::<std::collections::BTreeSet<_>>(),
    });
    println!("{}", serde_json::to_string_pretty(&remember)?);
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
