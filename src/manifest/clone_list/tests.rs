use batfiles_format::Problem;
use batfiles_format::records::ENTRY;

use super::*;

fn entries(text: &str) -> Vec<CloneListEntry> {
    parse(text).expect("the list should parse")
}

fn fault(text: &str) -> CloneListErrorKind {
    parse(text).expect_err("the list should be refused").kind
}

/// Parse one repository entry and return its derived destination name.
fn name_of(repository: &str) -> String {
    let parsed = entries(repository);
    parsed.into_iter().next().expect("one entry").dest_name
}

#[test]
fn a_name_is_the_last_component_without_its_git_suffix() {
    assert_eq!(name_of("https://github.com/mileszs/ack.vim.git"), "ack.vim");
    assert_eq!(
        name_of("https://github.com/vim-airline/vim-airline"),
        "vim-airline"
    );
    assert_eq!(name_of("https://github.com/user/repo.git/"), "repo");
    assert_eq!(name_of("/srv/git/repo"), "repo");
}

#[test]
fn a_name_ends_at_a_colon_where_that_is_the_last_separator() {
    // The `scp`-style form, which has no slash to end on.
    assert_eq!(name_of("git@github.com:repo.git"), "repo");
    assert_eq!(name_of("git@github.com:user/repo.git"), "repo");
    // A port, whose colon comes before the last slash and decides nothing.
    assert_eq!(name_of("ssh://git@host:2222/user/repo.git"), "repo");
}

#[test]
fn a_repository_whose_name_is_not_a_directory_asks_for_dest_name() {
    for repository in ["'git@host:'", "C:\\src\\repo", "https://e.example/.git"] {
        assert!(
            matches!(
                fault(repository),
                CloneListErrorKind::DerivedNameUnusable { .. }
            ),
            "`{repository}` should not name a directory"
        );
    }
}

#[test]
fn a_dest_name_replaces_the_derived_one_and_is_still_only_a_name() {
    assert_eq!(
        name_of("https://github.com/romkatv/powerlevel10k.git dest-name=p10k"),
        "p10k"
    );
    for name in ["../elsewhere", "/etc", "a/b", "..", ".", ".git", "C:x"] {
        let written = format!("https://e.example/a.git dest-name='{name}'");
        assert!(
            matches!(fault(&written), CloneListErrorKind::DestNameUnusable { .. }),
            "`{name}` should not be a destination name"
        );
    }
}

#[test]
fn an_entry_is_read_as_its_line_says() {
    let parsed = entries(
        "# plugins\n\
         https://example.com/a.git#part # note\n\
         \n\
         p10k: git@github.com:user/repo.git ref=v1\n\
           # the shell's name for it\n  \
           dest-name='my plugin'\n\
         -     https://e.example/b.git when=work\n\
         https://e.example/c.git unless=\"facts.os == 'windows'\"\n",
    );
    let said: Vec<_> = parsed
        .iter()
        .map(|entry| {
            (
                entry.line,
                entry.id.as_ref().map(ItemId::as_str),
                entry.repository.as_str(),
                entry.git_ref.as_deref(),
                entry.dest_name.as_str(),
                entry.gate().map(Gate::exclusion_reason),
            )
        })
        .collect();
    let when = "when \"work\" is false".to_owned();
    let unless = "unless \"facts.os == 'windows'\" is true".to_owned();
    assert_eq!(
        said,
        [
            (
                2,
                None,
                "https://example.com/a.git#part",
                None,
                "a.git#part",
                None
            ),
            (
                4,
                Some("p10k"),
                "git@github.com:user/repo.git",
                Some("v1"),
                "my plugin",
                None
            ),
            (7, None, "https://e.example/b.git", None, "b", Some(when)),
            (8, None, "https://e.example/c.git", None, "c", Some(unless)),
        ]
    );
}

#[test]
fn a_list_can_declare_nothing() {
    for text in ["", "\u{feff}", "\n  \n", "# a comment\n\t# indented"] {
        assert!(entries(text).is_empty(), "{text:?}");
    }
}

#[test]
fn an_entry_id_follows_the_id_rule_and_not_the_directory_one() {
    // Dots are valid in directory names but separate address segments in IDs.
    let error = fault("ack.vim: https://github.com/mileszs/ack.vim.git\n").to_string();
    assert!(error.contains("`ack.vim` is not a valid ID"), "{error}");
}

#[test]
fn an_attribute_cannot_be_empty() {
    for (attribute, name) in [
        ("ref=\"\"", "ref"),
        ("dest-name=''", "dest-name"),
        ("when=''", "when"),
        ("unless=\"\"", "unless"),
    ] {
        let fault = fault(&format!("https://e.example/a.git {attribute}\n"));
        assert!(
            matches!(&fault, CloneListErrorKind::EmptyValue { key } if *key == name),
            "{attribute}: {fault}"
        );
    }
    assert!(matches!(
        fault("- '' dest-name=a\n"),
        CloneListErrorKind::RepositoryEmpty
    ));
}

