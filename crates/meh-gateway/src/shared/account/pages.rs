use reqwest::header::{HeaderMap, LINK};
use url::Url;

pub fn next(headers: &HeaderMap, at: &Url) -> Option<Url> {
    let links = headers.get_all(LINK).iter();
    let links = links.filter_map(|its| its.to_str().ok());
    links.flat_map(each).find_map(|(to, about)| {
        let says = |name: &str| {
            about.split(';').find_map(|part| {
                let (its, value) = part.split_once('=')?;
                let is_it = its.trim().eq_ignore_ascii_case(name);
                is_it.then(|| value.trim().trim_matches('"'))
            })
        };
        let is_next = says("rel")?.split(' ').any(|rel| rel == "next");
        let is_empty = says("results") == Some("false");
        (is_next && !is_empty).then(|| at.join(to).ok())?
    })
}

fn each(all: &str) -> Vec<(&str, &str)> {
    let mut found = vec![];
    let mut rest = all;
    while let Some((_, after)) = rest.split_once('<') {
        let Some((to, after)) = after.split_once('>') else {
            break;
        };
        let ends = after.find(",<").or_else(|| after.find(", <"));
        let ends = ends.unwrap_or(after.len());
        found.push((to, &after[..ends]));
        rest = &after[ends..];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    fn leads_to(links: &[&str]) -> Option<String> {
        let at = Url::parse("https://acme.dev/things").unwrap();
        let mut headers = HeaderMap::new();
        for link in links {
            headers.append(LINK, HeaderValue::from_str(link).unwrap());
        }
        next(&headers, &at).map(String::from)
    }

    #[test]
    fn the_next_page_is_the_one_the_service_names() {
        let sentrys = |more: bool| {
            format!(
                "<https://acme.dev/things?&cursor=0:0:1>; rel=\"previous\"; results=\"false\"; \
                 cursor=\"0:0:1\", <https://acme.dev/things?&cursor=0:100:0>; rel=\"next\"; \
                 results=\"{more}\"; cursor=\"0:100:0\""
            )
        };
        let next = "https://acme.dev/things?&cursor=0:100:0";
        assert_eq!(leads_to(&[&sentrys(true)]).as_deref(), Some(next));
        assert_eq!(leads_to(&[&sentrys(false)]), None);
        for link in [
            "</things?page=2>; rel=next",
            "<?page=2>;rel=\"last next\"",
            "<https://acme.dev/things?page=1>; rel=\"first\",<https://acme.dev/things?page=2>; REL=\"next\"",
        ] {
            let next = "https://acme.dev/things?page=2";
            assert_eq!(leads_to(&[link]).as_deref(), Some(next), "{link}");
        }
        let both = ["</style.css>; rel=preload", "</2>; rel=\"next\""];
        assert_eq!(leads_to(&both).as_deref(), Some("https://acme.dev/2"));
        for none in ["", "<", "</2>", "</2>; rel=\"prev\"", "next"] {
            assert_eq!(leads_to(&[none]), None, "{none}");
        }
    }
}
