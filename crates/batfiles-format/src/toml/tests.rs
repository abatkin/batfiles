use super::*;

#[test]
fn a_line_is_joined_to_the_lines_its_strings_reach() {
    let text = "a = 1\nb = \"\"\"x\ny\nz\"\"\" # c\nd = 2\n";
    let around = |piece: &str| line_in_full(text, text.find(piece).expect(piece));
    assert_eq!(around("1"), "a = 1");
    for piece in ["b", "x", "y", "z", "# c"] {
        assert_eq!(around(piece), "b = \"\"\"x\ny\nz\"\"\" # c", "{piece}");
    }
    assert_eq!(around("d"), "d = 2");
    assert_eq!(line_in_full(text, text.len()), "");

    let chained = "a = ['''x\ny''', '''z\nw''', 1]\n";
    for piece in ["x", "y", "w", "1"] {
        let at = chained.find(piece).expect(piece);
        assert_eq!(line_in_full(chained, at), chained.trim_end(), "{piece}");
    }
    // An unclosed string reaches the end of the text.
    let unclosed = "a = '''x\ny\n";
    assert_eq!(line_in_full(unclosed, 0), unclosed);
}

/// Whether the line of the first `written` in `text` may hold a credential.
fn withheld(text: &str, written: &str) -> bool {
    line_may_hold_credentials(text, text.find(written).expect(written))
}

#[test]
fn a_line_may_hold_a_credential_that_an_earlier_line_names_or_begins() {
    for (text, written) in [
        ("a = 1, password = 'hunter2'", "1"),
        ("password = [\n  'hunter2',\n  1,\n]\n", "1"),
        ("a = { password = {\n  b = [\n  'hunter2', 1 ] } }\n", "1"),
        ("password = '''\nhunter2''' = 1\n", "= 1"),
        ("[data.tokens]\n# mine\ngithub = 'hunter2' 1\n", "1"),
        ("[data.\"api_key\".github] # here\nb = 'hunter2' 1\n", "1"),
        (
            "a = \"\"\"https://me:hunter2\\\n@e.example\"\"\" # 1\n",
            "# 1",
        ),
    ] {
        assert!(withheld(text, written), "{text}");
    }
}

#[test]
fn a_credential_elsewhere_does_not_withhold_a_line() {
    for text in [
        "password = 'hunter2'\nb = 1\n",
        "b = 1\npassword = 'hunter2'\n",
        "[data.tokens]\ngithub = 'hunter2'\n[vars]\nb = 1\n",
        "a = [\n  { password = 'hunter2' },\n  { b = 1 },\n]\n",
        "a = [\n",
        "",
    ] {
        let at = text.find('1').unwrap_or(text.len());
        assert!(!line_may_hold_credentials(text, at), "{text}");
    }
}
