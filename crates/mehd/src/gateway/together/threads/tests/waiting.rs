use super::*;

impl Home {
    fn held(&self) -> Vec<String> {
        let index = self.gateway.index();
        let its = index.held_messages.get(&self.start.id).into_iter();
        let its = its.flatten().flat_map(|its| its.content.clone());
        its.map(|block| match block {
            Block::Text { text, .. } => text,
            other => panic!("{other:?}"),
        })
        .collect()
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_its_device_may_have_got_waits_for_it_and_goes_again() {
    let mut home = Home::new();
    home.lists();
    home.works();
    let writing = tokio::spawn(home.writes(None));
    home.near.is_asked(message(*WRITTEN)).await;
    home.is_off();
    writing.await.unwrap().unwrap();
    assert_eq!(home.held(), ["Look again"]);
    home.comes_back_with(&[(home.start.id, home.its())]);
    let order = home.near.is_asked(message(*WRITTEN)).await;
    home.near.answers(&home.gateway, order, &None::<Value>);
    let held = async || home.held();
    meh_testing::until(held, Vec::is_empty).await;
}

#[tokio::test(start_paused = true)]
async fn a_message_isnt_kept_for_a_device_that_would_get_it_twice() {
    let mut home = Home::new();
    home.is_not_updated();
    let writing = tokio::spawn(home.writes(None));
    home.near.is_asked(message(*WRITTEN)).await;
    home.is_off();
    let lost = writing.await.unwrap().unwrap_err();
    assert!(matches!(lost, GatewayError::CutOff(_)), "{lost}");
    assert!(home.held().is_empty());
}
