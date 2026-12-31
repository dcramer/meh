use super::{
    tests::{FakeAcp, MockAdapter, SESSION, config_with_effort, pipe_pair},
    *,
};

#[tokio::test]
async fn large_catalog_probes_only_forty_other_models_and_keeps_refusals() {
    let (client, (r, w)) = pipe_pair();
    let mut acp = FakeAcp::new(r, w);
    let adapter = MockAdapter::new(vec![client]);
    assert_eq!(adapter.max_models(), 5_000);
    let open: wire::Open = serde_json::from_value(
        json!({"protocol": 2, "program": "/bin/mock", "keeps_in": "/tmp/kept"}),
    )
    .unwrap();
    let ctx = AccountContext::from(&open);
    let closers = Arc::new(CloserRegistry::default());
    let server = async {
        let init = acp.hears("initialize").await;
        acp.answer(
            &init,
            json!({"agentCapabilities": {"sessionCapabilities": {"close": {}}}}),
        )
        .await;
        let new = acp.hears("session/new").await;
        let mut options = config_with_effort("m449", "medium");
        let listed = [json!({"value": " "}), json!({"value": "m0"})]
            .into_iter()
            .chain((0..450).map(|i| json!({"value": format!("m{i}")})));
        options[0]["options"] = listed.collect();
        acp.answer(
            &new,
            json!({"sessionId": SESSION, "configOptions": options}),
        )
        .await;
        for i in 0..40 {
            let set = acp.hears("session/set_config_option").await;
            let model = format!("m{i}");
            assert_eq!(set["params"]["value"], model);
            if i == 0 {
                acp.refuse(&set, INTERNAL, "unavailable").await;
            } else {
                acp.answer(
                    &set,
                    json!({"configOptions": config_with_effort(&model, "high")}),
                )
                .await;
            }
        }
        let close = acp.hears("session/close").await;
        acp.answer(&close, json!({})).await;
    };
    let (models, ()) = tokio::join!(
        probe_models(adapter.as_ref(), &open, &ctx, &closers),
        server
    );
    let models = models.unwrap();
    assert_eq!(models.len(), 450);
    assert!(models[0].is_default);
    assert_eq!(models[0].id, "m449");
    assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
    assert_eq!(models[1].id, "m0");
    assert!(models[1].efforts.is_empty());
    assert_eq!(models[1].default_effort, None);
    assert_eq!(models[40].default_effort.as_deref(), Some("high"));
    assert!(
        models[41..]
            .iter()
            .all(|m| m.efforts.is_empty() && m.default_effort.is_none())
    );
}

#[tokio::test(start_paused = true)]
async fn effort_probes_share_a_deadline_and_keep_the_rest_of_the_catalog() {
    let ((r, w), (sr, sw)) = pipe_pair();
    let (peer, _incoming) = rpc::connect(r, w, None);
    let mut acp = FakeAcp::new(sr, sw);
    let mut options = config_with_effort("a", "medium");
    options[0]["options"] = ["b", "b", "", "c", "d", "e", "a"]
        .into_iter()
        .map(|id| json!({"value": id}))
        .collect();
    let opened = json!({"configOptions": options});
    let server = async {
        let first = acp.hears("session/set_config_option").await;
        assert_eq!(first["params"]["value"], "b");
        tokio::time::advance(Duration::from_secs(15)).await;
        acp.answer(
            &first,
            json!({"configOptions": config_with_effort("b", "high")}),
        )
        .await;
        let second = acp.hears("session/set_config_option").await;
        assert_eq!(second["params"]["value"], "c");
    };
    let start = tokio::time::Instant::now();
    let client = config_options::list_models(
        &peer,
        SESSION,
        &opened,
        4,
        40,
        config_options::RefusedModel::Keep,
    );
    let (models, ()) = tokio::join!(client, server);
    assert_eq!(start.elapsed(), Duration::from_secs(20));
    let models = models.unwrap();
    assert_eq!(models.len(), 4);
    assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
    assert_eq!(models[1].default_effort.as_deref(), Some("high"));
    assert!(models[2].efforts.is_empty());
    assert_eq!(models[3].id, "d");
    assert!(models[3].efforts.is_empty());
}

#[tokio::test]
async fn effort_probe_propagates_sign_in_required() {
    let ((r, w), (sr, sw)) = pipe_pair();
    let (peer, _incoming) = rpc::connect(r, w, None);
    let mut acp = FakeAcp::new(sr, sw);
    let opened = json!({"configOptions": config_with_effort("acme-1", "medium")});
    let server = async {
        let set = acp.hears("session/set_config_option").await;
        acp.refuse(&set, SIGN_IN_NEEDED, "signed out").await;
    };
    let client = config_options::list_models(
        &peer,
        SESSION,
        &opened,
        2,
        1,
        config_options::RefusedModel::Keep,
    );
    let (result, ()) = tokio::join!(client, server);
    assert!(matches!(result, Err(RpcError::Refused(SIGN_IN_NEEDED, ..))));
}
