use meh_link::oauth_callback::{PATH, PORTS, redirect};
use std::io;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const DONE: &str = "<!doctype html><meta charset=utf-8><meta name=color-scheme content='light dark'>\
<title>meh</title><body style='font:16px system-ui;max-width:30em;margin:20vh auto;padding:0 1em'>\
<p>That's all meh needed. Go back to it, and close this tab.";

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
            if let Ok(door) = Self::open_at(*port).await {
                return Ok(door);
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
        loop {
            let (stream, _) = self.listener.accept().await?;
            let limit = std::time::Duration::from_secs(5);
            if let Ok(Ok(Some(target))) = tokio::time::timeout(limit, answer(stream, state)).await {
                return Ok(format!("{}{target}", self.address()));
            }
        }
    }
}

fn state_in(address: &str) -> Option<&str> {
    let (_, asks) = address.split_once('?')?;
    asks.split('&').find_map(|it| it.strip_prefix("state="))
}

async fn answer(mut stream: TcpStream, state: Option<&str>) -> io::Result<Option<String>> {
    let (reader, mut writer) = stream.split();
    let mut line = String::new();
    BufReader::new(reader.take(32 * 1024))
        .read_line(&mut line)
        .await?;
    let target = line
        .strip_prefix("GET ")
        .and_then(|rest| rest.split(' ').next());
    let target = target.filter(|target| target.starts_with(&format!("{PATH}?")));
    let target = target.filter(|target| state.is_none() || state_in(target) == state);
    let (status, page) = if target.is_some() {
        ("200 OK", DONE)
    } else {
        ("404 Not Found", "")
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\
         referrer-policy: no-referrer\r\ncache-control: no-store\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    writer.write_all(reply.as_bytes()).await?;
    writer.shutdown().await?;
    Ok(target.map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[tokio::test]
    async fn it_listens_where_meh_said_it_would_unless_thats_taken() {
        let first = OAuthCallbackServer::open_at(0).await.unwrap();
        let second = OAuthCallbackServer::open_at(0).await.unwrap();
        let (taken, free) = (first.port, second.port);
        drop(second);
        let door = OAuthCallbackServer::open_at_one_of(&[taken, free])
            .await
            .unwrap();
        assert_eq!(door.redirect(), redirect(free));
        let another = OAuthCallbackServer::open_at_one_of(&[taken, free])
            .await
            .unwrap();
        assert!(![taken, free].contains(&another.port));
    }

    #[tokio::test]
    async fn only_the_answer_counts() {
        let door = OAuthCallbackServer::open().await.unwrap();
        let (address, redirect) = (door.address(), door.redirect());
        let page = "https://its.example/authorize?client_id=meh&state=b&scope=read";
        let waiting = tokio::spawn(door.answer_to(page));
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
}
