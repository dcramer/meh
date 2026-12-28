use super::*;
use crate::{local_device::LocalDevice, test_worker};
use meh_link::api::Report;
use meh_testing::{TestDir, until};
use serde_json::{Value, json};
use std::os::unix::fs::{PermissionsExt as _, symlink};

const PCI_IDS: &str = "# a comment\n1002  AMD/ATI\n\t744c  Navi 31 [Radeon RX 7900 XTX]\n\
                       \t\t1da2 e471  NITRO+\n8086  Intel\n\t56a0  DG2 [Arc A770]\n\
                       10de  NVIDIA\n\t2208  GA102 [GeForce RTX 3080 Ti]\n";

const NVIDIA: [&str; 3] = ["0x030000", "10de", "2208"];
const LISTS_ONE: &str = "echo '00000000:01:00.0, NVIDIA GeForce RTX 3080 Ti, 12288'";

struct Computer(TestDir);

impl Computer {
    fn new() -> Self {
        let its = Self(TestDir::new());
        its.has(
            "etc/os-release",
            "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.4 LTS\"\n",
        );
        its.has(
            "proc/cpuinfo",
            "processor\t: 0\nmodel name\t: A chip\nflags\t\t: fpu\n",
        );
        its.has("sys/bus/pci/devices/0000:00:00.0/class", "0x060000\n");
        its.has("usr/share/hwdata/pci.ids", PCI_IDS);
        its
    }

