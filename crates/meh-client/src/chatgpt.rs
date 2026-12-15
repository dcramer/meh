//! Where ChatGPT sends the browser back to after you sign in. It's on this device, because
//! the browser is. The gateway does the rest, and this never sees a token.

use std::io;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const PATH: &str = "/auth/callback";
const DONE: &str = "<!doctype html><meta charset=utf-8><meta name=color-scheme content='light dark'>\
<title>meh</title><body style='font:16px system-ui;max-width:30em;margin:20vh auto;padding:0 1em'>\
<p>That's all ChatGPT needed. Go back to meh, and close this tab.";

pub struct Door {
    listener: TcpListener,
    address: String,
}

impl Door {
    pub async fn open() -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = format!("http://{}", listener.local_addr()?);
        Ok(Self { listener, address })
    }

    pub fn redirect(&self) -> String {
        format!("{}{PATH}", self.address)
    }

    /// The whole address the browser came back to. Browsers ask for other things too, such
    /// as an icon, and those don't count.
    pub async fn wait(self) -> io::Result<String> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            // One that says nothing would hold up the real one.
            let limit = std::time::Duration::from_secs(5);
            if let Ok(Ok(Some(target))) = tokio::time::timeout(limit, answer(stream)).await {
                return Ok(format!("{}{target}", self.address));
            }
        }
    }
}

async fn answer(mut stream: TcpStream) -> io::Result<Option<String>> {
    let (reader, mut writer) = stream.split();
    let mut line = String::new();
    BufReader::new(reader.take(32 * 1024))
        .read_line(&mut line)
        .await?;
    let target = line
        .strip_prefix("GET ")
        .and_then(|rest| rest.split(' ').next());
    let target = target.filter(|target| target.starts_with(&format!("{PATH}?")));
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
    async fn only_the_answer_counts() {
        let door = Door::open().await.unwrap();
        let (address, redirect) = (door.address.clone(), door.redirect());
        let waiting = tokio::spawn(door.wait());
        assert!(
            ask(&address, "/favicon.ico")
                .await
                .starts_with("HTTP/1.1 404")
        );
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
