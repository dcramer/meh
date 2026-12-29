use meh_link::{client::Client, listen::addresses};
use std::time::{Duration, SystemTime};

const GLANCE: Duration = Duration::from_secs(5);
const ASLEEP: Duration = Duration::from_secs(15);

pub async fn watch(client: Client) {
    let (mut at, mut was) = (SystemTime::now(), addresses(&[], 0));
    loop {
        tokio::time::sleep(GLANCE).await;
        let (now, here) = (SystemTime::now(), addresses(&[], 0));
        let slept = now.duration_since(at).is_ok_and(|since| since > ASLEEP);
        if slept || here != was {
            let client = client.clone();
            tokio::spawn(async move { client.look_again().await });
        }
        (at, was) = (now, here);
    }
}
