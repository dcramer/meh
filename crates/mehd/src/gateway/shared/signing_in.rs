use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::coming_back::PATH;

pub const NOT_OPEN: &str = "that sign-in isn't open any more. Start again";

pub fn random() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub fn comes_back_to_this_device(redirect: &str) -> bool {
    let port = redirect.strip_prefix("http://127.0.0.1:");
    let port = port.and_then(|rest| rest.strip_suffix(PATH));
    port.is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port > 0))
}
