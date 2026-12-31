use meh_link::oauth_callback::PATH;
use serde_json::{Value, json};

pub const NOT_OPEN: &str = "that sign-in isn't open any more. Start again";

pub fn comes_back_to_this_device(redirect: &str) -> bool {
    let port = redirect.strip_prefix("http://127.0.0.1:");
    let port = port.and_then(|rest| rest.strip_suffix(PATH));
    port.is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port > 0))
}

pub fn client_metadata(redirects: &[&str]) -> Value {
    json!({
        "client_name": "meh",
        "client_uri": "https://meh.tools",
        "application_type": "native",
        "redirect_uris": redirects,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    })
}

pub fn form(fields: &[(&str, &str)]) -> String {
    let mut all = url::form_urlencoded::Serializer::new(String::new());
    all.extend_pairs(fields).finish()
}
