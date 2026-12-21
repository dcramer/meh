use super::*;
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;
use tokio::io::AsyncWriteExt;

struct Seen {
    port: u16,
    said: Arc<Mutex<Vec<String>>>,
}

impl Seen {
    async fn listens(answer: &'static str) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let said = Arc::<Mutex<Vec<String>>>::default();
        let hears = said.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let hears = hears.clone();
                tokio::spawn(async move {
                    let mut asked = vec![0; 4096];
                    let read = stream.read(&mut asked).await.unwrap();
                    let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
                    hears.lock().unwrap().push(asked);
                    stream.write_all(answer.as_bytes()).await.unwrap();
                    if answer == STAYS_SILENT {
                        let _ = stream.read(&mut [0; 16]).await;
                    }
                });
            }
        });
        Self { port, said }
    }

    fn said(&self) -> Vec<String> {
        std::mem::take(&mut self.said.lock().unwrap())
    }
}

const STAYS_SILENT: &str = "";
const FINE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

async fn opened(around: Around) -> Opened {
    let ask = AskThroughDoor {
        thread: ThreadId::made_at(1),
        extension: "own:acme".parse().unwrap(),
        command: "acme".to_owned(),
        mark: String::new(),
        opened_for: String::new(),
        url: String::new(),
    };
    let leads = Leads {
        ask,
        hosts: ["acme.dev".to_owned()].into(),
        way: Box::new(|| None),
        around,
    };
    open(leads, ()).await.unwrap()
}

async fn asks(opened: &Opened, head: &str, headers: BTreeMap<&str, String>) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, opened.port))
        .await
        .unwrap();
    let mut asked = format!("{head} HTTP/1.1\r\nHost: acme.dev\r\nConnection: close\r\n");
    for (name, value) in headers {
        asked += &format!("{name}: {value}\r\n");
    }
    stream
        .write_all(format!("{asked}\r\n").as_bytes())
        .await
        .unwrap();
    let mut said = String::new();
    let read = stream.read_to_string(&mut said);
    meh_testing::soon(read).await.unwrap();
    said
}

fn with_the_key(opened: &Opened) -> BTreeMap<&'static str, String> {
    [("Proxy-Authorization", key_for(&opened.key))].into()
}

#[tokio::test]
async fn nobody_gets_in_without_the_key_and_no_is_never_a_401() {
    let door = opened(Around::default()).await;
    for asked in [
        "GET http://acme.dev/",
        "CONNECT acme.dev:80",
        "CONNECT other.dev:443",
    ] {
        let said = asks(&door, asked, BTreeMap::new()).await;
        assert!(said.starts_with("HTTP/1.1 407 "), "{said}");
        let another = [("Proxy-Authorization", key_for("another"))].into();
        let said = asks(&door, asked, another).await;
        assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
    }
}

#[tokio::test]
async fn its_own_hosts_go_to_the_gateway_and_never_past_it() {
    let door = opened(Around::default()).await;
    let said = asks(&door, "GET http://ACME.dev/a", with_the_key(&door)).await;
    assert!(
        said.contains("this device isn't connected to the gateway"),
        "{said}"
    );
    for asked in ["CONNECT acme.dev:443", "GET http://acme.dev:8080/"] {
        let said = asks(&door, asked, with_the_key(&door)).await;
        assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
        assert!(
            said.contains("only behind this at http://acme.dev"),
            "{said}"
        );
    }
}

#[tokio::test]
async fn other_hosts_are_asked_from_here_without_the_key() {
    let (door, there) = (opened(Around::default()).await, Seen::listens(FINE).await);
    let mut headers = with_the_key(&door);
    headers.insert("Authorization", format!("Bearer {}", door.key));
    headers.insert("X-Own", "kept".to_owned());
    let asked = format!("GET http://127.0.0.1:{}/a?b=c", there.port);
    let said = asks(&door, &asked, headers).await;
    assert!(
        said.starts_with("HTTP/1.1 200 ") && said.ends_with("ok"),
        "{said}"
    );
    let [said] = there.said().try_into().unwrap();
    assert!(said.starts_with("GET /a?b=c HTTP/1.1\r\n"), "{said}");
    assert!(said.contains("x-own: kept"), "{said}");
    assert!(!said.contains(&door.key) && !said.to_lowercase().contains("authorization"));
}

#[tokio::test]
async fn somebodys_own_proxy_still_leads_to_other_hosts() {
    let proxy = Seen::listens(FINE).await;
    let its = format!("http://me:secret@127.0.0.1:{}", proxy.port);
    let there = Seen::listens(FINE).await;
    let around = Around {
        http: Some(its.clone()),
        https: Some(its),
        no: Some("127.0.0.1".to_owned()),
    };
    let door = opened(around).await;
    let said = asks(&door, "GET http://other.dev/a", with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 200 "), "{said}");
    let said = asks(&door, "CONNECT far.dev:443", with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 200 "), "{said}");
    let said = proxy.said();
    assert!(
        said[0].starts_with("GET http://other.dev/a HTTP/1.1"),
        "{said:?}"
    );
    assert!(
        said[1].starts_with("CONNECT far.dev:443 HTTP/1.1"),
        "{said:?}"
    );
    let own = STANDARD.encode("me:secret");
    assert!(
        said.iter()
            .all(|it| it.contains(&own) && !it.contains(&door.key))
    );
    let past_it = format!("GET http://127.0.0.1:{}/", there.port);
    asks(&door, &past_it, with_the_key(&door)).await;
    assert_eq!((there.said().len(), proxy.said().len()), (1, 0));
}

#[tokio::test]
async fn it_closes_with_the_run_and_cuts_what_still_goes_through() {
    let (door, there) = (
        opened(Around::default()).await,
        Seen::listens(STAYS_SILENT).await,
    );
    let (port, key) = (door.port, door.key.clone());
    let holds = meh_telemetry::blocking(move || hold(port, &key).map_err(|it| it.to_string()));
    let held = holds.await.unwrap().unwrap();
    let again = format!("CONNECT {ITSELF}:80");
    let said = asks(&door, &again, with_the_key(&door)).await;
    assert!(said.starts_with("HTTP/1.1 403 "), "{said}");

    let mut goes = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let key = key_for(&door.key);
    let to = format!("127.0.0.1:{}", there.port);
    let asked =
        format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\nProxy-Authorization: {key}\r\n\r\n");
    goes.write_all(asked.as_bytes()).await.unwrap();
    let mut said = [0; 12];
    goes.read_exact(&mut said).await.unwrap();
    assert_eq!(&said, b"HTTP/1.1 200");

    drop(held);
    let mut rest = vec![];
    let _was_cut = meh_testing::soon(goes.read_to_end(&mut rest)).await;
    let is_closed = async || {
        TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err()
    };
    meh_testing::until(is_closed, |closed| *closed).await;
}

#[tokio::test(start_paused = true)]
async fn it_closes_when_nothing_ever_ran() {
    let door = opened(Around::default()).await;
    sleep(IS_HELD_WITHIN + Duration::from_secs(1)).await;
    let to = (Ipv4Addr::LOCALHOST, door.port);
    assert!(TcpStream::connect(to).await.is_err());
}
