use super::*;

/// The place of the first `written` in `text`, as a message shows it.
fn place(text: &str, written: &str) -> String {
    let start = text.find(written).expect(written);
    Place::new(text, &(start..start + written.len()), None).to_string()
}

#[test]
fn a_place_quotes_its_line_and_marks_the_part_it_is_about() {
    assert_eq!(
        place("a = 1\nb = \"x\" # c  \n", "\"x\""),
        "at line 2, column 5\n  |\n2 | b = \"x\" # c  \n  |     ^^^"
    );
    // The first of a conflict is a position only.
    assert_eq!(
        Place::new("a = 1\na = 2\n", &(6..7), Some(&(0..1))).to_string(),
        "at line 2, column 1 (first at line 1, column 1)\n  |\n2 | a = 2\n  | ^"
    );
    // The gutter is as wide as the line number.
    let text = format!("{}b = 2\n", "\n".repeat(9));
    assert_eq!(
        place(&text, "2"),
        "at line 10, column 5\n   |\n10 | b = 2\n   |     ^"
    );
}

#[test]
fn columns_count_characters_and_marks_line_up_under_them() {
    assert_eq!(
        place("\u{feff}é = { ü = 1 }\r\n", "1"),
        "at line 1, column 11\n  |\n1 | é = { ü = 1 }\n  |           ^"
    );
    assert_eq!(
        place("\ta = 'é'\n", "'é'"),
        "at line 1, column 6\n  |\n1 | \ta = 'é'\n  | \t    ^^^"
    );
}

#[test]
fn a_mark_stays_on_its_line_and_is_never_empty() {
    assert_eq!(
        place("a = [\r\n  1,\r\n]\r\n", "[\r\n  1,\r\n]"),
        "at line 1, column 5\n  |\n1 | a = [\n  |     ^"
    );
    for (text, at, expected) in [
        ("", 0, "at line 1, column 1\n  |\n1 | \n  | ^"),
        ("a =", 3, "at line 1, column 4\n  |\n1 | a =\n  |    ^"),
        ("a =\n", 4, "at line 2, column 1\n  |\n2 | \n  | ^"),
        // Inside a character, which its start stands in for.
        ("é", 1, "at line 1, column 1\n  |\n1 | é\n  | ^"),
        ("\u{feff}a", 0, "at line 1, column 1\n  |\n1 | a\n  | ^"),
    ] {
        assert_eq!(Place::new(text, &(at..at), None).to_string(), expected);
    }
}

#[test]
fn a_control_character_is_replaced_and_keeps_its_column() {
    assert_eq!(
        place("\u{1b}[2J = 1", "1"),
        "at line 1, column 8\n  |\n1 | \u{fffd}[2J = 1\n  |        ^"
    );
}

#[test]
fn a_line_that_may_hold_a_credential_is_not_shown() {
    for (text, written, at) in [
        (
            "a = \"https://me:hunter2@e.example\"",
            "\"https",
            "at line 1, column 5",
        ),
        // Elsewhere on the line, on either side.
        (
            "a = { u = \"https://me:hunter2@e.example\", b = 1 }",
            "1",
            "at line 1, column 47",
        ),
        (
            "a = { b = 1, password = \"hunter2\" }",
            "1",
            "at line 1, column 11",
        ),
        // Where a string that reaches into the line starts or ends.
        (
            "password = '''\nhunter2''' = 1",
            "= 1",
            "at line 2, column 12",
        ),
        (
            "a = 1, b = \"\"\"https://me:hunter2\\\n@e.example\"\"\"",
            "1",
            "at line 1, column 5",
        ),
    ] {
        assert_eq!(place(text, written), at, "{text}");
    }
    // A credential on another line does not hide this one.
    let text = "password = \"hunter2\"\nb = 1\n";
    assert!(place(text, "1").ends_with("2 | b = 1\n  |     ^"));
}
