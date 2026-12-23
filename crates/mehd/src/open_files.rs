use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

const MOST_ON_A_MAC: u64 = 10_240;

pub fn lets_a_mac_open_enough() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let limit = getrlimit(Resource::Nofile);
    let most = limit
        .maximum
        .map_or(MOST_ON_A_MAC, |most| most.min(MOST_ON_A_MAC));
    if limit.current.is_some_and(|current| current < most) {
        let current = Some(most);
        let _ = setrlimit(Resource::Nofile, Rlimit { current, ..limit });
    }
}
