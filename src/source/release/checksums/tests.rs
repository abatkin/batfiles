use super::*;
use crate::source::release::{ReleaseIdentity, RepositoryIdentity};

const NAME: &str = "tool-linux-amd64.tar.gz";
const SHA: &str = "565cbb161e7ac2828a603ccc5d9db6376f7bb688be3e1b3e18cfe3957d76f6cc";
const OTHER: &str = "bb00000000000000000000000000000000000000000000000000000000000000";

fn file() -> AssetIdentity {
    AssetIdentity {
        release: ReleaseIdentity {
            repository: RepositoryIdentity {
                api: "https://api.github.com".to_owned(),
                id: 42,
                full_name: "owner/tool".to_owned(),
            },
            id: 7,
            tag: "v1.0".to_owned(),
        },
        id: 201,
        name: "SHA256SUMS".to_owned(),
    }
}

fn entry(text: &str) -> Result<Claim, ChecksumError> {
    claim(&file(), text.as_bytes(), NAME)
}

#[test]
fn text_and_binary_records_give_the_entry_and_where_it_is() {
    for (marker, line) in [(' ', 2), ('*', 2)] {
        let text = format!("{OTHER}  tool-darwin-arm64.tar.gz\n{SHA} {marker}{NAME}\n");
        let claim = entry(&text).expect("one entry");
        assert_eq!(claim.digest.hex(), SHA);
        assert_eq!(claim.digest.algorithm(), Algorithm::Sha256);
        assert_eq!(
            claim.evidence,
            Evidence::ChecksumFile {
                asset: file(),
                line,
                entry: format!("{SHA} {marker}{NAME}"),
            }
        );
    }
    let crlf = format!("{}  {NAME}\r\n", SHA.to_uppercase());
    let claim = entry(&crlf).expect("a CRLF line");
    assert_eq!(claim.digest.hex(), SHA, "lowercased");
    assert!(entry(&format!("{SHA}  {NAME}")).is_ok(), "no final newline");
}

#[test]
fn only_an_entry_for_exactly_the_name_counts() {
    for other in [
        format!("{SHA}  tool-linux-amd64.tar.gz.sig"),
        format!("{SHA}  other-{NAME}"),
        format!("{SHA}  ./{NAME}"),
        format!("{SHA}  dist/{NAME}"),
        format!("{SHA}  {}", NAME.to_uppercase()),
        format!("{SHA}  {NAME} "),
        format!("SHA256 ({NAME}) = {SHA}"),
    ] {
        let message = entry(&format!("{other}\n")).unwrap_err().to_string();
        assert_eq!(message, format!("it has no entry for `{NAME}`"), "{other}");
    }
    let spaced = format!("{OTHER}  x {NAME}\n{SHA}  {NAME}\n");
    assert_eq!(
        entry(&spaced).expect("another file's record").digest.hex(),
        SHA,
        "a record for a name ending in ` {NAME}` names another file"
    );
    assert!(matches!(entry(""), Err(ChecksumError::NoEntry { .. })));
}

#[test]
fn more_than_one_entry_for_the_name_fails_even_when_they_agree() {
    let text = format!("{SHA}  {NAME}\n{OTHER}  b\n{SHA} *{NAME}\n");
    let message = entry(&text).unwrap_err().to_string();
    assert_eq!(
        message,
        format!("it has more than one entry for `{NAME}`, on lines 1, 3")
    );
}

#[test]
fn a_line_naming_the_file_that_is_not_a_record_fails() {
    for (malformed, line) in [
        (format!("{}  {NAME}", &SHA[1..]), 1),
        (format!("{SHA} {NAME}"), 1),
        (format!("{SHA}\t{NAME}"), 1),
        (format!("{}  {NAME}", SHA.replace('5', "g")), 1),
        (format!("{OTHER}  b\n{SHA}0  {NAME}"), 2),
        (format!("{SHA}  {NAME}\n\\{SHA}  {NAME}"), 2),
    ] {
        let message = entry(&malformed).unwrap_err().to_string();
        assert_eq!(
            message,
            format!(
                "line {line} names `{NAME}` but is not a record: 64 hexadecimal digits, a space, \
                 a space or `*`, and the name"
            ),
            "{malformed}"
        );
    }
    let unrelated = format!("# checksums\n\nnot a record\n{SHA}  {NAME}\n");
    assert!(
        entry(&unrelated).is_ok(),
        "lines that do not name the file are not read"
    );
}
