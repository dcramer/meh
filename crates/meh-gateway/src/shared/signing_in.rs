use meh_link::oauth_callback::PATH;

pub const NOT_OPEN: &str = "that sign-in isn't open any more. Start again";

pub fn comes_back_to_this_device(redirect: &str) -> bool {
    let port = redirect.strip_prefix("http://127.0.0.1:");
    let port = port.and_then(|rest| rest.strip_suffix(PATH));
    port.is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port > 0))
}

pub fn form(fields: &[(&str, &str)]) -> String {
    let mut all = url::form_urlencoded::Serializer::new(String::new());
    all.extend_pairs(fields).finish()
}
