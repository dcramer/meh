use crate::gateway::{Gateway, View};
use meh_daemon_common::http_stream::ActivityTracker;
use meh_proto::id::DeviceId;
use std::time::Duration;
use tokio::sync::watch;

pub const CHANGED: &str = "that changed in meh while this ran. Run it again";
const QUIET_FOR: Duration = Duration::from_secs(30 * 60);

pub async fn once_it_may_not(
    gateway: Gateway,
    worker: DeviceId,
    mut until_out: Option<watch::Receiver<()>>,
    activity: ActivityTracker,
    may: impl Fn(&View) -> Result<(), String>,
) -> String {
    let mut who_may = gateway.with(|core| core.view().hears_who_may());
    let may_not = async {
        loop {
            if let Err(why) = gateway.with(|core| may(&core.view())) {
                return why;
            }
            if who_may.changed().await.is_err() {
                return CHANGED.to_owned();
            }
        }
    };
    let is_out = async {
        match &mut until_out {
            Some(until_out) => drop(until_out.changed().await),
            None => std::future::pending().await,
        }
        gateway.why_its_out(worker).to_string()
    };
    tokio::select! {
        why = may_not => why,
        why = is_out => why,
        () = activity.wait_idle(QUIET_FOR) => "nothing came through for too long".to_owned(),
    }
}
