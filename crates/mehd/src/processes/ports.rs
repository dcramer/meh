use std::collections::BTreeSet;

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
fn listens(line: &str) -> Option<(String, u16)> {
    const LISTENS: &str = "0A";
    let fields: Vec<_> = line.split_whitespace().collect();
    let (_, port) = fields.get(1)?.rsplit_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    (*fields.get(3)? == LISTENS).then(|| Some((fields.get(9)?.to_string(), port)))?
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

    #[test]
    fn lsof_names_a_program_and_then_its_ports() {
        let said = "p12\nf3\nn127.0.0.1:5173\nf4\nn[::1]:5174\np13\nf3\nn*:80\n";
        assert_eq!(lsof_says(said), [(12, 5173), (12, 5174), (13, 80)]);
    }
}
