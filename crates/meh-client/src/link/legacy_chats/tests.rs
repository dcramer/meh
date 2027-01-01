use super::*;
use crate::{
    client_state::{ClientState, Stores},
    link::stub_gateway::Says,
    sidebar::tests::Bench,
};
use meh_link::api::{
    Endpoint, News, SkillsThere,
    devices::GetLoad,
    notifications::ListNotifications,
    settings::Change,
    skills::{GetChatSkills, GetProjectSkills, On},
    threads::{GetThread, ListArchived},
    usage::GetUsage,
};
use meh_proto::id::{ProfileId, ThreadId};
use serde_json::json;

#[tokio::test]
async fn an_older_gateway_sees_project_filters_and_returns_chats_everywhere() {
    let mut bench = Bench::new();
    let chat = bench.chats_in(Some("Work"));
    let thread = bench.chat(chat, "Compare");
    let device = bench.worker;
    let mut old = bench.index;
    old.chats_to_projects();
    let listed = &old.threads[&thread];
    let says = Arc::<Says>::default();
    let link = says.link();
    says.will_say(Ok(json!(old)));
    let index = link.index().await.unwrap();
    assert!(!index.knows_chats);
    assert!(index.state.chats.contains_key(&chat));
    assert!(!index.state.projects.contains_key(&chat.as_project()));
    assert_eq!(index.threads[&thread].target, chat.into());
    let link = link.clone();

    says.will_say(Ok(json!({"threads": old.threads})));
    let one = GetThread {
        thread,
        knows_spaces: true,
        knows_chats: true,
    };
    assert_eq!(
        link.ask(one).await.unwrap().threads[&thread].target,
        chat.into()
    );
    let mut row = json!(listed);
    row["thread"] = json!(thread);
    says.will_say(Ok(json!({"items":[row]})));
    let list = ListThreads {
        chat: Some(chat),
        knows_chats: true,
        ..Default::default()
    };
    assert_eq!(
        link.ask(list).await.unwrap().items[0].listed.target,
        chat.into()
    );

    says.will_say(Ok(json!({"threads":old.threads})));
    let titles = SearchTitles {
        words: "Compare".into(),
        project: None,
        chat: Some(chat),
        limit: None,
        knows_spaces: true,
        knows_chats: true,
    };
    assert_eq!(
        link.ask(titles).await.unwrap().threads[&thread].target,
        chat.into()
    );
    says.will_say(Ok(
        json!({"search":"hits","worker":device,"threads":old.threads,"hits":[]}),
    ));
    let search = SearchThreads {
        words: "Compare".into(),
        file: None,
        project: None,
        chat: Some(chat),
        space: None,
        kind: None,
        knows_spaces: true,
        knows_chats: true,
    };
    let mut stream = link.search(search);
    let Results::Hits { threads, .. } = stream.news.recv().await.unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(threads[&thread].target, chat.into());

    says.will_say(Ok(
        json!({"threads":[{"thread":thread, "project":chat,"title":"Compare","archived_at_ms":4}]}),
    ));
    let archived =
        serde_json::from_value::<ListArchived>(json!({"device":device,"knows_chats":true}))
            .unwrap();
    assert_eq!(
        link.ask(archived).await.unwrap().threads[0].target,
        chat.into()
    );
    let hidden = json!({"items":[], "not_on_the_list": old.threads});
    says.will_say(Ok(hidden.clone()));
    let load = GetLoad {
        device,
        knows_spaces: true,
        knows_chats: true,
    };
    assert_eq!(
        link.ask(load).await.unwrap().not_on_the_list[&thread].target,
        chat.into()
    );
    says.will_say(Ok(hidden));
    let page = ListNotifications {
        knows_chats: true,
        ..Default::default()
    };
    assert_eq!(
        link.ask(page).await.unwrap().not_on_the_list[&thread].target,
        chat.into()
    );

    says.will_say(Ok(json!({"used":[{"since_ms":1,"thread":thread,"project":chat,"profile":listed.summary.profile,
        "usage":{"input":1,"output":2,"cache_read":0,"cache_write":0}}]})));
    let usage: GetUsage = serde_json::from_value(json!({"since":"1","knows_chats":true})).unwrap();
    assert_eq!(link.ask(usage).await.unwrap().used[0].target, chat.into());
    says.will_say(Ok(json!({"part_counts":{"projects":2},"projects":[
        {"id":chat, "name":"Chats in Work","amounts":{"tokens":42}},{"id":bench.project,"amounts":{}}]})));
    let activity: GetActivity =
        serde_json::from_value(json!({"since":"1","chat":chat,"knows_chats":true})).unwrap();
    let answer = link.ask(activity).await.unwrap();
    assert_eq!(
        (answer.part_counts.projects, answer.part_counts.chats),
        (1, 1)
    );
    assert_eq!(answer.projects[0].id, bench.project);
    assert_eq!(answer.chats[0].id, chat);
    assert_eq!(answer.chats[0].amounts.tokens, 42);
    let requests = says.asked_for();
    for endpoint in [
        ListThreads::NAME,
        SearchTitles::NAME,
        SearchThreads::NAME,
        GetActivity::NAME,
    ] {
        let body = &requests
            .iter()
            .find(|(name, _)| *name == endpoint)
            .unwrap()
            .1;
        assert_eq!(body["project"], json!(chat), "{endpoint}");
        assert!(body.get("chat").is_none(), "{endpoint}");
    }
}

