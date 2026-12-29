use crate::formatting;
use meh_link::{
    api::WorkerInfo,
    hardware::{Gpu, Hardware, Maker},
};

const UNTIL_IT_UPDATES: &str = "Hardware not known until it updates";
const NOT_KNOWN: &str = "Hardware not known";
const FAMILIES: [&str; 9] = [
    "Arc", "GeForce", "HD", "Iris", "Quadro", "Radeon", "Tesla", "TITAN", "UHD",
];

pub fn in_a_line(info: &WorkerInfo) -> String {
    let Some(its) = &info.hardware else {
        let was_never_there = info.update.release.is_empty();
        let words = if was_never_there {
            NOT_KNOWN
        } else {
            UNTIL_IT_UPDATES
        };
        return words.to_owned();
    };
    let cpu = its.cpu.as_deref().map(cpu);
    let gpus = match &its.gpus {
        Some(gpus) if gpus.is_empty() => Some("no GPU".to_owned()),
        Some(gpus) => Some(all(gpus)),
        None => Some("GPU not known".to_owned()),
    };
    let gpus = gpus.filter(|gpus| cpu.as_ref() != Some(gpus));
    let is_known = its.system.is_some() || cpu.is_some() || its.gpus.is_some();
    let parts = its.system.clone().into_iter().chain(cpu).chain(gpus);
    match is_known {
        true => parts.collect::<Vec<_>>().join(", "),
        false => NOT_KNOWN.to_owned(),
    }
}

pub fn graphics(info: &WorkerInfo) -> String {
    let gpus = info.hardware.as_ref().and_then(|its| its.gpus.as_deref());
    match gpus {
        None => "Not known".to_owned(),
        Some([]) => "None".to_owned(),
        Some(gpus) => all(gpus),
    }
}

pub fn system(info: &WorkerInfo) -> Option<&str> {
    let Hardware { system, .. } = info.hardware.as_ref()?;
    system.as_deref()
}

fn all(gpus: &[Gpu]) -> String {
    let mut kinds: Vec<(String, u32)> = vec![];
    for gpu in gpus {
        let (name, count) = (name(gpu), gpu.count.unwrap_or(1));
        match kinds.iter_mut().find(|(known, _)| *known == name) {
            Some((_, so_far)) => *so_far += count,
            None => kinds.push((name, count)),
        }
    }
    let kinds = kinds.into_iter().map(|(name, count)| match count {
        0 | 1 => name,
        more => format!("{more} × {name}"),
    });
    formatting::all(&kinds.collect::<Vec<_>>())
}

fn name(gpu: &Gpu) -> String {
    let maker = match gpu.maker {
        Some(Maker::Amd) => "AMD ",
        Some(Maker::Apple) => "Apple ",
        Some(Maker::Intel) => "Intel ",
        Some(Maker::Nvidia) => "NVIDIA ",
        None => "",
    };
    let said = gpu.name.as_deref().filter(|name| !is_a_number(name));
    let Some(said) = said else {
        return format!("{maker}GPU");
    };
    let in_brackets = said.split_once('[').and_then(|(_, rest)| {
        let (name, _) = rest.rsplit_once(']')?;
        (!name.is_empty()).then_some(name)
    });
    let plain = without_marks(in_brackets.unwrap_or(said));
    let without_maker = plain.strip_prefix(maker).unwrap_or(&plain);
    let family = without_maker.split(' ').next().unwrap_or_default();
    let short = match FAMILIES.contains(&family) {
        true => without_maker,
        false => &plain,
    };
    let model = short.strip_suffix(" Graphics");
    let model = model.filter(|model| model.contains(|letter: char| letter.is_ascii_digit()));
    model.unwrap_or(short).to_owned()
}

fn is_a_number(name: &str) -> bool {
    let is_hex = |part: &str| part.len() == 4 && u16::from_str_radix(part, 16).is_ok();
    let parts = name.split_once(':');
    parts.is_some_and(|(vendor, device)| is_hex(vendor) && is_hex(device))
}

