use crate::{Receiver, Uuid, environment, outbox::post, release};
use meh_version::{BuildNumber, Version};
use sentry::{
    Envelope,
    protocol::{EnvelopeItem, Map, Metric, MetricType, TraceId, Value},
};
use std::time::SystemTime;

const NAME: &str = "meh.install";

pub async fn report_install(install: Uuid) -> Result<(), String> {
    match Receiver::ours() {
        Some(receiver) => send(&receiver, install).await,
        None => Ok(()),
    }
}

async fn send(receiver: &Receiver, install: Uuid) -> Result<(), String> {
    post(receiver, counted(install)?).await
}

fn counted(install: Uuid) -> Result<Vec<u8>, String> {
    let about: [(&str, Value); 5] = [
        ("user.id", install.to_string().into()),
        ("sentry.release", release().into()),
        ("sentry.environment", environment().into()),
        ("meh.version", Version::own().without_its_build().into()),
        ("meh.build", BuildNumber::own().get().into()),
    ];
    let metric = Metric {
        r#type: MetricType::Counter,
        name: NAME.into(),
        value: 1.0,
        timestamp: SystemTime::now(),
        trace_id: TraceId::default(),
        span_id: None,
        unit: None,
        attributes: about
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect::<Map<_, _>>(),
    };
    let mut written = vec![];
    Envelope::from(EnvelopeItem::from(vec![metric]))
        .to_writer(&mut written)
        .map_err(|error| error.to_string())?;
    Ok(written)
}

#[cfg(test)]
#[path = "../tests/shared/receiver.rs"]
mod receiver;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[tokio::test]
    async fn it_goes_to_the_built_in_address_and_says_when_it_couldnt() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (port, told) = receiver::receiver();
        let install = Uuid::from_u128(7);
        assert_eq!(report_install(install).await, Ok(()));
        crate::testing::build_in(&format!("http://key@127.0.0.1:{port}/7"));
        assert_eq!(report_install(install).await, Ok(()));
        let heard = meh_testing::next_from(&told);
        assert!(heard.starts_with("POST /api/7/envelope/"), "{heard}");
        assert!(heard.contains("meh.install"), "{heard}");
        assert!(heard.contains(&install.to_string()), "{heard}");
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let nobody = closed.local_addr().unwrap().port();
        drop(closed);
        let nobody = Receiver::at(&format!("http://key@127.0.0.1:{nobody}/7")).unwrap();
        let lost = send(&nobody, install).await;
        assert!(lost.unwrap_err().starts_with("Couldn't reach"));
    }

    #[test]
    fn it_says_which_install_runs_which_version_and_nothing_else() {
        let sent = String::from_utf8(counted(Uuid::from_u128(7)).unwrap()).unwrap();
        let lines = sent.lines().map(|line| serde_json::from_str(line).unwrap());
        let [about, head, mut body]: [Value; 3] = lines.collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(about, json!({}));
        assert_eq!(head["type"], "trace_metric");
        let metric = body["items"][0].as_object_mut().unwrap();
        let another = String::from_utf8(counted(Uuid::from_u128(7)).unwrap()).unwrap();
        let trace = metric.remove("trace_id").unwrap();
        assert!(!another.contains(trace.as_str().unwrap()));
        assert!(metric.remove("timestamp").unwrap().is_number());
        let text = |value: &str| json!({"value": value, "type": "string"});
        let only = json!({"items": [{
            "type": "counter",
            "name": "meh.install",
            "value": 1.0,
            "attributes": {
                "user.id": text("00000000-0000-0000-0000-000000000007"),
                "sentry.release": text(&release()),
                "sentry.environment": text("development"),
                "meh.version": text(&Version::own().without_its_build()),
                "meh.build": {"value": BuildNumber::own().get(), "type": "integer"},
            },
        }]});
        assert_eq!(body, only);
    }
}
