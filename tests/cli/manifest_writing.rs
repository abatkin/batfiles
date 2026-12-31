//! Every manifest that the documentation shows, written in both formats. Validation and the
//! fixtures are checked beside the manifest's types.

use std::fs;
use std::path::{Path, PathBuf};

use batfiles_format::records::SECTIONS;
use batfiles_format::{Content, Document, Format, Value};

fn read(text: &str, format: Format) -> Option<Document> {
    match format {
        Format::Native => Document::from_native(text),
        Format::Toml => Document::from_toml(text),
    }
    .ok()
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

/// The text of every block of `page` that is marked as `language`, without its indentation.
fn blocks(page: &str, language: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut lines = page.lines();
    while let Some(line) = lines.next() {
        let indent = line.len() - line.trim_start().len();
        if line.trim() != format!("```{language}") {
            continue;
        }
        let block = lines.by_ref().take_while(|line| line.trim() != "```");
        let block = block.map(|line| line.get(indent..).unwrap_or_default());
        blocks.push(block.map(|line| format!("{line}\n")).collect());
    }
    blocks
}

/// Check that `text` in `format` says the same after it is written in each format, and after that
/// is written in each again.
fn assert_rewritten(text: &str, format: Format) {
    let document = read(text, format).expect(text);
    for first in [Format::Native, Format::Toml] {
        for width in [120, 50] {
            let written = document.write(first, width).expect(text);
            let once = read(&written, first).expect(&written);
            for second in [Format::Native, Format::Toml] {
                let again = once.write(second, width).expect(&written);
                let twice = read(&again, second).expect(&again);
                for read in [&once, &twice] {
                    assert!(read.says_the_same_as(&document), "{text}\n{again}");
                    assert_eq!(read.comments(), document.comments(), "{text}\n{again}");
                }
                assert_eq!(twice.write(second, width).expect(&again), again, "{text}");
            }
        }
    }
}

/// Whether `document` is a manifest, and not another file or an outline of the schema: whether it has
/// only a manifest's sections, and a type for each action.
fn is_manifest(document: &Document) -> bool {
    let sections = &document.sections.entries;
    let has_type = |action: &Value| {
        let action = action.content.as_table();
        action.is_some_and(|action| action.get("type").is_some())
    };
    !sections.is_empty()
        && sections.iter().all(|section| {
            SECTIONS.contains(&section.key.as_str())
                && (section.key != "actions"
                    || matches!(&section.value.content, Content::List(list) if list.items.iter().all(has_type)))
        })
}

#[test]
fn every_documented_manifest_says_the_same_in_either_format() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = vec![root.join("README.md")];
    pages(&root.join("docs"), &mut found);
    let mut checked = 0;
    for page in found {
        let page = fs::read_to_string(page).expect("a page");
        for (language, format) in [("toml", Format::Toml), ("text", Format::Native)] {
            for block in blocks(&page, language) {
                if read(&block, format).is_some_and(|document| is_manifest(&document)) {
                    assert_rewritten(&block, format);
                    checked += 1;
                }
            }
        }
    }
    assert!(checked >= 70, "only {checked} manifests were found");
}
