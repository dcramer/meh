use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc::{Receiver, channel},
};

pub fn receiver() -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (mut got, mut part) = (vec![], [0; 4096]);
            loop {
                let read = stream.read(&mut part).unwrap_or(0);
                got.extend_from_slice(&part[..read]);
                let text = String::from_utf8_lossy(&got);
                let length = text
                    .to_lowercase()
                    .split_once("content-length: ")
                    .and_then(|(_, rest)| rest.lines().next()?.trim().parse::<usize>().ok());
                let body = text.find("\r\n\r\n").map(|at| got.len() - at - 4);
                if read == 0 || body.is_some_and(|body| Some(body) >= length) {
                    break;
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
            let _ = tell.send(String::from_utf8_lossy(&got).into_owned());
        }
    });
    (port, told)
}
