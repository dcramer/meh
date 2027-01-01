use super::{ReadText, SHEET, SkillDialog, Text};
use crate::{
    app_state::Status,
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    shell::Shell,
    ui::MarkdownReader,
};
use gpui_kit::*;
use meh_client_mock::Scenario;
use std::prelude::v1::test;

fn dialog(shell: &mut Shell) -> &mut SkillDialog {
    match &mut shell.over {
        Some(Overlay::Skill(dialog)) => dialog,
        _ => panic!("the skill is open"),
    }
}

fn list_of_sheet<'a>(shell: &mut Shell, cx: &'a App) -> &'a ListState {
    let Some(Ok(text)) = dialog(shell).texts.get(SHEET) else {
        panic!("its text is there");
    };
    text.reader.view.read(cx).list_state()
}

fn first_block(shell: &mut Shell, cx: &App) -> usize {
    list_of_sheet(shell, cx).logical_scroll_top().item_ix
}

fn is_ready(shell: &Shell, cx: &App) -> bool {
    matches!(&shell.over, Some(Overlay::Skill(dialog)) if dialog.is_ready(cx))
}

#[test]
fn a_requested_skill_gets_a_yes_only_while_its_open_file_is_drawn() {
    let name = "skill_dialog::tests::\
        a_requested_skill_gets_a_yes_only_while_its_open_file_is_drawn";
    runs_in_a_window(
        name,
        Scenario::Permissions,
        async move |shell, window, cx| {
            let does =
                |cx: &mut AsyncApp, does: &dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
                    let done = window.update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| does(shell, window, cx));
                    });
                    done.unwrap();
                };
            does(cx, &|shell, window, cx| {
                let index = &shell.hub.read(cx).index;
                let mut all = index.permissions.iter();
                let title = "Turn on release-notes from acme/skills?";
                let found = all.find(|(_, its)| its.title == title);
                let (thread, permission) = found.map(|(id, its)| (its.thread, *id)).unwrap();
                shell.review_permission(thread, permission, window, cx);
            });
            let gets_ready = async |cx: &mut AsyncApp| {
                until(cx, "its text", |cx| {
                    is_ready(shell.read(cx), cx).then_some(())
                })
                .await;
                draws(2, window, cx).await;
            };
            gets_ready(cx).await;

            does(cx, &|shell, _, cx| {
                let read = ReadText {
                    markdown: "Read the whole change once more.\n\n".repeat(2_000),
                    notices: vec![],
                };
                let text = Text::new(read, cx);
                let dialog = dialog(shell);
                dialog.texts.insert(SHEET.into(), Ok(text));
                assert!(!dialog.is_ready(cx), "a long text isn't drawn yet");
            });
            gets_ready(cx).await;

            let reader = |does: fn(&MarkdownReader, &mut App), cx: &mut AsyncApp| {
                let done = window.update(cx, |_, _, cx| {
                    shell.update(cx, |shell, cx| {
                        let Some(Ok(text)) = dialog(shell).texts.get(SHEET) else {
                            panic!("its text is there");
                        };
                        does(&text.reader, cx);
                    });
                });
                done.unwrap();
            };
            reader(|its, cx| its.scroll_to_line(3_001, cx), cx);
            draws(3, window, cx).await;
            let was_at = cx.update(|cx| shell.update(cx, |shell, cx| first_block(shell, cx)));
            assert_eq!(was_at, 1_500, "its line is at the top");
            reader(|its, cx| its.scroll_to_line(9_000, cx), cx);
            draws(3, window, cx).await;
            does(cx, &|shell, _, cx| {
                let at = first_block(shell, cx);
                assert!(at > 1_900, "a line past the end shows the end, not {at}");
            });
            reader(|its, cx| its.scroll_to_line(3_001, cx), cx);
            draws(3, window, cx).await;
            reader(
                |its, cx| its.set_text(&"Another one.\n\n".repeat(1_800), cx),
                cx,
            );
            gets_ready(cx).await;
            does(cx, &|shell, _, cx| {
                assert_eq!(first_block(shell, cx), was_at, "a new text stays in place");
            });
            reader(
                |its, cx| its.set_text(&"- One of a long list.\n".repeat(900), cx),
                cx,
            );
            reader(|its, cx| its.scroll_to_line(601, cx), cx);
            gets_ready(cx).await;
            draws(4, window, cx).await;
            let (into_list, height) = cx.update(|cx| {
                shell.update(cx, |shell, cx| {
                    let list = list_of_sheet(shell, cx);
                    assert_eq!(list.item_count(), 1);
                    let height = list.bounds_for_item(0).unwrap().size.height;
                    (list.logical_scroll_top().offset_in_item, height)
                })
            });
            let line = height / 900.;
            assert!(
                (into_list - line * 600.).abs() < line,
                "a line far into a list is at the top: {into_list:?} of {height:?}"
            );
            reader(|its, cx| its.scroll_to_top(cx), cx);
            draws(1, window, cx).await;
            does(cx, &|shell, _, cx| assert_eq!(first_block(shell, cx), 0));

            let script = "scripts/run.sh";
            does(cx, &|shell, window, cx| {
                shell.open_skill_file(script, window, cx);
                let dialog = dialog(shell);
                assert!(!dialog.is_ready(cx), "the script is on its way");
                assert!(dialog.confirmation.just_opened());
            });
            gets_ready(cx).await;
            does(cx, &|shell, _, cx| {
                let dialog = dialog(shell);
                dialog.texts.insert(script.into(), Err("gone".into()));
                assert!(!dialog.is_ready(cx), "the script can't be read");
            });

            let becomes = |status: Status, cx: &mut AsyncApp| {
                does(cx, &move |shell, _, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.status = status.clone();
                        cx.notify();
                    });
                });
            };
            becomes(Status::Connecting, cx);
            draws(2, window, cx).await;
            does(cx, &|shell, window, cx| {
                let dialog = dialog(shell);
                dialog.whole = None;
                let read = dialog.read;
                shell.skill_was_read(read, Err("late".into()), window, cx);
            });
            becomes(Status::Online, cx);
            gets_ready(cx).await;
        },
    );
}
