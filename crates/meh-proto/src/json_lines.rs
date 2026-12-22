use serde::{Serialize, de::DeserializeOwned};
use std::borrow::Cow;

const ESCAPE: usize = r"\ud83d".len();
const FIRST_HALVES: std::ops::Range<u32> = 0xd800..0xdc00;
const SECOND_HALVES: std::ops::Range<u32> = 0xdc00..0xe000;

pub fn write(message: &impl Serialize) -> String {
    let line = serde_json::to_string(message).expect("a message is always valid JSON");
    let mut line = match line.contains(['\u{2028}', '\u{2029}']) {
        true => line
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
        false => line,
    };
    line.push('\n');
    line
}

pub fn read<T: DeserializeOwned>(line: &[u8]) -> serde_json::Result<T> {
    serde_json::from_slice(line).or_else(|error| {
        let text = String::from_utf8_lossy(line);
        let mended = with_whole_characters(&text);
        let is_as_it_came = matches!((&text, &mended), (Cow::Borrowed(_), Cow::Borrowed(_)));
        match is_as_it_came {
            true => Err(error),
            false => serde_json::from_str(&mended),
        }
    })
}

fn with_whole_characters(text: &str) -> Cow<'_, str> {
    let mut mended = String::new();
    let (mut kept, mut at) = (0, 0);
    while let Some(found) = text[at..].find('\\') {
        at += found;
        let half = escaped(&text[at..]);
        let is_whole = half.is_some_and(|half| FIRST_HALVES.contains(&half))
            && escaped(&text[at + ESCAPE..]).is_some_and(|half| SECOND_HALVES.contains(&half));
        match half {
            Some(_) if is_whole => at += 2 * ESCAPE,
            Some(half) if FIRST_HALVES.contains(&half) || SECOND_HALVES.contains(&half) => {
                mended.push_str(&text[kept..at]);
                mended.push_str("\\ufffd");
                at += ESCAPE;
                kept = at;
            }
            _ => at += 1 + text[at + 1..].chars().next().map_or(0, char::len_utf8),
        }
    }
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    mended.push_str(&text[kept..]);
    Cow::Owned(mended)
}

fn escaped(text: &str) -> Option<u32> {
    let digits = text.strip_prefix("\\u")?.get(..4)?;
    let are_digits = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    are_digits.then(|| u32::from_str_radix(digits, 16).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{
        RngExt, SeedableRng,
        rngs::StdRng,
        seq::{IndexedRandom, SliceRandom},
    };
    use serde_json::{Value, json};

    #[test]
    fn a_program_that_ends_lines_as_javascript_does_gets_a_message_whole() {
        let said = json!({"text": "one\u{2028}two\u{2029}three\nfour"});
        let line = write(&said);
        let ends = ['\n', '\r', '\u{2028}', '\u{2029}'];
        assert_eq!(line.find(ends), Some(line.len() - 1));
        assert_eq!(read::<Value>(line.as_bytes()).unwrap(), said);
    }

    #[test]
    fn half_an_emoji_never_loses_the_rest() {
        for (said, heard) in [
            (r#"{"id":1,"text":"cut \ud83d"}"#, "cut \u{fffd}"),
            (r#"{"id":1,"text":"\ude00 cut"}"#, "\u{fffd} cut"),
            (r#"{"id":1,"text":"\ud83d\ud83d\ude00"}"#, "\u{fffd}😀"),
            (r#"{"id":1,"text":"\ud83d\u0041"}"#, "\u{fffd}A"),
            (r#"{"id":1,"text":"\\ud83d \ud83d"}"#, "\\ud83d \u{fffd}"),
        ] {
            let read: Value = read(said.as_bytes()).unwrap();
            assert_eq!(read, json!({"id": 1, "text": heard}), "{said}");
        }
    }

    #[test]
    fn bytes_that_are_no_text_never_lose_the_rest() {
        let read: Value = read(b"{\"id\":1,\"text\":\"caf\xe9 \\ud83d\"}").unwrap();
        assert_eq!(read, json!({"id": 1, "text": "caf\u{fffd} \u{fffd}"}));
    }

    #[test]
    fn whatever_text_it_is_a_message_stays_whole() {
        let parts = [
            "\\", "\"", "u", "d83d", "de00", "\\ud83d", "\\ude00", "é", "😀", "\u{2028}",
            "\u{2029}", "\u{0}", "\n", "\r", "x", "{", "}", "\u{fffd}",
        ];
        for seed in 0..2_000 {
            let mut random = StdRng::seed_from_u64(seed);
            let many = random.random_range(0..12);
            let said: String = (0..many)
                .map(|_| *parts.choose(&mut random).unwrap())
                .collect();
            let line = write(&said);
            assert_eq!(read::<String>(line.as_bytes()).unwrap(), said, "{seed}");
            let mut units: Vec<_> = said.encode_utf16().collect();
            units.shuffle(&mut random);
            let escaped: String = units.iter().map(|unit| format!("\\u{unit:04x}")).collect();
            assert_eq!(
                read::<String>(format!("\"{escaped}\"").as_bytes()).unwrap(),
                String::from_utf16_lossy(&units),
                "{seed}"
            );
            let mut broken = line.into_bytes();
            let at = random.random_range(0..broken.len());
            broken[at] = random.random();
            let _ = read::<Value>(&broken);
        }
    }
}
