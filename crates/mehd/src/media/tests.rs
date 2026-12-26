use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::ImageFormat;
use meh_proto::content::{Card, Drawn, File, Looks, MODEL};
use meh_testing::media::{Builds, file, noise, picture};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn attached(bytes: &[u8]) -> Block {
    Block::Image {
        mime: "image/png".into(),
        data: Data::Base64(STANDARD.encode(bytes)),
        name: None,
        looks: Looks::default(),
    }
}

async fn describe(media: &Arc<Media>, content: &mut [Block]) {
    let however_long_it_takes = Instant::now() + Duration::from_secs(60 * 60);
    meh_testing::soon(media.describe_until(however_long_it_takes, content)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_says_how_its_pictures_look() {
    let [big, small] = [noise(300, 200), picture(30, 20)].map(|it| file(&it, ImageFormat::Png));
    let sent = [Block::text("Look"), attached(&big), attached(&small)];
    let mut content = sent.clone();
    let media = Media::new(Previews::in_memory());
    describe(&media, &mut content).await;
    let looks = |at: usize| content[at].shown().unwrap().2.clone();
    let size = |width, height| Some(Size { width, height });
    let (its, tiny) = (looks(1), looks(2));
    assert_eq!((its.size, tiny.size), (size(300, 200), size(30, 20)));
    assert_eq!(its.mark, Some(sum_of(&big)));
    assert!(its.thumbhash.is_some());
    assert_eq!(
        (tiny.mark, tiny.thumbhash),
        (None, None),
        "it's there whole"
    );
    for (now, before) in content.iter_mut().zip(&sent) {
        for part in now.media_mut() {
            *part.looks = Looks::default();
        }
        assert_eq!(now, before);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_is_written_only_once_its_message_is() {
    let big = file(&noise(300, 200), ImageFormat::Png);
    let mark = sum_of(&big);
    let mut content = [attached(&big)];
    let media = Media::new(Previews::in_memory());
    describe(&media, &mut content).await;
    assert_eq!(media.kept.of_mark(&mark), None);

    let files = crate::blob_extraction::extract(&mut content, 1);
    let said = EventKind::AgentMessage {
        id: meh_proto::id::MessageId::made_at(1),
        content: content.to_vec(),
    };
    media.were_saved(ThreadId::made_at(1), &said);
    let kept = media.kept.of_blob(files[0].id).unwrap();
    assert!(kept.preview.is_some());

    let late = Kept::default();
    media.waits_for_its_message(mark.clone(), &late);
    assert_eq!(
        media.kept.of_mark(&mark),
        Some(late),
        "it was saved by then"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_is_made_once_and_one_that_cant_be_isnt_tried_again() {
    let media = Media::new(Previews::in_memory());
    let (thread, reads) = (ThreadId::made_at(1), Arc::new(AtomicUsize::new(0)));
    let big = file(&noise(1200, 800), ImageFormat::Png);
    for (blob, bytes, can_be) in [(1, big, true), (2, vec![7; 20_000], false)] {
        let blob = BlobId::made_at(blob);
        reads.store(0, Ordering::Relaxed);
        for _ in 0..2 {
            let (bytes, reads) = (bytes.clone(), reads.clone());
            let read = move || {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok::<_, ()>(Some(("image/png".to_owned(), bytes)))
            };
            let kept = media.preview(thread, blob, read).await.unwrap().unwrap();
            assert_eq!(kept.preview.is_some(), can_be);
        }
        assert_eq!(reads.load(Ordering::Relaxed), 1);
    }
}

fn a_model(texture: &[u8]) -> Vec<u8> {
    let mut built = Builds::new();
    let texture = built.file(texture);
    let position = built.floats("VEC3", 3, &[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    built.about["images"] = json!([{"bufferView": texture, "mimeType": "image/png"}]);
    built.about["materials"] = json!([{"doubleSided": true}]);
    built.about["meshes"] = json!([{"primitives": [
        {"attributes": {"POSITION": position}, "material": 0},
    ]}]);
    built.done()
}

fn resource(mime: &str, bytes: &[u8]) -> Block {
    Block::Resource {
        uri: "meh://shown/a".into(),
        mime: mime.into(),
        data: Data::Base64(STANDARD.encode(bytes)),
        looks: Looks::default(),
        card: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_has_a_still_as_a_picture_has_and_a_file_only_its_mark() {
    let solid = noise(200, 200).to_rgb8().into();
    let model = a_model(&file(&solid, ImageFormat::Png));
    let text = "a long file ".repeat(2_000);
    let mut content = [
        resource(MODEL, &model),
        resource("text/plain", text.as_bytes()),
    ];
    let media = Media::new(Previews::in_memory());
    describe(&media, &mut content).await;
    let [its, words] = content.each_ref().map(|block| block.shown().unwrap().2);
    assert_eq!(its.mark, Some(sum_of(&model)));
    assert!(its.thumbhash.is_some() && its.size.is_none());
    assert_eq!(words.mark, Some(sum_of(text.as_bytes())));
    assert_eq!((words.thumbhash.as_ref(), words.size), (None, None));

    let (thread, blob) = (ThreadId::made_at(1), BlobId::made_at(1));
    let asks = |version, mime: &str, bytes: &[u8]| {
        let its = (mime.to_owned(), bytes.to_vec());
        let read = move || Ok::<_, ()>(Some(its.clone()));
        let media = media.clone();
        async move {
            let found = media.version(thread, blob, version, read).await;
            found.unwrap().here().unwrap()
        }
    };
    let still = asks(Version::Preview, MODEL, &model).await;
    assert_eq!((&*still.mime, still.is_original), ("image/png", false));
    let light = asks(Version::Light, MODEL, &model).await;
    assert_eq!((&*light.mime, light.is_original), (MODEL, false));
    assert!(light.bytes.len() < model.len());
    let same = asks(Version::Light, "text/plain", text.as_bytes()).await;
    assert!(same.is_original && same.bytes == text.as_bytes());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_a_card_shows_first_has_a_blur() {
    let picture = file(&noise(300, 200), ImageFormat::Png);
    let model = a_model(&picture);
    let its = |mime: &str, bytes: &[u8]| File {
        mime: mime.into(),
        data: Data::Base64(STANDARD.encode(bytes)),
        looks: Looks::default(),
    };
    let card = Card {
        name: "fox.blend".into(),
        preview: Some(its("image/png", &picture)),
        drawn: Some(Drawn {
            uri: "a://b".into(),
            file: its(MODEL, &model),
        }),
        original: Some(its("image/png", &picture)),
    };
    let app = |preview: Option<File>| Block::App {
        server: "blender".into(),
        leads: None,
        uri: "ui://a".into(),
        html: Data::Text(String::new()),
        domains: vec![],
        hosts: None,
        input: json!({}),
        result: json!({}),
        given: None,
        card: Some(Box::new(Card {
            preview,
            ..card.clone()
        })),
    };
    let mut model = resource(MODEL, &model);
    if let Block::Resource { card: its, .. } = &mut model {
        *its = Some(Box::new(Card {
            drawn: None,
            ..card.clone()
        }));
    }
    let mut content = [app(card.preview.clone()), app(None), model];
    let media = Media::new(Previews::in_memory());
    describe(&media, &mut content).await;
    let blurs = content.each_mut().map(|block| {
        let all = block.media_mut().into_iter();
        all.map(|part| {
            assert!(part.looks.mark.is_some());
            part.looks.thumbhash.is_some()
        })
        .collect::<Vec<_>>()
    });
    let [with_preview, without, model] = &blurs;
    assert_eq!(with_preview, &[true, false, false]);
    assert_eq!(without, &[false, false]);
    assert_eq!(model, &[false, true, false]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_message_never_waits_for_a_lighter_copy() {
    let media = Media::new(Previews::in_memory());
    let _busy = media.lightens.turn(For::WhoAsked).await;
    let mut content = [attached(&file(&noise(300, 200), ImageFormat::Png))];
    describe(&media, &mut content).await;
    assert!(content[0].shown().unwrap().2.thumbhash.is_some());
}
