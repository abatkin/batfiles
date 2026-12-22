//! CLI tests for `fetch-file` with `decompress`: a compressed download installed as the file it
//! holds, verified as it was downloaded, and refused where it holds no such file.

use std::fs;

use crate::support::*;

/// The program a release publishes compressed.
const TOOL: &str = "#!/bin/sh\necho tool\n";

/// A tree whose manifest fetches `/tool.gz` into `~/bin/tool`, decompressing it, with `extra`
/// fields added.
fn decompressing(server: &Server, extra: &str) -> Tree {
    let tree = Tree::new();
    tree.write_manifest(&format!(
        r#"[[actions]]
type = "fetch-file"
source = "{}/tool.gz"
dest = "~/bin/tool"
decompress = true
{extra}"#,
        server.address()
    ));
    tree
}

/// A server answering `/tool.gz` with exactly these bytes.
fn serving(body: Vec<u8>) -> Server {
    Server::new(&[("/tool.gz", Reply::Bytes(body))])
}

/// Run `sync` expecting failure, and return what it said; nothing may be installed.
fn refused(tree: &Tree) -> String {
    let assertion = tree.batfiles().arg("sync").assert().failure();
    assert!(!tree.home("bin/tool").exists());
    stderr_of(&assertion)
}

#[test]
fn a_gzip_bzip2_xz_or_zstd_download_is_installed_as_the_file_it_holds() {
    for stream in Stream::ALL {
        let server = serving(stream.compress(TOOL.as_bytes()));
        let tree = decompressing(&server, "");

        tree.batfiles().arg("sync").assert().success();

        assert_eq!(
            fs::read_to_string(tree.home("bin/tool"))
                .unwrap_or_else(|error| panic!("the {stream:?} file: {error}")),
            TOOL
        );
    }
}

#[test]
#[cfg(unix)]
fn a_decompressed_file_declared_executable_arrives_executable() {
    use std::os::unix::fs::PermissionsExt;

    let server = serving(gzipped(TOOL.as_bytes()));
    let tree = decompressing(&server, "executable = true\n");

    tree.batfiles().arg("sync").assert().success();

    let mode = fs::metadata(tree.home("bin/tool"))
        .expect("the decompressed file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
}

/// `sha256` is the digest a release publishes beside the compressed file it publishes.
#[test]
fn the_digest_is_of_the_download_rather_than_of_what_it_decompresses_to() {
    let body = gzipped(TOOL.as_bytes());

    let server = serving(body.clone());
    let tree = decompressing(&server, &format!("sha256 = \"{}\"\n", sha256(&body)));
    tree.batfiles().arg("sync").assert().success();
    assert_eq!(
        fs::read_to_string(tree.home("bin/tool")).expect("the decompressed file"),
        TOOL
    );

    let server = serving(body);
    let tree = decompressing(
        &server,
        &format!("sha256 = \"{}\"\n", sha256(TOOL.as_bytes())),
    );
    let said = refused(&tree);
    assert!(
        said.contains("does not match the declared sha256"),
        "{said}"
    );
}

#[test]
fn a_download_that_is_not_compressed_is_refused() {
    let server = serving(TOOL.as_bytes().to_vec());
    let tree = decompressing(&server, "");

    let said = refused(&tree);

    assert!(
        said.contains(&format!(
            "the file from {}/tool.gz is not compressed, and `decompress` reads a file \
             compressed with gzip, bzip2, xz, or zstd",
            server.address()
        )),
        "{said}"
    );
}

#[test]
fn a_compressed_tar_is_refused_for_fetch_archive_to_unpack() {
    for (stream, saw) in [
        (Stream::Gzip, "a gzip-compressed tar archive"),
        (Stream::Xz, "an xz-compressed tar archive"),
        (Stream::Zstd, "a zstd-compressed tar archive"),
    ] {
        let members = &[Member::File("bin/tool", 0o755, TOOL)];
        let server = serving(compressed_tarball(members, stream));
        let tree = decompressing(&server, "");

        let said = refused(&tree);

        assert!(
            said.contains(&format!("is {saw}, which `fetch-archive` unpacks")),
            "{said}"
        );
    }
}

/// One complete zstd frame holding `content` in a single raw block, with no checksum, its
/// header declaring `declared` as the content size.
fn zstd_frame_declaring(content: &[u8], declared: usize) -> Vec<u8> {
    // Magic; a descriptor with a four-byte content size and a window descriptor; the smallest
    // window.
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0x80, 0x00];
    frame.extend(u32::try_from(declared).expect("a small size").to_le_bytes());
    // A raw block, flagged last.
    let block = u32::try_from(content.len()).expect("a small block") << 3 | 1;
    frame.extend(&block.to_le_bytes()[..3]);
    frame.extend(content);
    frame
}

#[test]
fn a_zstd_frame_holding_other_than_its_declared_size_is_refused() {
    let server = serving(zstd_frame_declaring(TOOL.as_bytes(), TOOL.len()));
    let tree = decompressing(&server, "");
    tree.batfiles().arg("sync").assert().success();
    assert_eq!(
        fs::read_to_string(tree.home("bin/tool")).expect("the decompressed file"),
        TOOL
    );

    for declared in [TOOL.len() + 1, TOOL.len() - 1] {
        let server = serving(zstd_frame_declaring(TOOL.as_bytes(), declared));
        let tree = decompressing(&server, "");

        let said = refused(&tree);

        assert!(
            said.contains(
                "could not be decompressed: a zstd frame does not hold the content size its \
                 header declares"
            ),
            "{said}"
        );
    }
}

#[test]
fn a_compressed_stream_cut_short_cannot_be_decompressed() {
    for stream in Stream::ALL {
        let mut body = stream.compress(TOOL.repeat(64).as_bytes());
        body.truncate(body.len() / 2);
        let server = serving(body);
        let tree = decompressing(&server, "");

        let said = refused(&tree);

        assert!(
            said.contains("could not be decompressed"),
            "{stream:?}: {said}"
        );
    }
}

#[test]
fn without_decompress_a_compressed_download_is_installed_as_it_arrived() {
    let body = gzipped(TOOL.as_bytes());
    let server = serving(body.clone());
    let tree = Tree::new();
    tree.write_manifest(&format!(
        "[[actions]]\ntype = \"fetch-file\"\nsource = \"{}/tool.gz\"\ndest = \"~/tool.gz\"\n",
        server.address()
    ));

    tree.batfiles().arg("sync").assert().success();

    assert_eq!(fs::read(tree.home("tool.gz")).expect("the download"), body);
}