/// Each error, and where it is: in the order it is found, and of one conflict both places.
#[test]
fn a_fault_is_located_where_it_is_written() {
    for (text, message, location) in [
        (
            "\u{feff}https://e.example/a.git\r\np10k:\r\n  https://e.example/b.git\r\n  colour=blue\r\n",
            "unknown attribute `colour`: a clone-list entry takes `ref`, `dest-name`, `when`, \
             `unless`",
            "at line 4, column 3\n",
        ),
        (
            "https://e.example/a.git ref=main ref=next\n",
            "`ref` is written twice",
            "at line 1, column 34 (first at line 1, column 25)\n",
        ),
        (
            "https://e.example/a.git ref=[main]\n",
            "`ref` must be a string, not a list",
            "at line 1, column 29\n",
        ),
        (
            "https://e.example/a.git\n  ref.name=main\n",
            "`ref` must be a string, and has no parts after a dot",
            "at line 2, column 3\n",
        ),
        (
            "[actions]\n",
            "`repository` must be the URL or path of one Git repository, not a list",
            "at line 1, column 1\n",
        ),
        (
            "https://e.example/a.git\nhttps://e.example/b.git\n  when=\"work &&\"\n",
            "is not a valid condition",
            "at line 3, column 8\n",
        ),
        (
            "https://e.example/a.git when=work\n  unless=school\n",
            "writes both `when` and `unless`",
            "at line 2, column 3 (first at line 1, column 25)\n",
        ),
        (
            "a: https://e.example/a.git\n\na:\n  https://e.example/b.git\n",
            "two entries have the ID `a`",
            "at line 3, column 1 (first at line 1, column 1)\n",
        ),
        (
            "https://github.com/user/repo.git\nhttps://gitlab.example/user/repo\n",
            "two entries clone into `repo`",
            "at line 2, column 1 (first at line 1, column 1)\n",
        ),
        (
            "https://e.example/Plugin.git\na: https://e.example/b.git\n  dest-name=plugin\n",
            "two entries clone into `Plugin` and `plugin`, which differ only in case",
            "at line 3, column 13 (first at line 1, column 1)\n",
        ),
        (
            "https://e.example/a.git\n  dest-name=../b\n",
            "`dest-name=../b` is not one ordinary directory name",
            "at line 2, column 13\n",
        ),
    ] {
        let error = parse(text).expect_err(text);
        assert!(error.kind.to_string().contains(message), "{error}");
        let found = error.location.to_string();
        assert!(found.starts_with(location), "{text}\n{found}");
    }
}

#[test]
fn what_an_error_quotes_cannot_act_on_a_terminal() {
    let error = parse("https://e.example/a.git dest-name=\"a/\\u001b[31m\"\n")
        .expect_err("a path")
        .to_string();
    assert!(error.contains("a/\\u{1b}[31m"), "{error}");
}

#[test]
fn an_entry_is_on_the_line_it_starts_on() {
    let list = "# plugins\r\n\r\na.git\r\nb: b.git\r\n  # Pinned.\r\n  ref=main\r\n\r\n- c.git\r\nd:\r\n  d.git";
    for list in [
        list.to_owned(),
        list.replace('\r', ""),
        format!("\u{feff}{list}"),
    ] {
        let lines: Vec<usize> = entries(&list).iter().map(|entry| entry.line).collect();
        assert_eq!(lines, [3, 4, 8, 9], "{list:?}");
    }
}

#[test]
fn names_that_differ_are_not_in_conflict() {
    assert_eq!(
        entries(
            "https://e.example/YouCompleteMe.git\n\
             https://e.example/youcompleteme-config.git\n\
             https://e.example/YouCompleteMe.git dest-name=second\n"
        )
        .len(),
        3
    );
}

/// The format package describes an entry with the fields that [`EntryFields`] has.
#[test]
fn an_entry_is_described_as_it_is_read() {
    let document = Document::from_clone_list("a nope=1\n", ItemId::is_valid).expect("the syntax");
    let error = document.read::<ListFields>().err().expect("an error");
    let Problem::UnknownField(read) = error.problem() else {
        panic!("{error}");
    };
    let mut read = read.to_vec();
    let mut described = vec!["id"];
    described.extend(ENTRY.positional.iter().map(|field| field.name));
    described.extend(ENTRY.attributes().map(|field| field.name));
    read.sort_unstable();
    described.sort_unstable();
    assert_eq!(read, described);
}
