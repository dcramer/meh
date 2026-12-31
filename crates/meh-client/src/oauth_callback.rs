use meh_link::oauth_callback::{PATH, PORTS, redirect};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, tcp::OwnedWriteHalf},
    time::timeout,
};

const DONE: &str = include_str!("oauth_callback/done.html");
const REQUEST_LINE_LIMIT: u64 = 32 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

pub struct OAuthCallbackServer {
    listener: TcpListener,
    port: u16,
}

impl OAuthCallbackServer {
    pub async fn open() -> io::Result<Self> {
        Self::open_at_one_of(&PORTS).await
    }

    async fn open_at_one_of(ports: &[u16]) -> io::Result<Self> {
        for port in ports {
            if let Ok(server) = Self::open_at(*port).await {
                return Ok(server);
            }
        }
        Self::open_at(0).await
    }

    async fn open_at(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn redirect(&self) -> String {
        redirect(self.port)
    }

    pub async fn answer_to(self, page: &str) -> io::Result<String> {
        let state = state_in(page);
        self.first(|target: &str| state.is_none() || state_in(target) == state)
            .await
    }

    pub async fn answer_or_refusal_to(self, page: &str) -> io::Result<String> {
        let state = state_in(page);
        let is_refusal = |target: &str| state_in(target).is_none() && is_an_error(target);
        self.first(|target: &str| {
            state.is_none() || state_in(target) == state || is_refusal(target)
        })
        .await
    }

    async fn first(self, is_it: impl Fn(&str) -> bool) -> io::Result<String> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            if let Ok(Ok(Some(target))) = timeout(TIMEOUT, answer(stream, &is_it)).await {
                return Ok(format!("{}{target}", self.address()));
            }
        }
    }
}

fn state_in(address: &str) -> Option<&str> {
    let (_, asks) = address.split_once('?')?;
    asks.split('&').find_map(|it| it.strip_prefix("state="))
}

fn is_an_error(address: &str) -> bool {
    let asks = address.split_once('?').map_or("", |(_, asks)| asks);
    asks.split('&').any(|it| it.starts_with("error="))
}

async fn answer(stream: TcpStream, is_it: impl Fn(&str) -> bool) -> io::Result<Option<String>> {
    let (reader, writer) = stream.into_split();
    let mut reader = BufReader::new(reader.take(REQUEST_LINE_LIMIT));
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let target = line
        .strip_prefix("GET ")
        .and_then(|rest| rest.split(' ').next());
    let target = target.filter(|target| target.starts_with(&format!("{PATH}?")));
    let target = target.filter(|target| is_it(target));
    let (status, page) = if target.is_some() {
        ("200 OK", DONE)
    } else {
        ("404 Not Found", "")
    };
    reader.get_mut().set_limit(u64::MAX);
    tokio::spawn(timeout(TIMEOUT, reply(reader, writer, status, page)));
    Ok(target.map(str::to_owned))
}

