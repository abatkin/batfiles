//! What a plain YAML scalar is. YAML 1.1 and 1.2 read some spellings differently, such as `yes`,
//! `010`, and `1e3`, and which one a program follows cannot be told from the file. Those are
//! neither a string nor anything else here, so nothing compares equal to them. YAML 1.1 also
//! lists `y` and `n` as booleans, but its parsers read them as strings, and so does this.

use crate::action::edit_config::document::Kind;
use crate::manifest::data::DataValue;

/// The value of a plain scalar both versions agree on, and otherwise [`Kind::Opaque`], as null
/// and dates are.
pub(super) fn read(text: &str) -> Kind {
    match text {
        "true" | "True" | "TRUE" => return Kind::Scalar(DataValue::Boolean(true)),
        "false" | "False" | "FALSE" => return Kind::Scalar(DataValue::Boolean(false)),
        "" | "~" | "null" | "Null" | "NULL" | "=" | "<<" => return Kind::Opaque,
        _ => {}
    }
    if ["yes", "no", "on", "off"].contains(&text.to_ascii_lowercase().as_str()) {
        return Kind::Opaque;
    }
    let value = if is_shared_integer(text) {
        integer(text).map(DataValue::Integer)
    } else if is_shared_float(text) {
        text.parse()
            .ok()
            .filter(|float: &f64| float.is_finite())
            .map(DataValue::Float)
    } else if is_number_somewhere(text) || is_date(text) {
        None
    } else {
        Some(DataValue::String(text.to_owned()))
    };
    value.map_or(Kind::Opaque, Kind::Scalar)
}

fn unsigned(text: &str) -> &str {
    text.strip_prefix(['+', '-']).unwrap_or(text)
}

/// Whether every character of a nonempty `text` is a digit of `radix`.
fn digits(text: &str, radix: u32) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_digit(radix))
}

/// Decimal without a leading zero, or unsigned hexadecimal.
fn is_shared_integer(text: &str) -> bool {
    let decimal = unsigned(text);
    match text.strip_prefix("0x") {
        Some(hexadecimal) => digits(hexadecimal, 16),
        None => digits(decimal, 10) && (decimal == "0" || !decimal.starts_with('0')),
    }
}

fn integer(text: &str) -> Option<i64> {
    match text.strip_prefix("0x") {
        Some(hexadecimal) => i64::from_str_radix(hexadecimal, 16).ok(),
        None => text.parse().ok(),
    }
}

/// Digits with a point, and a sign on any exponent. One that starts with its point has no sign.
fn is_shared_float(text: &str) -> bool {
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (text, None),
    };
    let signed_exponent = exponent.is_none_or(|exponent| {
        exponent
            .strip_prefix(['+', '-'])
            .is_some_and(|power| digits(power, 10))
    });
    let Some((whole, fraction)) = mantissa.split_once('.') else {
        return false;
    };
    let fraction_digits = fraction.is_empty() || digits(fraction, 10);
    signed_exponent
        && fraction_digits
        && match whole.is_empty() {
            true => !fraction.is_empty(),
            false => digits(unsigned(whole), 10),
        }
}

/// Whether some version, or a common reader of it, takes `text` for a number: an underscore, a
/// leading zero, another radix, an infinity, colons for base 60, or a bare exponent or point.
fn is_number_somewhere(text: &str) -> bool {
    let number = unsigned(text);
    let lower = number.to_ascii_lowercase();
    if [".inf", ".nan"].contains(&lower.as_str()) {
        return true;
    }
    let plain: String = lower.chars().filter(|c| *c != '_').collect();
    if let Some((radix, rest)) = [(16, "0x"), (8, "0o"), (2, "0b")]
        .iter()
        .find_map(|(radix, prefix)| Some((*radix, plain.strip_prefix(prefix)?)))
    {
        return digits(rest, radix);
    }
    if !plain.starts_with(|c: char| c.is_ascii_digit() || c == '.') || number.starts_with('_') {
        return false;
    }
    if plain.contains(':') {
        // Base 60: each part but the first is below 60, and only the last has a fraction.
        let (whole, fraction) = plain.split_once('.').unwrap_or((&plain, "0"));
        return whole.split(':').all(|part| digits(part, 10))
            && (fraction.is_empty() || digits(fraction, 10));
    }
    let (mantissa, exponent) = plain.split_once('e').unwrap_or((&plain, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, "0"));
    let part = |digits_of: &str| digits_of.is_empty() || digits(digits_of, 10);
    digits(unsigned(exponent), 10)
        && part(whole)
        && part(fraction)
        && !(whole.is_empty() && fraction.is_empty())
}

/// Whether `text` starts as a YAML 1.1 timestamp does: `2001-12-14`, alone or before a time.
fn is_date(text: &str) -> bool {
    let end = text.find(['T', 't', ' ', '\t']).unwrap_or(text.len());
    let parts: Vec<&str> = text[..end].split('-').collect();
    let [year, month, day] = parts[..] else {
        return false;
    };
    year.len() == 4
        && [month, day].iter().all(|part| part.len() <= 2)
        && [year, month, day].iter().all(|part| digits(part, 10))
}
