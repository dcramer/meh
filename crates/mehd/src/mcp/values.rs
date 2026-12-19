use std::slice::Iter;

pub const MOST: usize = 250_000;
pub const TOO_MANY: &str = "it sent more than 250,000 values at once, which meh doesn't take";
const DEEPEST: usize = 127;
const TOO_DEEP: &str = "it sent values nested more than 127 deep, which meh doesn't take";
const READ_AS_JSON_ITSELF: &str = "$serde_json::private::RawValue";
const RESERVED: &str = "it sent $serde_json::private::RawValue, which meh doesn't take";
const LONGEST_ESCAPE: usize = r"\u0000".len();

pub fn count(json: &[u8]) -> Result<usize, &'static str> {
    let (mut values, mut depth) = (0, 0_usize);
    let mut one_may_begin = true;
    let mut bytes = json.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b',' => {
                one_may_begin = true;
                continue;
            }
            b']' | b'}' => {
                one_may_begin = false;
                depth = depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if std::mem::take(&mut one_may_begin) {
            values += 1;
        }
        match byte {
            b'"' if is_reserved(text(&mut bytes)) => return Err(RESERVED),
            b'[' | b'{' => {
                one_may_begin = true;
                depth += 1;
            }
            _ => {}
        }
        if values > MOST {
            return Err(TOO_MANY);
        }
        if depth > DEEPEST {
            return Err(TOO_DEEP);
        }
    }
    Ok(values)
}

fn text<'a>(bytes: &mut Iter<'a, u8>) -> &'a [u8] {
    let all = bytes.as_slice();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => drop(bytes.next()),
            b'"' => break,
            _ => {}
        }
    }
    &all[..all.len() - bytes.len()]
}

fn is_reserved(text: &[u8]) -> bool {
    let could_be = text.len() <= READ_AS_JSON_ITSELF.len() * LONGEST_ESCAPE + 1;
    could_be
        && serde_json::from_slice::<String>(&[b"\"", text].concat())
            .is_ok_and(|text| text == READ_AS_JSON_ITSELF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn all_in(value: &Value) -> usize {
        1 + match value {
            Value::Array(all) => all.iter().map(all_in).sum(),
            Value::Object(all) => all.values().map(all_in).sum(),
            _ => 0,
        }
    }

    #[test]
    fn each_value_counts_once_and_names_and_text_dont() {
        for value in [
            json!(null),
            json!([]),
            json!({}),
            json!([[], {}, "", 0]),
            json!({"a": {"b": [1, -2.5e9, true]}, "c": "d"}),
            json!({"a,[{\"": "\\", "b\\": ",\",[[{{\\\"", "ü": "\u{1}\n[1,2]"}),
        ] {
            let pretty = serde_json::to_string_pretty(&value).unwrap();
            for text in [value.to_string(), pretty] {
                assert_eq!(count(text.as_bytes()), Ok(all_in(&value)), "{text}");
            }
        }
    }

    #[test]
    fn the_most_values_are_taken_and_one_more_isnt() {
        let list = |size| format!("[{}0]", "0,".repeat(size - 2));
        assert_eq!(count(list(MOST).as_bytes()), Ok(MOST));
        assert_eq!(count(list(MOST + 1).as_bytes()), Err(TOO_MANY));
    }

    #[test]
    fn whatever_can_be_read_isnt_too_deep() {
        let nested = |depth| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let (deepest, deeper) = (nested(DEEPEST), nested(DEEPEST + 1));
        assert!(serde_json::from_str::<Value>(&deepest).is_ok());
        assert_eq!(count(deepest.as_bytes()), Ok(DEEPEST));
        assert!(serde_json::from_str::<Value>(&deeper).is_err());
        assert_eq!(count(deeper.as_bytes()), Err(TOO_DEEP));
    }

    #[test]
    fn text_that_would_be_read_as_json_too_is_refused() {
        let escaped: String = READ_AS_JSON_ITSELF
            .bytes()
            .map(|byte| format!("\\u{byte:04x}"))
            .collect();
        for name in [READ_AS_JSON_ITSELF, &escaped] {
            let hides_a_list = format!("{{\"{name}\":\"[0,1,2]\"}}");
            let read: Value = serde_json::from_str(&hides_a_list).unwrap();
            assert_eq!(read, json!([0, 1, 2]));
            assert_eq!(count(hides_a_list.as_bytes()), Err(RESERVED));
        }
        let mentions_it = json!([format!("{READ_AS_JSON_ITSELF} is a name")]);
        assert_eq!(count(mentions_it.to_string().as_bytes()), Ok(2));
    }

    #[test]
    fn what_isnt_json_is_no_trouble() {
        for text in ["", "]]}}", "\"never ends", "\"\\", "WARN [a] {b: \"c\"}"] {
            assert!(count(text.as_bytes()).is_ok(), "{text}");
        }
    }
}
