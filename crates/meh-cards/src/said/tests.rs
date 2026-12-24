use super::*;
use meh_testing::media::{cube, glb};
use proptest::{
    collection::{btree_map, vec},
    prelude::*,
    sample::select,
    test_runner::{Config, RngSeed},
};
use serde_json::json;

const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00";

fn blob(mime: &str, bytes: &[u8]) -> Value {
    json!({"contents": [{"uri": "a://b", "mimeType": mime, "blob": STANDARD.encode(bytes)}]})
}

fn words(mime: &str, text: &str) -> Value {
    json!({"contents": [{"uri": "a://b", "mimeType": mime, "text": text}]})
}

fn said(card: Value) -> Option<Result<Said, String>> {
    Said::in_result(&json!({"_meta": {CARD: card}}))
}

#[test]
fn a_card_has_a_name_and_addresses() {
    assert_eq!(Said::in_result(&json!({"content": []})), None);
    let read = said(json!({"name": " board ", "file": "a://b", "later": 1}));
    let expected = Said {
        name: "board".into(),
        file: Some("a://b".into()),
        preview: None,
        original: None,
    };
    assert_eq!(read, Some(Ok(expected)));
    for (wrong, why) in [
        (json!("board"), "no name"),
        (json!({"name": 1}), "no name"),
        (json!({"name": " "}), "its name"),
        (json!({"name": "a\nb"}), "its name"),
        (json!({"name": "a\u{202e}bmp.exe"}), "its name"),
        (json!({"name": "a".repeat(201)}), "its name"),
        (json!({"name": "a", "file": ""}), "its file"),
        (json!({"name": "a", "preview": ["a://b"]}), "its preview"),
    ] {
        let error = said(wrong).unwrap().unwrap_err();
        assert!(error.contains(why), "{error}");
    }
    let without = said(json!({"name": "a", "file": "a://b", "original": "a".repeat(2049)}));
    let original = without.unwrap().unwrap().original;
    assert_eq!(original, Some(Err("its original isn't an address".into())));
}

#[test]
fn a_file_is_what_it_says_it_is() {
    let model = glb(&cube(), b"");
    let unmarked = [b"XXXX", &model[4..]].concat();
    assert_eq!(file("a://b", &blob(MODEL, &model)).unwrap().mime, MODEL);
    let picture = file("a://b", &blob("image/png", GIF)).unwrap();
    assert_eq!(picture.mime, "image/gif");
    let table = file("a://b", &blob("text/csv", b"a,b\n1,2")).unwrap();
    assert_eq!(table.data, Data::Text("a,b\n1,2".into()));
    let note = file("a://b.md", &json!({"contents": [{"text": "# Hi"}]})).unwrap();
    assert_eq!(
        (&*note.mime, note.data),
        ("text/plain", Data::Text("# Hi".into()))
    );
    let bytes = file("a://b", &json!({"contents": [{"blob": "aGk="}]})).unwrap();
    assert_eq!(bytes.mime, "application/octet-stream");
    for (wrong, why) in [
        (json!({}), "is empty"),
        (json!({"contents": [{"blob": "%"}]}), "isn't base64"),
        (blob(MODEL, b"glTF"), "is damaged"),
        (blob(MODEL, &unmarked), "is damaged"),
        (words(MODEL, "glTF"), "is text, not a model"),
        (blob("image/png", b"BM"), "isn't a PNG"),
        (words("image/svg+xml", "<svg/>"), "isn't a PNG"),
        (words("text/html", "<p>hi"), "is HTML"),
        (words("audio/wav", "la"), "not a sound"),
        (blob("text/csv", b"\xff"), "UTF-8"),
        (words("a\nb", "hi"), "type"),
        (
            words("text/csv", &"a".repeat(LARGEST_WORDS + 1)),
            "larger than 2 MB",
        ),
        (blob("a/b", &vec![0; LARGEST_FILE + 1]), "larger than 20 MB"),
    ] {
        let error = file("a://b", &wrong).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn a_page_gets_any_file_and_a_preview_is_a_picture() {
    let layers = words("text/html", &"a".repeat(LARGEST_WORDS + 1));
    assert_eq!(file_for_a_page(&layers).unwrap().mime, "text/html");
    assert_eq!(original(&blob("a/b", b"\0")).unwrap().mime, "a/b");
    assert_eq!(preview(&blob("a/b", GIF)).unwrap().mime, "image/gif");
    assert!(preview(&blob(MODEL, &glb(&cube(), b""))).is_err());
    let large = [GIF, &vec![0; LARGEST_PREVIEW]].concat();
    assert_eq!(
        preview(&blob("image/gif", &large)).unwrap_err(),
        "is larger than 2 MB"
    );
}

fn anything() -> BoxedStrategy<Value> {
    let words = select(vec![
        "",
        "a://b",
        "a.md",
        "<p>",
        "aGk=",
        "R0lGODlhAQABAA==",
        "Z2xURgIAAAA=",
        "text/html",
        "text/csv",
        "image/png",
        "audio/wav",
        MODEL,
        "a\u{202e}b",
        "\n",
    ]);
    let one = prop_oneof![
        4 => words.prop_map(Value::from),
        1 => ".{0,12}".prop_map(Value::from),
        1 => any::<i64>().prop_map(Value::from),
        1 => Just(Value::Null),
    ];
    let fields = select(vec![
        "name", "file", "preview", "original", "contents", "text", "blob", "mimeType", "uri",
    ]);
    one.prop_recursive(4, 32, 5, move |inner| {
        prop_oneof![
            vec(inner.clone(), 0..3).prop_map(Value::from),
            btree_map(fields.clone().prop_map(str::to_owned), inner, 0..6)
                .prop_map(|all| Value::Object(all.into_iter().collect())),
        ]
    })
    .boxed()
}

fn an_answer() -> impl Strategy<Value = Value> {
    let one = btree_map(
        select(vec!["text", "blob", "mimeType", "uri"]).prop_map(str::to_owned),
        anything(),
        0..5,
    );
    prop_oneof![
        3 => one.prop_map(|one| json!({"contents": [one]})),
        1 => anything(),
    ]
}

proptest! {
    #![proptest_config(Config {
        cases: 2048,
        rng_seed: RngSeed::Fixed(1),
        failure_persistence: None,
        ..Config::default()
    })]

    #[test]
    fn whatever_a_program_says_a_card_is_safe_to_keep(
        card in anything(),
        answer in an_answer(),
        uri in ".{0,8}",
    ) {
        if let Some(Ok(its)) = said(card) {
            prop_assert!(is_plain(&its.name, LONGEST_NAME));
        }
        for its in [file(&uri, &answer), file_for_a_page(&answer), original(&answer)] {
            let Ok(its) = its else { continue };
            prop_assert!(is_plain(&its.mime, LONGEST_TYPE));
            let is_apart = matches!(its.data, Data::Blob { .. });
            prop_assert!(!is_apart);
        }
        if let Ok(its) = file(&uri, &answer) {
            let kind = Kind::of_file(&its.mime, &uri, its.data.is_words());
            prop_assert!(kind != Kind::Html);
            prop_assert_eq!(its.data.is_words(), !matches!(
                kind,
                Kind::Picture | Kind::Model | Kind::Sound | Kind::File
            ));
        }
        if let Ok(its) = preview(&answer) {
            prop_assert_eq!(Kind::of_type(&its.mime), Kind::Picture);
        }
    }
}
