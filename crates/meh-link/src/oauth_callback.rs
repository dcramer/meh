pub const PATH: &str = "/auth/callback";
pub const PORTS: [u16; 3] = [17433, 17434, 17435];

pub fn is_published(address: &str) -> bool {
    PORTS.iter().any(|port| redirect(*port) == address)
}

pub fn redirect(port: u16) -> String {
    format!("http://127.0.0.1:{port}{PATH}")
}
