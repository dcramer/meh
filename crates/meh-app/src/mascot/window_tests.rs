use super::{ASLEEP, Mascot};
use crate::linux::mock_shell::{draws, runs_in_a_window, until};
use gpui_kit::*;
use meh_client_mock::Scenario;
use std::prelude::v1::test;

#[test]
fn the_face_rises_once_there_is_room_and_then_holds_still() {
    let name = "mascot::window_tests::the_face_rises_once_there_is_room_and_then_holds_still";
    runs_in_a_window(name, Scenario::default(), async |_, _, cx| {
        let bounds = Bounds::new(Point::default(), size(px(800.), px(560.)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let opened = cx.open_window(options, |_, cx| cx.new(|_| Mascot::on_horizon()));
        let window = opened.await.unwrap();
        let face = window.entity(cx).unwrap();
        draws(2, window.into(), cx).await;
        face.read_with(cx, |face, _| {
            assert!(face.drawn.is_none(), "there's no room for it");
            assert!(face.next_frame.is_none(), "it asks for frames nobody sees");
            assert!(face.falling_asleep.is_some());
        });
        window
            .update(cx, |face, _, cx| {
                face.target = ASLEEP;
                cx.notify();
            })
            .unwrap();
        draws(1, window.into(), cx).await;
        face.read_with(cx, |face, _| {
            assert!(face.eyes == ASLEEP && face.next_frame.is_none());
        });

        let _ = window.update(cx, |_, window, _| window.resize(size(px(800.), px(800.))));
        let risen = face.clone();
        until(cx, "the face", |cx| risen.read(cx).rises_since.map(|_| ())).await;
        until(cx, "the end of its rise", |cx| {
            let face = risen.read(cx);
            (face.rises_since.is_none() && face.next_frame.is_none()).then_some(())
        })
        .await;
        face.read_with(cx, |face, _| {
            assert!(face.drawn.is_some());
        });
    });
}
