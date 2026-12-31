//! Generated manifests, written as they are read and after a random change to the text.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::manifest::tests::generated::{PIECES, Random, SEEDS, for_each_seed, manifest};

#[test]
fn a_generated_manifest_is_written_as_what_it_says() {
    for_each_seed(|seed| {
        let (writer, _) = manifest(seed);
        rewritten(&writer.text, [1, 40, 120][seed as usize % 3]);
    });
}

/// A manifest with something wrong in it can be written if it can be read.
#[test]
fn a_changed_manifest_that_can_be_read_can_be_written() {
    let written = AtomicU64::new(0);
    for_each_seed(|seed| {
        let (writer, _) = manifest(seed);
        let text = write(&read(&writer.text), 100);
        let mut random = Random(seed);
        for original in [&writer.text, &text] {
            for _ in 0..5 {
                let changed = changed(&mut random, original);
                if Document::from_manifest(&changed).is_ok() {
                    rewritten(&changed, 40);
                    written.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    });
    let written = written.into_inner();
    assert!(written > SEEDS, "only {written} could be read");
}

/// `text` with a word or a piece of one replaced, repeated, or removed.
fn changed(random: &mut Random, text: &str) -> String {
    let mut words: Vec<&str> = text
        .split_inclusive([' ', '\n', '=', '.', ',', '"'])
        .collect();
    for _ in 0..random.below(3) + 1 {
        let at = random.below(words.len().max(1));
        let other = random.below(words.len().max(1));
        match random.below(4) {
            _ if words.is_empty() => {}
            0 => words[at] = words[other],
            1 => words[at] = random.pick(PIECES),
            2 => words.insert(at, words[other]),
            _ => {
                words.remove(at);
            }
        }
    }
    words.concat()
}
