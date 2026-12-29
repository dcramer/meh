use super::*;

fn names(look_up: impl Fn(&str) -> Vec<&'static str> + Send + Sync + 'static) -> LookUp {
    Arc::new(move |name| {
        let found = look_up(&name).into_iter().map(|at| at.parse().unwrap());
        let found = found.collect();
        Box::pin(async move { Ok(found) })
    })
}

fn far_away(look_up: LookUp) -> PublicDnsResolver {
    PublicDnsResolver::of(look_up, |_| false, None)
}

async fn led_to(names: &PublicDnsResolver, name: &str) -> Vec<String> {
    let found = names.resolve(name.parse().unwrap()).await;
    let found = found.map(|all| all.map(|at| at.to_string()).collect());
    found.unwrap_or_default()
}

#[tokio::test]
async fn only_public_addresses_of_a_name_are_left() {
    let mixed = names(|name| match name {
        "both.example" => vec![
            "10.0.0.5",
            "8.8.8.8",
            "::ffff:8.8.4.4",
            "2606:4700::1",
            "fd00::1",
        ],
        "out.example" => vec!["8.8.8.8", "1.1.1.1"],
        "home.example" => vec!["192.168.1.1", "100.100.1.1", "::1", "fe80::1"],
        _ => vec![],
    });
    let mut names = far_away(mixed);
    let both = led_to(&names, "both.example").await;
    assert_eq!(both, ["8.8.8.8:443", "[2606:4700::1]:443"]);
    assert!(led_to(&names, "home.example").await.is_empty());
    assert!(led_to(&names, "gone.example").await.is_empty());
    names.is_nearby = |address| address.is_ipv6();
    assert!(!names.only_leads_out("both.example").await);
    assert!(!names.only_leads_out("home.example").await);
    assert!(!names.only_leads_out("gone.example").await);
    assert!(names.only_leads_out("out.example").await);
    assert!(!names.is_public("both.example").await.unwrap());
    assert!(names.is_public("out.example").await.unwrap());
    names.is_public("gone.example").await.unwrap_err();
    let both = led_to(&names, "both.example").await;
    assert_eq!(both, ["8.8.8.8:443"], "the other is on its own network");
}

#[tokio::test]
async fn an_address_that_is_translated_to_one_at_home_is_left() {
    let of = |translated: &'static str| {
        far_away(names(move |name| match name {
            "ipv4only.arpa" => vec!["192.0.0.170", translated],
            _ => vec![
                "8.8.8.8",
                "2a02:8070::10.0.0.5",
                "2a02:8070::8.8.4.4",
                "2606:4700::1",
            ],
        }))
    };
    let found = led_to(&of("2a02:8070::192.0.0.170"), "acme.dev").await;
    let public = [
        "8.8.8.8:443",
        "[2a02:8070::808:404]:443",
        "[2606:4700::1]:443",
    ];
    assert_eq!(found, public);
    let found = led_to(&of("192.0.0.171"), "acme.dev").await;
    assert_eq!(found.len(), 4, "nothing is translated here");
    let silent: LookUp = Arc::new(|name| {
        Box::pin(async move {
            match name.as_str() {
                "ipv4only.arpa" => Err(io::Error::other("no answer")),
                _ => Ok(["8.8.8.8", "2606:4700::1"]
                    .map(|at| at.parse().unwrap())
                    .into()),
            }
        })
    });
    let found = led_to(&far_away(silent), "acme.dev").await;
    assert_eq!(found, ["8.8.8.8:443"], "nobody can say what the other is");
}

#[tokio::test]
async fn an_address_that_is_translated_to_this_network_is_left() {
    let mut names = far_away(names(|name| match name {
        "ipv4only.arpa" => vec!["2a02:8070::192.0.0.170"],
        _ => vec!["2a02:8070::8.8.4.4", "2a02:8070::8.8.8.8"],
    }));
    names.is_nearby = |address| address == IpAddr::from([8, 8, 4, 4]);
    let found = led_to(&names, "acme.dev").await;
    assert_eq!(found, ["[2a02:8070::808:808]:443"]);
}