fn without_marks(name: &str) -> String {
    let plain = ["(R)", "(r)", "(TM)", "(tm)", "®", "™"];
    let plain = plain
        .into_iter()
        .fold(name.to_owned(), |name, mark| name.replace(mark, ""));
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cpu(said: &str) -> String {
    let plain = without_marks(said);
    let mut words = plain.split(' ');
    if !words.any(|word| matches!(word, "AMD" | "Intel")) {
        return plain;
    }
    let model = words.take_while(|word| !matches!(*word, "@" | "w/" | "with"));
    let is_said = |word: &&str| {
        !matches!(*word, "CPU" | "Processor")
            && !word.ends_with("-Core")
            && !word.ends_with("-Cores")
    };
    let model = model.filter(is_said).map(|word| match word {
        "RYZEN" => "Ryzen",
        "MAX" => "Max",
        "MAX+" => "Max+",
        word => word,
    });
    let model = model.collect::<Vec<_>>().join(" ");
    match model.strip_prefix("Ryzen Threadripper") {
        Some(rest) => format!("Threadripper{rest}"),
        None if model.is_empty() => plain,
        None => model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet_fixture;

    fn gpu(maker: Maker, name: &str) -> Gpu {
        Gpu {
            maker: Some(maker),
            name: Some(name.into()),
            ..Gpu::default()
        }
    }

    fn with(hardware: Option<Hardware>) -> WorkerInfo {
        let mut info = WorkerInfo {
            hardware,
            ..WorkerInfo::default()
        };
        info.update.release = "0.1.1".into();
        info
    }

    #[test]
    fn a_line_says_it_all_and_the_phones_say_the_same_in_rows() {
        let lines: Vec<_> = fleet_fixture::hardware()
            .into_iter()
            .map(|its| {
                let info = with(its);
                let system = system(&info).unwrap_or("-").to_owned();
                (in_a_line(&info), system, graphics(&info))
            })
            .collect();
        let expected = [
            (
                "Ubuntu 24.04.4 LTS, Ryzen AI Max+ 395, Radeon 8060S",
                "Ubuntu 24.04.4 LTS",
                "Radeon 8060S",
            ),
            (
                "Debian 13, Threadripper 7980X, 2 × GeForce RTX 4090",
                "Debian 13",
                "2 × GeForce RTX 4090",
            ),
            (
                "Ubuntu 24.04.4 LTS, Xeon E-2288G, no GPU",
                "Ubuntu 24.04.4 LTS",
                "None",
            ),
            ("Hardware not known until it updates", "-", "Not known"),
            (
                "Ubuntu 24.04.4 LTS, Core i9-13900K, GeForce RTX 4080 and UHD Graphics 770",
                "Ubuntu 24.04.4 LTS",
                "GeForce RTX 4080 and UHD Graphics 770",
            ),
            ("macOS 26.1, Apple M4", "macOS 26.1", "Apple M4"),
            (
                "Ubuntu 24.04.4 LTS, Core i9-12900K, GeForce RTX 3080 Ti",
                "Ubuntu 24.04.4 LTS",
                "GeForce RTX 3080 Ti",
            ),
        ];
        let expected = expected.map(|(line, system, gpus)| {
            let [line, system, gpus] = [line, system, gpus].map(str::to_owned);
            (line, system, gpus)
        });
        assert_eq!(lines, expected);
    }

    #[test]
    fn what_isnt_known_is_never_said_to_be_none() {
        let only_the_cpu = Hardware {
            cpu: Some("Neoverse-N1".into()),
            still_looking: true,
            ..Hardware::default()
        };
        let info = with(Some(only_the_cpu));
        assert_eq!(in_a_line(&info), "Neoverse-N1, GPU not known");
        assert_eq!(graphics(&info), "Not known");
        let info = with(Some(Hardware::default()));
        assert_eq!(in_a_line(&info), NOT_KNOWN);
        assert_eq!(
            in_a_line(&WorkerInfo::default()),
            NOT_KNOWN,
            "no update helps one that was never there"
        );
    }

    #[test]
    fn a_cpu_goes_by_its_model() {
        for (said, short) in [
            (
                "Intel(R) Core(TM) i7-10700K CPU @ 3.80GHz",
                "Core i7-10700K",
            ),
            ("12th Gen Intel(R) Core(TM) i9-12900K", "Core i9-12900K"),
            ("Intel(R) Core(TM) Ultra 7 155H", "Core Ultra 7 155H"),
            (
                "Intel(R) Xeon(R) CPU E5-2686 v4 @ 2.30GHz",
                "Xeon E5-2686 v4",
            ),
            ("Intel(R) Xeon(R) CPU @ 2.20GHz", "Xeon"),
            ("AMD EPYC 7763 64-Core Processor", "EPYC 7763"),
            ("AMD Ryzen 7 5800H with Radeon Graphics", "Ryzen 7 5800H"),
            ("AMD FX(tm)-8350 Eight-Core Processor", "FX-8350"),
            ("AMD Processor", "AMD Processor"),
            (
                "QEMU Virtual CPU version 2.5+",
                "QEMU Virtual CPU version 2.5+",
            ),
            ("Apple M5", "Apple M5"),
        ] {
            assert_eq!(cpu(said), short);
        }
    }

    #[test]
    fn a_gpu_goes_by_its_model_and_its_maker_only_if_that_helps() {
        for (its, short) in [
            (
                gpu(Maker::Amd, "Navi 31 [Radeon RX 7900 XTX]"),
                "Radeon RX 7900 XTX",
            ),
            (gpu(Maker::Amd, "AMD Radeon Graphics"), "Radeon Graphics"),
            (gpu(Maker::Amd, "1002:1586"), "AMD GPU"),
            (
                gpu(Maker::Intel, "Intel(R) Arc(TM) A770 Graphics"),
                "Arc A770",
            ),
            (gpu(Maker::Nvidia, "NVIDIA RTX A6000"), "NVIDIA RTX A6000"),
            (gpu(Maker::Nvidia, "NVIDIA H100 PCIe"), "NVIDIA H100 PCIe"),
            (Gpu::default(), "GPU"),
        ] {
            assert_eq!(name(&its), short);
        }
    }

    #[test]
    fn several_are_joined_and_the_same_ones_counted() {
        let [ours, theirs] = ["GeForce RTX 4080", "Tesla T4"].map(|name| gpu(Maker::Nvidia, name));
        let two = Gpu {
            count: Some(2),
            ..theirs.clone()
        };
        let own = gpu(Maker::Intel, "UHD Graphics 770");
        assert_eq!(
            all(&[theirs, ours, two, own]),
            "3 × Tesla T4, GeForce RTX 4080 and UHD Graphics 770"
        );
    }
}