#[expect(clippy::disallowed_methods, reason = "it checks the request itself")]
#[tokio::test]
async fn starts_choices_and_skills_follow_the_live_gateways_capability() {
    let mut bench = Bench::new();
    let chat = bench.chats_in(None);
    let profile = ProfileId::made_at(1);
    let thread = ThreadId::made_at(1);
    let start: StartThread = serde_json::from_value(json!({
        "id":thread, "chat":chat, "profile":profile,"on":{"on":"anywhere"},
        "choice":{"model":"m"}, "content":[]
    }))
    .unwrap();
    let (mut board, _events) = ClientState::new(Stores::memory());
    let says = Arc::<Says>::default();
    let link = says.link();
    board.connects(link.clone());
    for knows_chats in [false, true, false] {
        let mut index = bench.index.clone();
        index.knows_chats = true;
        if !knows_chats {
            index.chats_to_projects();
        }
        board.hears(News::All {
            index: Box::new(index),
        });
        assert!(board.index.state.chats.contains_key(&chat));
        assert!(!board.index.state.projects.contains_key(&chat.as_project()));
        says.will_say(Ok(json!({"thread":thread})));
        link.tell(start.clone()).await.unwrap();
        says.will_say(Ok(json!(SkillsThere::default())));
        let skills = GetChatSkills {
            chat,
            profile,
            on: On(meh_link::shared::Where::Anywhere),
            wait: true,
        };
        link.ask(skills).await.unwrap();
        let choice = Change::ChatChoice {
            chat,
            by: "notes".into(),
            choice: Some(json!("Work")),
        };
        says.will_say(Ok(json!(null)));
        crate::settings::Wanted::Changes(vec![choice])
            .send(&link)
            .await
            .unwrap();
        let requests = says.asked_for();
        let target = if knows_chats { "chat" } else { "project" };
        assert_eq!(requests[0].1[target], json!(chat));
        let name = if knows_chats {
            GetChatSkills::NAME
        } else {
            GetProjectSkills::NAME
        };
        assert_eq!(
            requests[1],
            (
                name,
                json!({(target):chat,"profile":profile,"on":"anywhere","wait":true})
            )
        );
        let settings: ChangeSettings = serde_json::from_value(requests[2].1.clone()).unwrap();
        let expected = if knows_chats {
            Change::ChatChoice {
                chat,
                by: "notes".into(),
                choice: Some(json!("Work")),
            }
        } else {
            Change::ProjectChoice {
                project: chat.as_project(),
                by: "notes".into(),
                choice: Some(json!("Work")),
            }
        };
        assert_eq!(settings.changes, [expected]);
        if knows_chats {
            board.reaches();
            says.will_say(Ok(json!({"thread":thread})));
            link.tell(start.clone()).await.unwrap();
            assert_eq!(says.asked_for()[0].1["project"], json!(chat));
        } else {
            board.is_cut_off();
        }
        assert!(!link.chats.knows_chats());
    }
}

#[test]
fn a_chat_announced_after_its_first_thread_resolves_on_state_news() {
    let mut bench = Bench::new();
    let chat = bench.chats_in(Some("Work"));
    let thread = bench.chat(chat, "Today");
    bench.index.chats_to_projects();
    let (mut board, _events) = ClientState::new(Stores::memory());
    board.hears(News::Thread {
        thread,
        listed: Box::new(bench.index.threads[&thread].clone()),
    });
    board.hears(News::State {
        state: Box::new(bench.index.state),
        questions: vec![],
        may_answer: Default::default(),
        views: None,
    });
    assert_eq!(board.index.threads[&thread].target, chat.into());
    assert!(!board.index.state.projects.contains_key(&chat.as_project()));
    assert_eq!(
        board.index.state.chats[&chat].group.as_deref(),
        Some("Work")
    );
}