#[tokio::test]
async fn a_name_that_only_leads_out_is_looked_up_once() {
    let looked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let looks = looked.clone();
    let names = far_away(names(move |_| {
        looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        vec!["8.8.8.8"]
    }));
    assert!(names.only_leads_out("acme.dev").await);
    assert_eq!(looked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn only_the_usual_port_of_a_public_address_will_do() {
    let names = far_away(names(|_| vec![]));
    let lets = |at: &str| names.lets(at.parse().unwrap());
    assert!(lets("8.8.8.8:443") && lets("[2606:4700::1]:443"));
    assert!(!lets("8.8.8.8:8443") && !lets("8.8.8.8:80") && !lets("10.0.0.5:443"));
}

#[tokio::test]
async fn an_error_says_if_an_address_was_kept_from_nearby() {
    let names = far_away(names(|name| match name {
        "home.example" => vec!["192.168.1.1", "fd00::1"],
        "both.example" => vec!["192.168.1.1", "8.8.8.8"],
        "out.example" => vec!["8.8.8.8", "2606:4700::1"],
        _ => vec![],
    }));
    let is_kept = async |name: &str| {
        let found = names.resolve(name.parse().unwrap()).await;
        found.err().map(|why| was_kept_from_nearby(&*why))
    };
    assert_eq!(is_kept("home.example").await, Some(true));
    assert_eq!(is_kept("gone.example").await, Some(false));
    assert_eq!(is_kept("both.example").await, None);
    assert!(names.has_a_nearby_address("home.example").await);
    assert!(names.has_a_nearby_address("both.example").await);
    assert!(!names.has_a_nearby_address("out.example").await);
    assert!(!names.has_a_nearby_address("gone.example").await);
    for (address, is_fine) in [("8.8.8.8", true), ("10.0.0.5", false), ("::1", false)] {
        let checked = names.check_address(address.parse().unwrap()).await;
        assert_eq!(checked.is_ok(), is_fine, "{address}");
    }
    let led = led_to(&names.at_any_port(), "out.example").await;
    assert_eq!(led, ["8.8.8.8:0", "[2606:4700::1]:0"]);
}

#[tokio::test]
async fn not_knowing_what_an_address_really_is_isnt_the_same_as_nearby() {
    let look_up: LookUp = Arc::new(|name| {
        Box::pin(async move {
            match name.as_str() {
                "ipv4only.arpa" => Err(io::Error::other("no answer")),
                "company.example" => Ok(vec!["fd7a:115c:a1e0::1".parse().unwrap()]),
                _ => Ok(vec!["2606:4700::1".parse().unwrap()]),
            }
        })
    });
    let names = far_away(look_up);
    let is_kept = async |name: &str| {
        let found = names.resolve(name.parse().unwrap()).await;
        found.err().map(|why| was_kept_from_nearby(&*why))
    };
    assert_eq!(is_kept("acme.dev").await, Some(false));
    assert_eq!(is_kept("company.example").await, Some(true));
    assert!(!names.has_a_nearby_address("acme.dev").await);
}

#[tokio::test]
async fn a_clouds_metadata_is_left_wherever_a_name_leads() {
    let names = far_away(names(|name| match name {
        "ipv4only.arpa" => vec!["2a02:8070::192.0.0.170"],
        "cloud.example" => vec!["169.254.169.254", "168.63.129.16", "fd00:ec2::254"],
        _ => vec!["169.254.169.254", "10.0.0.5"],
    }));
    let others = AllButCloudMetadata::as_looked_up_by(&names);
    let cloud = others.resolve("cloud.example".parse().unwrap()).await;
    assert!(cloud.is_err_and(|why| was_kept_from_cloud_metadata(&*why)));
    let company = others.resolve("company.example".parse().unwrap()).await;
    let company: Vec<_> = company.unwrap().map(|at| at.to_string()).collect();
    assert_eq!(company, ["10.0.0.5:0"]);
    for (ip, is_left) in [
        ("::ffff:169.254.169.254", true),
        ("64:ff9b::169.254.169.254", true),
        ("2a02:8070::169.254.169.254", true),
        ("2a02:8070::10.0.0.5", false),
        ("169.254.7.7", false),
    ] {
        let checked = others.check_address(ip.parse().unwrap()).await;
        assert_eq!(checked.is_err(), is_left, "{ip}");
    }
}

#[tokio::test]
async fn an_address_beside_this_computer_is_nearby_even_if_nobody_can_say_what_is_translated() {
    let look_up: LookUp = Arc::new(|name| {
        Box::pin(async move {
            match name.as_str() {
                "ipv4only.arpa" => Err(io::Error::other("no answer")),
                _ => Ok(vec!["2606:4700::1".parse().unwrap()]),
            }
        })
    });
    let names = PublicDnsResolver::of(look_up, |_| true, None);
    let found = names.resolve("home.example".parse().unwrap()).await;
    assert!(found.is_err_and(|why| was_kept_from_nearby(&*why)));
}

#[tokio::test]
async fn an_address_that_cant_be_a_clouds_metadata_needs_no_other_lookup() {
    let look_up: LookUp = Arc::new(|name| {
        Box::pin(async move {
            match name.as_str() {
                "ipv4only.arpa" => panic!("nothing depends on it"),
                _ => Ok(vec!["fd12:3456::5".parse().unwrap()]),
            }
        })
    });
    let others = AllButCloudMetadata::as_looked_up_by(&far_away(look_up));
    let found = others.resolve("company.example".parse().unwrap()).await;
    assert_eq!(found.unwrap().count(), 1);
}