async fn reply(
    mut reader: impl AsyncRead + Unpin,
    mut writer: OwnedWriteHalf,
    status: &'static str,
    page: &'static str,
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\n\
         referrer-policy: no-referrer\r\ncache-control: no-store\r\nconnection: close\r\n\r\n",
        page.len()
    );
    let send = async {
        writer.write_all(head.as_bytes()).await?;
        writer.write_all(page.as_bytes()).await?;
        writer.shutdown().await
    };
    let mut sink = tokio::io::sink();
    let drain = tokio::io::copy(&mut reader, &mut sink);
    let (sent, drained) = tokio::join!(send, drain);
    sent?;
    drained?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpSocket;

    async fn ask(address: &str, target: &str) -> String {
        let mut stream = TcpStream::connect(address.strip_prefix("http://").unwrap())
            .await
            .unwrap();
        let ask = format!("GET {target} HTTP/1.1\r\nhost: x\r\n\r\n");
        stream.write_all(ask.as_bytes()).await.unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply).await;
        reply
    }

    async fn connect_with_small_buffer(address: &str) -> TcpStream {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4 * 1024).unwrap();
        let address = address.strip_prefix("http://").unwrap();
        socket.connect(address.parse().unwrap()).await.unwrap()
    }

    #[tokio::test]
    async fn it_listens_where_meh_said_it_would_unless_thats_taken() {
        let first = OAuthCallbackServer::open_at(0).await.unwrap();
        let second = OAuthCallbackServer::open_at(0).await.unwrap();
        let (taken, free) = (first.port, second.port);
        drop(second);
        let server = OAuthCallbackServer::open_at_one_of(&[taken, free])
            .await
            .unwrap();
        assert_eq!(server.redirect(), redirect(free));
        let another = OAuthCallbackServer::open_at_one_of(&[taken, free])
            .await
            .unwrap();
        assert!(![taken, free].contains(&another.port));
    }

    #[tokio::test]
    async fn only_the_answer_counts() {
        let server = OAuthCallbackServer::open().await.unwrap();
        let (address, redirect) = (server.address(), server.redirect());
        let page = "https://its.example/authorize?client_id=meh&state=b&scope=read";
        let waiting = tokio::spawn(server.answer_to(page));
        assert!(
            ask(&address, "/favicon.ico")
                .await
                .starts_with("HTTP/1.1 404")
        );
        let from_an_older_tab = ask(&address, "/auth/callback?code=c&state=a").await;
        assert!(from_an_older_tab.starts_with("HTTP/1.1 404"));
        assert!(
            ask(&address, "/auth/callback?code=a&state=b")
                .await
                .starts_with("HTTP/1.1 200")
        );
        assert_eq!(
            waiting.await.unwrap().unwrap(),
            format!("{redirect}?code=a&state=b")
        );
    }

    #[tokio::test]
    async fn a_refusal_counts_without_a_state_only_where_its_asked_for() {
        let page = "https://its.example/authorize?state=b";
        let server = OAuthCallbackServer::open().await.unwrap();
        let (address, redirect) = (server.address(), server.redirect());
        let waiting = tokio::spawn(server.answer_or_refusal_to(page));
        for other in ["code=a", "error=access_denied&state=a", "code=a&state=a"] {
            let said = ask(&address, &format!("{PATH}?{other}")).await;
            assert!(said.starts_with("HTTP/1.1 404"), "{other}");
        }
        let said = ask(&address, &format!("{PATH}?error=access_denied")).await;
        assert!(said.starts_with("HTTP/1.1 200"));
        let back = waiting.await.unwrap().unwrap();
        assert_eq!(back, format!("{redirect}?error=access_denied"));

        let server = OAuthCallbackServer::open().await.unwrap();
        let address = server.address();
        let waiting = tokio::spawn(server.answer_to(page));
        let said = ask(&address, &format!("{PATH}?error=access_denied")).await;
        assert!(said.starts_with("HTTP/1.1 404"));
        waiting.abort();
    }

    #[tokio::test]
    async fn all_of_the_page_arrives_however_much_the_browser_sends() {
        let server = OAuthCallbackServer::open().await.unwrap();
        let (address, redirect) = (server.address(), server.redirect());
        let waiting = tokio::spawn(server.answer_to("https://its.example/authorize"));
        let mut stream = connect_with_small_buffer(&address).await;
        let cookies = "a".repeat(64 * 1024);
        let ask = format!("GET {PATH}?code=a HTTP/1.1\r\nhost: x\r\ncookie: {cookies}\r\n\r\n");
        stream.write_all(ask.as_bytes()).await.unwrap();
        assert_eq!(
            waiting.await.unwrap().unwrap(),
            format!("{redirect}?code=a")
        );
        let mut reply = String::new();
        stream.read_to_string(&mut reply).await.unwrap();
        assert!(reply.contains("content-type: text/html; charset=utf-8\r\n"));
        assert!(reply.ends_with(DONE), "{} bytes came", reply.len());
    }

    #[tokio::test]
    async fn a_tab_closed_before_the_page_came_still_signs_in() {
        let server = OAuthCallbackServer::open().await.unwrap();
        let (address, redirect) = (server.address(), server.redirect());
        let mut stream = connect_with_small_buffer(&address).await;
        let ask = format!("GET {PATH}?code=a HTTP/1.1\r\nhost: x\r\n\r\n");
        stream.write_all(ask.as_bytes()).await.unwrap();
        drop(stream);
        let back = server.answer_to("https://its.example/authorize").await;
        assert_eq!(back.unwrap(), format!("{redirect}?code=a"));
    }

    #[test]
    fn the_page_fits_a_phone_and_loads_nothing_else() {
        let viewport = "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">";
        assert!(DONE.contains(viewport));
        assert!(!DONE.contains("<script"));
        for from in ["url(", "href=\"", "src=\""] {
            for loads in DONE.split(from).skip(1) {
                assert!(loads.starts_with("data:") || loads.starts_with('#'));
            }
        }
    }
}
