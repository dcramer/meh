use super::ThreadLog;
use meh_link::{
    api::{
        AgentIsAt, Area, Button, Choice, Frame, Input, OnScreen, Open, Picture, Pointed, Said,
        screen::FollowScreen, threads::UseScreen,
    },
    pairing::Bytes,
};
use meh_proto::event::EventKind;

const BY: &str = "browser";
const ID: &str = "preview";
pub(super) const AT: u64 = 1;
const BUTTON: Area = Area {
    x: 20.,
    y: 754.,
    width: 292.,
    height: 64.,
};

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
            points: true,
            hovers: true,
            scrolls: true,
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
        ("back", "Back in the browser", "arrow-left"),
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
        ..Button::default()
    })
    .collect()
}

pub(super) fn frame(log: &ThreadLog, asked: &FollowScreen) -> Option<Frame> {
    let screen = open(log).all.pop()?;
    (screen.by == asked.by && screen.id == asked.id).then(|| Frame {
        picture: Picture::Still,
        is_whole: true,
        bytes: Bytes(include_bytes!("screen/preview.jpg").to_vec()),
        width: 480,
        height: 900,
        number: None,
    })
}

pub(super) fn agent(log: &ThreadLog, asked: &FollowScreen) -> Option<AgentIsAt> {
    frame(log, asked).filter(|_| asked.takes_agent)?;
    let (x, y) = (
        BUTTON.x + BUTTON.width * 0.75,
        BUTTON.y + BUTTON.height / 2.,
    );
    Some(AgentIsAt { x, y, clicks: 1 })
}

pub(super) fn answer(used: &UseScreen) -> Option<Said> {
    let there = Pointed {
        said: "link \"Download for Linux\"\nIn the page: main > a.primary".into(),
        area: Some(BUTTON),
        ..Pointed::default()
    };
    let is_on_it = |input: &Input| {
        let Input::Point { x, y, .. } = input else {
            return false;
        };
        let (across, down) = (x - BUTTON.x, y - BUTTON.y);
        (0. ..BUTTON.width).contains(&across) && (0. ..BUTTON.height).contains(&down)
    };
    let mut inputs = used.inputs.iter();
    inputs.any(is_on_it).then_some(Said::Pointed(there))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{Mock, Pacing, Scenario};
    use meh_proto::id::ThreadId;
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
        let screen = soon(screens.news.recv())
            .await
            .unwrap()
            .unwrap()
            .pop()
            .unwrap();
        let mut frames = link.follow_screen(FollowScreen {
            thread,
            by: screen.by,
            id: screen.id,
            takes_video: true,
            takes_agent: true,
            watch: None,
        });
        let mut agent = frames.agent();
        soon(agent.wait_for(Option::is_some)).await.unwrap();
        let (frame, _) = soon(frames.next()).await.unwrap();
        assert_eq!(frame.picture, Picture::Still);
        assert!(frame.is_whole);
        assert!(frame.bytes.0.starts_with(&[0xff, 0xd8]));
    }

    #[test]
    fn the_staging_preview_says_what_you_point_at_and_nothing_else() {
        let uses = |input| UseScreen {
            thread: ThreadId::made_at(1),
            by: BY.into(),
            id: ID.into(),
            inputs: vec![input],
            in_turn: None,
        };
        let point = |x, y| {
            uses(Input::Point {
                x,
                y,
                clicks: 1,
                over: false,
                boxed: true,
            })
        };
        let there = answer(&point(30., 760.)).unwrap().pointed();
        assert!(there.said.starts_with("link \"Download for Linux\"\n"));
        assert_eq!(answer(&point(1., 2.)), None);
        assert_eq!(answer(&uses(Input::Text { text: "a".into() })), None);
    }
}