    fn has(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn has_a_card(&self, at: &str, [class, vendor, device]: [&str; 3], driver: Option<&str>) {
        let file = |name: &str| format!("sys/bus/pci/devices/{at}/{name}");
        self.has(&file("class"), class);
        self.has(&file("vendor"), &format!("0x{vendor}\n"));
        self.has(&file("device"), &format!("0x{device}\n"));
        self.has(&file("revision"), "0xc1\n");
        if let Some(driver) = driver {
            let to = format!("../../../bus/pci/drivers/{driver}");
            symlink(to, self.0.join(file("driver"))).unwrap();
        }
    }

    fn has_a_node(&self, at: &str, [location, version]: [u32; 2], bytes: [u64; 2]) {
        let node = format!("sys/class/kfd/kfd/topology/nodes/{at}");
        let about = format!(
            "simd_count 80\ngfx_target_version {version}\nlocation_id {location}\ndomain 0\n"
        );
        self.has(&format!("{node}/properties"), &about);
        for (bank, bytes) in bytes.into_iter().enumerate() {
            let about = format!("heap_type {}\nsize_in_bytes {bytes}\n", bank + 1);
            self.has(&format!("{node}/mem_banks/{bank}/properties"), &about);
        }
    }

    fn lacks(&self, path: &str) {
        fs::remove_file(self.0.join(path)).unwrap();
    }

    fn has_unreadable(&self, path: &str) {
        let path = self.0.join(path);
        let _ = fs::remove_file(&path);
        fs::create_dir_all(path).unwrap();
    }

    fn has_a_program(&self, at: &str, script: &str) {
        self.has(
            at,
            &format!("#!/bin/sh\necho >> {}/asked\n{script}\n", self.0.display()),
        );
        let can_run = fs::Permissions::from_mode(0o755);
        fs::set_permissions(self.0.join(at), can_run).unwrap();
    }

    fn times_asked(&self) -> usize {
        let asked = fs::read_to_string(self.0.join("asked"));
        asked.unwrap_or_default().lines().count()
    }

    fn finder(&self) -> Finder {
        let folder = self.0.join("usr/bin");
        let on_path = move |name: &str| Some(folder.join(name)).filter(|at| at.exists());
        Finder::within(&self.0, Box::new(on_path))
    }

    fn says(&self, nvidia: Nvidia) -> Value {
        let mut finder = self.finder();
        let cards = Cards::within(&self.0);
        finder.hears(Heard { cards, nvidia });
        json!(finder.of_this_linux())
    }

    fn gpus(&self, nvidia: Nvidia) -> Value {
        self.says(nvidia)["gpus"].take()
    }
}

fn with_an_amd_chip() -> Computer {
    let its = Computer::new();
    let at = "0000:c3:00.0";
    its.has_a_card(at, ["0x038000", "1002", "1586"], Some("amdgpu"));
    its.has(
        &format!("sys/bus/pci/devices/{at}/drm/renderD128/dev"),
        "226:128",
    );
    its.has(
        &format!("sys/bus/pci/devices/{at}/mem_info_vram_total"),
        "536870912\n",
    );
    its.has(
        "usr/share/libdrm/amdgpu.ids",
        "1.0.0\n1586,\tC2,\tRadeon 8050S\n1586,\tC1,\tRadeon 8060S Graphics\n",
    );
    its.has_a_node("0", [0, 0], [0, 0]);
    its.has_a_node("1", [49_920, 110_501], [67_153_973_248, 0]);
    its
}

#[test]
fn a_card_that_threads_cant_open_says_so_until_they_can() {
    let its = with_an_amd_chip();
    let mut expected = json!({
        "system": "Ubuntu 24.04.4 LTS",
        "cpu": "A chip",
        "gpus": [{
            "maker": "amd", "name": "Radeon 8060S Graphics", "architecture": "gfx1151",
            "memory_gb": 63, "shares_system_memory": true, "driver": "amdgpu",
            "driver_runs_on": "linux", "compute": "rocm", "threads_can_use_it_for": []
        }]
    });
    assert_eq!(its.says(Nvidia::CantSay), expected);

    its.has("dev/dri/renderD128", "");
    expected["gpus"][0]["threads_can_use_it_for"] = json!(["drawing"]);
    assert_eq!(
        its.says(Nvidia::CantSay),
        expected,
        "signed in at its screen"
    );

    its.has("dev/kfd", "");
    expected["gpus"][0]["threads_can_use_it_for"] = json!(["compute", "drawing"]);
    assert_eq!(its.says(Nvidia::CantSay), expected);
}

#[test]
fn a_card_of_amd_with_memory_of_its_own_shares_none_and_equal_ones_are_counted() {
    let its = Computer::new();
    for (node, (at, location)) in [("0000:03:00.0", 768), ("0000:0a:00.0", 2560)]
        .into_iter()
        .enumerate()
    {
        its.has_a_card(at, ["0x030000", "1002", "744c"], Some("amdgpu"));
        its.has(
            &format!("sys/bus/pci/devices/{at}/mem_info_vram_total"),
            "25753026560",
        );
        let node = (node + 1).to_string();
        its.has_a_node(&node, [location, 110_000], [268_435_456, 25_484_591_104]);
    }
    let gpus = its.gpus(Nvidia::CantSay);
    assert_eq!(gpus.as_array().unwrap().len(), 1, "{gpus}");
    assert_eq!(gpus[0]["count"], 2);
    assert_eq!(gpus[0]["name"], "Navi 31 [Radeon RX 7900 XTX]");
    assert_eq!(gpus[0]["architecture"], "gfx1100");
    assert_eq!(gpus[0]["memory_gb"], 24);
    assert_eq!(gpus[0]["shares_system_memory"], false);
}

fn listed(at: &str) -> Nvidia {
    Nvidia::Lists(nvidia::read(&format!(
        "{at}, NVIDIA GeForce RTX 3080 Ti, 12288\n"
    )))
}

#[test]
fn a_card_thats_reached_through_windows_isnt_driven_by_linux() {
    let its = Computer::new();
    its.has("dev/dxg", "");
    its.has("sys/bus/pci/devices/abcd:00:00.0/class", "0x030200");
    its.has("sys/bus/pci/devices/abcd:00:00.0/vendor", "0x1414");
    let expected = json!([{
        "maker": "nvidia", "name": "NVIDIA GeForce RTX 3080 Ti", "memory_gb": 12,
        "shares_system_memory": false, "driver": "nvidia", "driver_runs_on": "windows",
        "compute": "cuda", "threads_can_use_it_for": ["compute", "drawing"]
    }]);
    assert_eq!(its.gpus(listed("00000000:01:00.0")), expected);

    let unknown = json!([{
        "maker": null, "memory_gb": null, "shares_system_memory": null, "driver": null,
        "driver_runs_on": "windows", "compute": null, "threads_can_use_it_for": null
    }]);
    for nvidia in [Nvidia::CantSay, Nvidia::Fails] {
        assert_eq!(its.gpus(nvidia), unknown);
    }
}

#[test]
fn a_card_of_nvidia_takes_its_driver_and_its_tool() {
    let its = Computer::new();
    let at = "0000:01:00.0";
    its.has_a_card(at, ["0x030000", "10de", "2208"], Some("nvidia"));
    its.has("dev/nvidiactl", "");
    its.has(
        "proc/driver/nvidia/version",
        "NVRM version: NVIDIA UNIX Open Kernel Module for x86_64  595.84  Release Build\nGCC version: 13.3.0",
    );
    let expected = json!([{
        "maker": "nvidia", "name": "GA102 [GeForce RTX 3080 Ti]", "memory_gb": 12,
        "shares_system_memory": false, "driver": "nvidia", "driver_version": "595.84",
        "driver_runs_on": "linux", "compute": "cuda",
        "threads_can_use_it_for": ["compute", "drawing"]
    }]);
    assert_eq!(its.gpus(listed("00000000:01:00.0")), expected);

    let information = format!("proc/driver/nvidia/gpus/{at}/information");
    its.has(
        &information,
        "Model: \t\t NVIDIA GeForce RTX 3080 Ti\nIRQ: 1\n",
    );
    let fails = its.gpus(Nvidia::Fails);
    assert_eq!(fails[0]["name"], "NVIDIA GeForce RTX 3080 Ti");
    assert_eq!(fails[0]["memory_gb"], Value::Null);
    assert_eq!(fails[0]["threads_can_use_it_for"], json!(["drawing"]));
    let cant_say = its.gpus(Nvidia::CantSay);
    assert_eq!(cant_say[0]["compute"], "cuda");
    assert_eq!(
        cant_say[0]["threads_can_use_it_for"],
        Value::Null,
        "its tool isn't there"
    );
}

#[test]
fn a_card_without_its_makers_driver_computes_nothing() {
    for (driver, said) in [(Some("nouveau"), "nouveau"), (None, "none")] {
        let its = Computer::new();
        its.has_a_card("0000:01:00.0", ["0x030000", "10de", "2208"], driver);
        let gpus = its.gpus(Nvidia::Fails);
        assert_eq!(gpus[0]["driver"], said);
        assert_eq!(gpus[0]["compute"], "none");
        assert_eq!(gpus[0]["threads_can_use_it_for"], json!([]));
    }
}

#[test]
fn a_board_without_pci_has_what_nvidias_tool_lists() {
    let its = Computer::new();
    fs::remove_dir_all(its.0.join("sys/bus/pci")).unwrap();
    assert_eq!(its.gpus(Nvidia::CantSay), Value::Null, "nobody could tell");
    let tegra = nvidia::read("00000000:00:00.0, Orin (nvgpu), [N/A]\n");
    let gpus = its.gpus(Nvidia::Lists(tegra));
    assert_eq!(gpus[0]["name"], "Orin (nvgpu)");
    assert_eq!(gpus[0]["memory_gb"], Value::Null);
    assert_eq!(gpus[0]["driver_runs_on"], "linux");
    let nowhere = || Nvidia::Lists(nvidia::read("[N/A], Orin (nvgpu), [N/A]\n"));
    assert_eq!(its.gpus(nowhere()), gpus, "it has no address to say");
    assert_eq!(gpus[0]["threads_can_use_it_for"], json!(["compute"]));
    its.has("dev/nvidiactl", "");
    let gpus = its.gpus(nowhere());
    assert_eq!(
        gpus[0]["threads_can_use_it_for"],
        json!(["compute", "drawing"])
    );
}

#[test]
fn what_isnt_a_gpu_isnt_one() {
    let its = Computer::new();
    assert_eq!(
        its.gpus(Nvidia::CantSay),
        json!([]),
        "none, and that's known"
    );
    its.has_a_card("0000:02:00.0", ["0x030000", "1a03", "2000"], Some("ast"));
    its.has_a_card(
        "0000:00:0b.0",
        ["0x120000", "8086", "7d1d"],
        Some("intel_vpu"),
    );
    assert_eq!(
        its.gpus(Nvidia::CantSay),
        json!([]),
        "a server's display, and an NPU"
    );
    its.has_a_card("0000:04:00.0", ["0x030000", "8086", "56a0"], Some("xe"));
    let gpus = its.gpus(Nvidia::CantSay);
    assert_eq!(gpus[0]["name"], "DG2 [Arc A770]");
    assert_eq!(gpus[0]["compute"], Value::Null);
    its.has_a_card("0000:05:00.0", ["0x030000", "8086", "ffff"], Some("xe"));
    assert_eq!(its.gpus(Nvidia::CantSay)[1]["name"], "8086:ffff");
}

#[test]
fn what_cant_be_read_is_unknown_and_not_none() {
    let its = Computer::new();
    its.has_a_card("0000:01:00.0", NVIDIA, Some("nvidia"));
    its.has_unreadable("sys/bus/pci/devices/0000:01:00.0/vendor");
    assert_eq!(its.gpus(Nvidia::CantSay), Value::Null);
    its.has_a_card("0000:02:00.0", ["0x030000", "8086", "56a0"], Some("xe"));
    let gpus = its.gpus(Nvidia::CantSay);
    assert_eq!(
        gpus.as_array().unwrap().len(),
        1,
        "what's known still counts"
    );

    let its = with_an_amd_chip();
    let bank = |at: u8| format!("sys/class/kfd/kfd/topology/nodes/1/mem_banks/{at}/properties");
    its.has_unreadable(&bank(1));
    let unknown = |its: &Computer| {
        let gpu = its.gpus(Nvidia::CantSay)[0].take();
        assert_eq!(gpu["architecture"], "gfx1151");
        assert_eq!(gpu["memory_gb"], Value::Null);
        assert_eq!(gpu["shares_system_memory"], Value::Null);
    };
    unknown(&its);
    let banks = its.0.join("sys/class/kfd/kfd/topology/nodes/1/mem_banks");
    fs::remove_dir_all(banks).unwrap();
    unknown(&its);
    its.has(&bank(0), "heap_type 0\nsize_in_bytes 67153973248\n");
    unknown(&its);
}

#[test]
fn no_card_on_pci_isnt_none_until_nvidias_tool_has_answered() {
    let its = Computer::new();
    its.has("sys/bus/pci/devices/0000:00:1f.0/vendor", "0x8086\n");
    its.has("sys/bus/pci/devices/0000:00:1f.0/class", "0x060100\n");
    assert_eq!(its.gpus(Nvidia::HasntAnswered), Value::Null);
    let none = json!([]);
    for answer in [Nvidia::Lists(vec![]), Nvidia::Fails, Nvidia::CantSay] {
        assert_eq!(its.gpus(answer), none);
    }
}

#[test]
fn a_name_thats_empty_isnt_a_name() {
    let its = with_an_amd_chip();
    its.has("proc/cpuinfo", "model name\t:  \n");
    its.has("usr/share/libdrm/amdgpu.ids", "1586,\tC1,\t\n");
    its.has("usr/share/hwdata/pci.ids", "1002  AMD\n\t1586  \n");
    let said = its.says(Nvidia::CantSay);
    assert_eq!(said.get("cpu"), None);
    assert_eq!(said["gpus"][0]["name"], "1002:1586");
    let read = nvidia::read("[N/A], [N/A], 81559\n00000000:0A:00.0, H100, PCIe, 81559\n");
    let listed = |at: Option<&str>, name: Option<&str>| Listed {
        at: at.map(str::to_owned),
        name: name.map(str::to_owned),
        memory_gb: Some(80),
    };
    let expected = [
        listed(None, None),
        listed(Some("0000:0a:00.0"), Some("H100, PCIe")),
    ];
    assert_eq!(read, expected);
}

async fn asked(finder: &mut Finder) -> Hardware {
    finder.doubts_what_it_didnt_find();
    finder.of_this_linux();
    let asks = finder.asks().expect("it's asked");
    assert!(finder.asks().is_none(), "once at a time");
    finder.hears(asks.answer().await);
    finder.of_this_linux()
}

#[tokio::test]
async fn whats_there_is_kept_and_whether_threads_can_open_it_is_seen_each_time() {
    let its = Computer::new();
    its.has_a_card("0000:01:00.0", NVIDIA, Some("nvidia"));
    its.has(
        "proc/driver/nvidia/gpus/0000:01:00.0/information",
        "Model: \t\t NVIDIA GeForce RTX 3080 Ti\nDevice Minor: \t 3\n",
    );
    let files = ["dev/nvidiactl", "dev/nvidia3"];
    files.iter().for_each(|file| its.has(file, ""));
    let mut finder = its.finder();
    let before = finder.of_this_linux();
    assert!(!before.still_looking && finder.asks().is_none(), "no tool");
    its.has_a_program("usr/bin/nvidia-smi", LISTS_ONE);
    let before = finder.of_this_linux();
    assert!(before.still_looking && !before.threads_can_run_cuda_or_rocm());
    let after = asked(&mut finder).await;
    assert!(!after.still_looking && after.threads_can_run_cuda_or_rocm());

    for file in files {
        its.lacks(file);
        finder.doubts_what_it_didnt_find();
        let shut = finder.of_this_linux();
        assert!(!shut.threads_can_run_cuda_or_rocm() && !shut.still_looking);
        assert_eq!(shut.gpus.unwrap()[0].memory_gb, Some(12), "it's there");
        its.has(file, "");
        assert_eq!(finder.of_this_linux(), after);
    }
    assert_eq!(its.times_asked(), 1);

    its.has_a_card("0000:02:00.0", NVIDIA, Some("nvidia"));
    assert!(finder.of_this_linux().still_looking, "it's another card");
}

#[tokio::test]
async fn what_the_tool_didnt_find_is_looked_for_again_at_the_next_connection() {
    let its = Computer::new();
    its.has_a_card("0000:01:00.0", NVIDIA, Some("nvidia"));
    its.has("dev/nvidiactl", "");
    let mut finder = its.finder();
    for says in [
        "echo \"couldn't communicate\"; exit 9",
        "echo 'No devices were found'",
    ] {
        its.has_a_program("usr/bin/nvidia-smi", says);
        let fails = asked(&mut finder).await;
        assert!(!fails.still_looking, "it has answered");
        let uses = fails.gpus.unwrap().remove(0).threads_can_use_it_for;
        assert_eq!(uses, Some(vec![Use::Drawing]));
        finder.doubts_what_it_didnt_find();
        assert!(finder.of_this_linux().still_looking);
    }
    its.has_a_program("usr/bin/nvidia-smi", LISTS_ONE);
    assert!(asked(&mut finder).await.threads_can_run_cuda_or_rocm());
}

#[tokio::test]
async fn in_wsl_its_windows_own_tool_or_else_the_one_on_path() {
    let its = Computer::new();
    its.has("dev/dxg", "");
    its.has_a_program("usr/bin/nvidia-smi", LISTS_ONE);
    let after = asked(&mut its.finder()).await;
    assert!(after.threads_can_run_cuda_or_rocm(), "as in a container");
    its.has_a_program("usr/lib/wsl/lib/nvidia-smi", "exit 9");
    let after = asked(&mut its.finder()).await;
    assert!(!after.threads_can_run_cuda_or_rocm(), "Windows' own counts");
}

fn on(its: &Computer, folder: &TestDir) -> LocalDevice {
    let local_device = test_worker::local_device(folder);
    *local_device.0.hardware.0.lock().unwrap() = its.finder();
    local_device
}

fn has_gpu(local_device: &LocalDevice) -> bool {
    local_device.info().tags.contains("gpu")
}

#[tokio::test]
async fn a_device_says_hello_with_what_it_has_by_then() {
    let (its, folder) = (Computer::new(), TestDir::new());
    its.has_a_card("0000:01:00.0", NVIDIA, Some("nvidia"));
    its.has("dev/nvidiactl", "");
    its.has_a_program("usr/bin/nvidia-smi", LISTS_ONE);
    let local_device = on(&its, &folder);
    for is_there in [true, false, true] {
        match is_there {
            true => its.has("dev/nvidiactl", ""),
            false => its.lacks("dev/nvidiactl"),
        }
        let (_session, mut reports) = local_device.open(None).await;
        let info = loop {
            if let Report::Hello { info, .. } = reports.recv().await.unwrap() {
                break info;
            }
        };
        assert_eq!(info.tags.contains("gpu"), is_there);
        assert!(!info.hardware.unwrap().still_looking);
    }
    assert_eq!(its.times_asked(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_tool_that_hangs_holds_up_one_hello_and_is_given_up_on() {
    let (its, folder) = (Computer::new(), TestDir::new());
    its.has_a_card("0000:01:00.0", NVIDIA, Some("nvidia"));
    its.has_a_program("usr/bin/nvidia-smi", "exec sleep 600");
    let local_device = on(&its, &folder);
    let still_looks = || local_device.info().hardware.unwrap().still_looking;
    let began = tokio::time::Instant::now();
    for _ in 0..3 {
        local_device.looks_at_its_hardware().await;
        assert!(still_looks() && !has_gpu(&local_device));
    }
    assert_eq!(began.elapsed().as_secs(), 10, "only the first one waits");
    until(async || still_looks(), |looks| !looks).await;
    let gpus = json!(local_device.info().hardware.unwrap().gpus);
    assert_eq!(gpus[0]["threads_can_use_it_for"], Value::Null);
    local_device.looks_at_its_hardware().await;
    assert!(still_looks(), "a new connection is a new try");
}

#[tokio::test]
async fn this_computer_says_what_it_has() {
    let mut finder = Finder::new();
    let mut hardware = finder.look();
    if let Some(asks) = finder.asks() {
        finder.hears(asks.answer().await);
        hardware = finder.look();
    }
    println!("{}", json!(hardware));
    assert!(!hardware.still_looking);
}
