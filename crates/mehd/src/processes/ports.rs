use std::collections::BTreeSet;
#[cfg(target_os = "linux")]
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};

pub fn listening_on(port: u16, pids: &[String]) -> Vec<String> {
    let of = pids.iter().filter_map(|pid| pid.parse().ok()).collect();
    let its = ports(&of).into_iter().filter(|(_, its)| *its == port);
    let its: BTreeSet<_> = its.map(|(id, _)| id).collect();
    its.into_iter().map(|id| id.to_string()).collect()
}

#[cfg(target_os = "linux")]
pub fn ports(of: &BTreeSet<u32>) -> Vec<(u32, u16)> {
    let tables = ["/proc/net/tcp", "/proc/net/tcp6"];
    let tables = tables.map(|table| std::fs::read_to_string(table).unwrap_or_default());
    let listening: std::collections::BTreeMap<_, _> = tables
        .iter()
        .flat_map(|table| table.lines().filter_map(listens))
        .map(|its| (its.inode, its.at.port()))
        .collect();
    let sockets = of.iter().flat_map(|id| {
        let open = std::fs::read_dir(format!("/proc/{id}/fd"));
        let open = open.into_iter().flatten().flatten();
        open.filter_map(|it| Some((*id, std::fs::read_link(it.path()).ok()?)))
    });
    let ports = sockets.filter_map(|(id, socket)| {
        let inode = socket
            .to_str()?
            .strip_prefix("socket:[")?
            .strip_suffix(']')?;
        Some((id, *listening.get(inode)?))
    });
    ports.collect()
}

#[cfg(target_os = "linux")]
pub fn is_served_beside(pid: i32, port: u16) -> io::Result<bool> {
    for table in ["tcp", "tcp6"] {
        let table = match std::fs::read_to_string(format!("/proc/{pid}/net/{table}")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            table => table?,
        };
        let mut all = table.lines().filter_map(listens);
        if all.any(|its| its.at.port() == port && is_reached_from_here(its.at.ip())) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(target_os = "linux")]
fn is_reached_from_here(at: IpAddr) -> bool {
    let at = at.to_canonical();
    at.is_unspecified() || at == Ipv4Addr::LOCALHOST || at == Ipv6Addr::LOCALHOST
}

#[cfg(target_os = "linux")]
struct Listens {
    inode: String,
    at: SocketAddr,
}

#[cfg(target_os = "linux")]
fn listens(line: &str) -> Option<Listens> {
    const LISTENS: &str = "0A";
    let fields: Vec<_> = line.split_whitespace().collect();
    let (ip, port) = fields.get(1)?.rsplit_once(':')?;
    let at = SocketAddr::new(address(ip)?, u16::from_str_radix(port, 16).ok()?);
    let inode = (*fields.get(9)?).to_owned();
    (*fields.get(3)? == LISTENS).then_some(Listens { inode, at })
}

#[cfg(target_os = "linux")]
fn address(written: &str) -> Option<IpAddr> {
    let word = |at| u32::from_str_radix(written.get(at..at + 8)?, 16).ok();
    let words: Option<Vec<_>> = (0..written.len()).step_by(8).map(word).collect();
    let bytes: Vec<_> = words?.into_iter().flat_map(u32::to_ne_bytes).collect();
    let four = <[u8; 4]>::try_from(&*bytes).map(IpAddr::from);
    four.or_else(|_| <[u8; 16]>::try_from(&*bytes).map(IpAddr::from))
        .ok()
}

#[cfg(not(target_os = "linux"))]
pub fn ports(of: &BTreeSet<u32>) -> Vec<(u32, u16)> {
    const LISTS_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);
    let ids: Vec<_> = of.iter().map(u32::to_string).collect();
    let mut lsof = std::process::Command::new("/usr/sbin/lsof");
    lsof.args(["-nP", "-iTCP", "-sTCP:LISTEN", "-a", "-Fpn", "-p"]);
    let said = crate::patience::output_within(LISTS_WITHIN, lsof.arg(ids.join(",")));
    said.and_then(Result::ok)
        .map(|said| lsof_says(&String::from_utf8_lossy(&said.stdout)))
        .unwrap_or_default()
}

#[cfg(any(test, not(target_os = "linux")))]
fn lsof_says(said: &str) -> Vec<(u32, u16)> {
    let mut id = None;
    let mut ports = vec![];
    for line in said.lines() {
        if let Some(its) = line.strip_prefix('p') {
            id = its.parse().ok();
        }
        let port = line.strip_prefix('n').and_then(|at| at.rsplit_once(':'));
        let port = port.and_then(|(_, port)| port.parse().ok());
        ports.extend(id.zip(port));
    }
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_what_listens_where_a_relay_connects_is_reached() {
        let line = |at: &str, state: &str| {
            format!(
                "   0: {at}:1435 {at}:0000 {state} 00000000:00000000 00:00000000 00000000  1000        0 9043 1"
            )
        };
        let is_reached = |at: &str, state: &str| {
            let its = listens(&line(at, state))?;
            assert_eq!((&*its.inode, its.at.port()), ("9043", 5173));
            Some(is_reached_from_here(its.at.ip()))
        };
        let four = |[a, b, c, d]: [u8; 4]| format!("{:08X}", u32::from_ne_bytes([a, b, c, d]));
        let six = |at: Ipv6Addr| {
            let words = at.octets();
            let words = words.chunks(4).map(|it| four(it.try_into().unwrap()));
            words.collect::<String>()
        };
        let reached = [
            four([127, 0, 0, 1]),
            four([0; 4]),
            six(Ipv6Addr::LOCALHOST),
            six(Ipv6Addr::UNSPECIFIED),
            six(Ipv4Addr::LOCALHOST.to_ipv6_mapped()),
            six(Ipv4Addr::UNSPECIFIED.to_ipv6_mapped()),
        ];
        for at in reached {
            assert_eq!(is_reached(&at, "0A"), Some(true), "{at}");
            assert_eq!(is_reached(&at, "06"), None, "it's over");
        }
        for at in [four([127, 0, 0, 2]), six("fe80::1".parse().unwrap())] {
            assert_eq!(is_reached(&at, "0A"), Some(false), "{at}");
        }
        assert!(listens("  sl  local_address rem_address   st tx_queue").is_none());
    }

    #[test]
    fn lsof_names_a_program_and_then_its_ports() {
        let said = "p12\nf3\nn127.0.0.1:5173\nf4\nn[::1]:5174\np13\nf3\nn*:80\n";
        assert_eq!(lsof_says(said), [(12, 5173), (12, 5174), (13, 80)]);
    }
}
