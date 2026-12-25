use super::{cards::Card, known, text};
use meh_link::hardware::Maker;
use std::path::Path;

const OF_AMD: &str = "usr/share/libdrm/amdgpu.ids";
const OF_ALL: [&str; 2] = ["usr/share/misc/pci.ids", "usr/share/hwdata/pci.ids"];
const NOT_YET: &str = "Unknown";

pub fn of(root: &Path, card: &Card) -> String {
    let own = match card.maker {
        Maker::Nvidia => as_nvidias_driver_says(root, card),
        Maker::Amd => as_amd_says(root, card),
        Maker::Apple | Maker::Intel => None,
    };
    let own = own.or_else(|| as_the_list_says(root, card));
    own.unwrap_or_else(|| format!("{}:{}", card.vendor, card.device))
}

pub fn nvidias_number(root: &Path, card: &Card) -> Option<u32> {
    nvidias_driver_says(root, card, "Device Minor:")?
        .parse()
        .ok()
}

fn as_nvidias_driver_says(root: &Path, card: &Card) -> Option<String> {
    nvidias_driver_says(root, card, "Model:").filter(|name| name != NOT_YET)
}

fn nvidias_driver_says(root: &Path, card: &Card, what: &str) -> Option<String> {
    let folder = root.join("proc/driver/nvidia/gpus").join(&card.at);
    let about = text(folder.join("information"))?;
    known(about.lines().find_map(|line| line.strip_prefix(what))?)
}

fn as_amd_says(root: &Path, card: &Card) -> Option<String> {
    let all = text(root.join(OF_AMD))?;
    all.lines().find_map(|line| {
        let mut parts = line.splitn(3, ',').map(str::trim);
        let is_it = parts.next()?.eq_ignore_ascii_case(&card.device)
            && parts.next()?.eq_ignore_ascii_case(&card.revision);
        parts.next().filter(|_| is_it).and_then(known)
    })
}

fn as_the_list_says(root: &Path, card: &Card) -> Option<String> {
    let all = OF_ALL.iter().find_map(|at| text(root.join(at)))?;
    let of = |line: &str, id: &str| known(line.strip_prefix(id)?.strip_prefix("  ")?);
    let mut lines = all.lines();
    lines.find(|line| of(line, &card.vendor).is_some())?;
    let its = lines.take_while(|line| line.starts_with(['\t', '#']));
    let mut its = its.filter_map(|line| line.strip_prefix('\t'));
    its.find_map(|line| of(line, &card.device))
}
