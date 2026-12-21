use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const FAT: u32 = 0xcafe_babe;
const PAGE: usize = 1 << 14;
const OLDEST_SYSTEM: &str = "12.0";
const ZIG: &str = "CARGO_ZIGBUILD_ZIG_PATH";

struct Chip {
    name: &'static str,
    of_zig: &'static str,
    kind: [u32; 2],
}

const CHIPS: [Chip; 2] = [
    Chip {
        name: "x86_64",
        of_zig: "x86_64",
        kind: [0x0100_0007, 3],
    },
    Chip {
        name: "arm64",
        of_zig: "aarch64",
        kind: [0x0100_000c, 0],
    },
];

fn main() {
    let sources = ["ports_from_the_block", "tries_to_get_out"];
    println!("cargo:rerun-if-changed=build.rs");
    for name in sources {
        println!("cargo:rerun-if-changed=src/{name}.c");
    }
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "macos" {
        return;
    }
    let [library, program] = sources;
    make(library, &["-dynamiclib"]);
    make(program, &[]);
}

fn make(name: &str, how: &[&str]) {
    let to = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(name);
    let source = format!("src/{name}.c");
    let built = CHIPS.map(|chip| {
        let to = to.with_extension(chip.name);
        compile(&chip, &source, how, &to);
        (chip.kind, fs::read(to).unwrap())
    });
    fs::write(to, for_every_chip(&built)).unwrap();
}

fn compile(chip: &Chip, source: &str, how: &[&str], to: &Path) {
    let mut compiler = match env::var("HOST").unwrap().contains("apple") {
        true => {
            let mut cc = Command::new("cc");
            let oldest = format!("-mmacosx-version-min={OLDEST_SYSTEM}");
            cc.env_remove("SDKROOT").args(["-arch", chip.name, &oldest]);
            cc
        }
        false => {
            let zig = env::var_os(ZIG).expect("scripts/mehd.sh builds mehd for a Mac elsewhere");
            let mut zig = Command::new(zig);
            let target = format!("{}-macos.{OLDEST_SYSTEM}", chip.of_zig);
            zig.args(["cc", "-target", &target]);
            zig
        }
    };
    compiler
        .args(["-Os", "-Wall", "-Wextra", "-Werror"])
        .args(how)
        .args(["-o".as_ref(), to.as_os_str(), source.as_ref()]);
    let ended = compiler.status();
    let ended = ended.unwrap_or_else(|error| panic!("couldn't run {compiler:?}: {error}"));
    assert!(ended.success(), "{compiler:?} failed");
}

fn for_every_chip(built: &[([u32; 2], Vec<u8>)]) -> Vec<u8> {
    let amount = u32::try_from(built.len()).unwrap();
    let mut head: Vec<u8> = [FAT, amount].map(u32::to_be_bytes).concat();
    let mut whole = vec![0; PAGE];
    for ([kind, subkind], one) in built {
        let [at, long] = [whole.len(), one.len()].map(|it| u32::try_from(it).unwrap());
        let says = [*kind, *subkind, at, long, PAGE.trailing_zeros()];
        head.extend(says.map(u32::to_be_bytes).concat());
        whole.extend(one);
        whole.resize(whole.len().next_multiple_of(PAGE), 0);
    }
    whole[..head.len()].copy_from_slice(&head);
    whole
}
