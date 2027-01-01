//! Every manifest of the documentation and the fixtures, read and written again. What a rewritten one
//! declares is checked beside the manifest's types.

use std::fs;
use std::path::{Path, PathBuf};

use batfiles_format::Document;

/// The language that marks a block as a whole `batfiles.conf`.
const LANGUAGE: &str = "conf";

fn read(text: &str) -> Document {
    Document::from_manifest(text).unwrap_or_else(|error| panic!("{}:\n{text}", error.message))
}

/// Every Markdown file in `dir`, at any depth.
fn pages(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("a directory of documentation") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            pages(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            found.push(path);
        }
    }
}

/// Every page that may show a manifest, with its text.
pub(crate) fn documentation() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = vec![root.join("README.md")];
    pages(&root.join("docs"), &mut found);
    let read = |page: PathBuf| {
        let text = fs::read_to_string(&page).expect("a page");
        (page, text)
    };
    found.into_iter().map(read).collect()
}

/// The text of every block of `page` that is marked as a manifest, without its indentation.
pub(crate) fn manifests(page: &str) -> Vec<String> {
    let mut manifests = Vec::new();
    let mut lines = page.lines();
    while let Some(line) = lines.next() {
        let indent = line.len() - line.trim_start().len();
        if line.trim() != format!("```{LANGUAGE}") {
            continue;
        }
        let block = lines.by_ref().take_while(|line| line.trim() != "```");
        let block = block.map(|line| line.get(indent..).unwrap_or_default());
        manifests.push(block.map(|line| format!("{line}\n")).collect());
    }
    manifests
}

fn assert_the_same_once_written(text: &str) {
    let document = read(text);
    for width in [120, 50] {
        let written = document.write(width).expect(text);
        let again = read(&written);
        assert!(again.says_the_same_as(&document), "{text}\n{written}");
        assert_eq!(again.comments(), document.comments(), "{text}\n{written}");
        assert_eq!(again.write(width).expect(&written), written, "{text}");
    }
}

#[test]
fn every_documented_manifest_says_the_same_once_written() {
    let mut checked = 0;
    for (_, page) in documentation() {
        for text in manifests(&page) {
            assert_the_same_once_written(&text);
            checked += 1;
        }
    }
    assert!(checked >= 60, "only {checked} manifests were found");
}

#[test]
fn every_fixture_manifest_says_the_same_once_written() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut checked = 0;
    for entry in fs::read_dir(fixtures).expect("the fixtures") {
        let manifest = entry.expect("a fixture").path().join("batfiles.conf");
        if manifest.is_file() {
            assert_the_same_once_written(&fs::read_to_string(manifest).expect("a manifest"));
            checked += 1;
        }
    }
    assert!(checked >= 9, "only {checked} manifests were found");
}
