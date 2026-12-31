mod browser;
mod commit;
mod device;
mod http;
mod refresh;
mod revocation;
pub(super) mod session;
mod sign_in;

pub(in super::super) use refresh::wait_in_flight;
pub(super) use refresh::{forget_keys, refresh_single_flight};
pub use refresh::{keep_unsaved, renew_now};
pub use session::token_to_lend;
pub(super) use session::{current_access, is_oauth_key, secret_matches};
pub(in super::super) use sign_in::forget_devices;
pub use sign_in::{end, finish, start};

use crate::{
    View,
    base::{secrets::EndingId, work::Every},
};
use meh_proto::id::KeyId;
use refresh::{RefreshGate, Unsaved, want_refreshes};
use revocation::want_revocations;
use session::sync_expired;
use sign_in::{ActiveRun, want_flows};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::Duration,
};
use tokio::sync::Notify;

const JOB_LIMIT: Duration = Duration::from_secs(2 * 60);
const JOB_EVERY: Every = Every::always(Duration::from_secs(60 * 60));

#[derive(Clone, Debug, Default)]
pub(in super::super) struct OAuthState {
    next_run: u64,
    runs: BTreeMap<u64, ActiveRun>,
    terminal_runs: BTreeMap<u64, u64>,
    unsaved: BTreeMap<KeyId, Unsaved>,
    refresh_gates: Arc<Mutex<BTreeMap<KeyId, Arc<tokio::sync::Mutex<RefreshGate>>>>>,
    refused_woken: Arc<Mutex<BTreeMap<KeyId, String>>>,
    in_flight_grants: Arc<Mutex<BTreeSet<EndingId>>>,
    in_flight_refreshes: Arc<(AtomicUsize, Notify)>,
}

impl OAuthState {
    pub(super) fn unsaved_keys(&self) -> impl Iterator<Item = &KeyId> {
        self.unsaved.keys()
    }
}

impl PartialEq for OAuthState {
    fn eq(&self, other: &Self) -> bool {
        self.next_run == other.next_run && self.unsaved == other.unsaved
    }
}

pub(in super::super) fn follow(view: &mut View) {
    sync_expired(view);
    want_flows(view);
    want_refreshes(view);
    want_revocations(view);
}
