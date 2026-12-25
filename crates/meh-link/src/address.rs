use url::{Host, Url};

pub const LARGEST_ANSWER: usize = 2 * 1024 * 1024;

pub fn read(url: &str) -> Result<Url, String> {
    Url::parse(url).map_err(|_| format!("{url} isn't an address"))
}

pub fn is_usual(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host(), Some(Host::Domain(_)))
}

pub fn answered_more_than(host: &str, most: usize) -> String {
    format!("{host} answered with more than {} MB", most / 1024 / 1024)
}
