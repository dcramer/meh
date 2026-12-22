use super::ThreadLog;
use meh_link::{
    api::{Button, Choice, Frame, OnScreen, Open, Picture, screen::FollowScreen},
    pairing::Bytes,
};
use meh_proto::event::EventKind;

const BY: &str = "browser";
const ID: &str = "preview";
pub(super) const AT: u64 = 1;

pub(super) fn preview() -> EventKind {
    EventKind::ScreenUsed {
        by: BY.into(),
        id: ID.into(),
        title: "meh".into(),
        about: "Browser".into(),
        content: vec![],
    }
}

pub(super) fn open(log: &ThreadLog) -> Open {
    let screen = log.events.iter().find_map(|event| match &event.kind {
        EventKind::ScreenUsed {
            by,
            id,
            title,
            about,
            ..
        } if by == BY && id == ID => Some(OnScreen {
            by: by.clone(),
            id: id.clone(),
            title: title.clone(),
            about: about.clone(),
            address: Some("http://localhost:4321/".into()),
            icon: "globe".into(),
            buttons: buttons(),
            takes_turns: true,
            ..OnScreen::default()
        }),
        _ => None,
    });
    Open {
        at: AT,
        all: screen.into_iter().collect(),
    }
}

fn buttons() -> Vec<Button> {
    [
        ("back", "Back", "arrow-left"),
        ("forward", "Forward", "arrow-right"),
        ("reload", "Reload", "refresh-cw"),
        ("size", "Screen size", "smartphone"),
    ]
    .into_iter()
    .map(|(id, name, icon)| Button {
        id: id.into(),
        name: name.into(),
        icon: icon.into(),
        choices: if id == "size" {
            ["Phone", "Tablet", "Desktop"]
                .map(|name| Choice {
                    id: name.to_lowercase(),
                    name: name.into(),
                    say: None,
                })
                .to_vec()
        } else {
            vec![]
        },
        say: None,
    })
    .collect()
}

pub(super) fn frame(log: &ThreadLog, asked: &FollowScreen) -> Option<Frame> {
    let screen = open(log).all.pop()?;
    (screen.by == asked.by && screen.id == asked.id).then(|| Frame {
        picture: Picture::Jpeg,
        is_whole: true,
        bytes: Bytes(include_bytes!("screen/preview.jpg").to_vec()),
        width: 480,
        height: 900,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{Mock, Pacing, Scenario};
    use meh_testing::soon;
    use tokio::runtime::Handle;

    #[tokio::test]
    async fn the_staging_preview_shows_a_picture_even_if_the_app_takes_video() {
        let mock = Mock::new(Scenario::Typical, Pacing::Instant);
        let link = mock.link(Handle::current());
        let thread = mock
            .threads()
            .into_iter()
            .find(|id| !open(mock.lock().log(*id).unwrap()).all.is_empty())
            .unwrap();
        let mut screens = link.follow_screens(thread);
        let screen = soon(screens.news.recv()).await.unwrap().pop().unwrap();
        let mut frames = link.follow_screen(FollowScreen {
            thread,
            by: screen.by,
            id: screen.id,
            takes_video: true,
        });
        let frame = soon(frames.next()).await.unwrap();
        assert_eq!(frame.picture, Picture::Jpeg);
        assert!(frame.is_whole);
        assert!(frame.bytes.0.starts_with(&[0xff, 0xd8]));
    }
}
