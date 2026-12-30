use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const MACHO_FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_ALIGN_BYTES: usize = 1 << 14;
const MIN_MACOS_VERSION: &str = "14.0";
const ZIG_PATH_ENV: &str = "CARGO_ZIGBUILD_ZIG_PATH";

struct Arch {
    darwin_name: &'static str,
    zig_arch: &'static str,
    cpu_type: [u32; 2],
}

const ARCHS: [Arch; 2] = [
    Arch {
        darwin_name: "x86_64",
        zig_arch: "x86_64",
        cpu_type: [0x0100_0007, 3],
    },
    Arch {
        darwin_name: "arm64",
        zig_arch: "aarch64",
        cpu_type: [0x0100_000c, 0],
    },
];

fn main() {
    let sources = ["port_interpose", "sandbox_probe"];
    for name in sources {
        println!("cargo:rerun-if-changed=src/{name}.c");
    }
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "macos" {
        return;
    }
    let [library, program] = sources;
    build_universal_binary(library, &["-dynamiclib"]);
    build_universal_binary(program, &[]);
}

fn build_universal_binary(name: &str, flags: &[&str]) {
    let to = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(name);
    let source = format!("src/{name}.c");
    let slices = ARCHS.map(|arch| {
        let out = to.with_extension(arch.darwin_name);
        compile(&arch, &source, flags, &out);
        (arch.cpu_type, fs::read(out).unwrap())
    });
    fs::write(to, assemble_fat_binary(&slices)).unwrap();
}

fn compile(arch: &Arch, source: &str, flags: &[&str], to: &Path) {
    let mut compiler = match env::var("HOST").unwrap().contains("apple") {
        true => {
            let mut cc = Command::new("cc");
            let oldest = format!("-mmacosx-version-min={MIN_MACOS_VERSION}");
            cc.env_remove("SDKROOT")
                .args(["-arch", arch.darwin_name, &oldest]);
            cc
        }
        false => {
            let zig =
                env::var_os(ZIG_PATH_ENV).expect("scripts/mehd.sh builds mehd for a Mac elsewhere");
            let mut zig = Command::new(zig);
            let target = format!("{}-macos.{MIN_MACOS_VERSION}", arch.zig_arch);
            zig.args(["cc", "-target", &target]);
            zig
        }
    };
    compiler
        .args(["-Os", "-Wall", "-Wextra", "-Werror"])
        .args(flags)
        .args(["-o".as_ref(), to.as_os_str(), source.as_ref()]);
    let ended = compiler.status();
    let ended = ended.unwrap_or_else(|error| panic!("couldn't run {compiler:?}: {error}"));
    assert!(ended.success(), "{compiler:?} failed");
}

fn assemble_fat_binary(slices: &[([u32; 2], Vec<u8>)]) -> Vec<u8> {
    let count = u32::try_from(slices.len()).unwrap();
    let mut header: Vec<u8> = [MACHO_FAT_MAGIC, count].map(u32::to_be_bytes).concat();
    let mut image = vec![0; FAT_ALIGN_BYTES];
    for ([cpu_type, cpu_subtype], slice) in slices {
        let [offset, size] = [image.len(), slice.len()].map(|it| u32::try_from(it).unwrap());
        let entry = [
            *cpu_type,
            *cpu_subtype,
            offset,
            size,
            FAT_ALIGN_BYTES.trailing_zeros(),
        ];
        header.extend(entry.map(u32::to_be_bytes).concat());
        image.extend(slice);
        image.resize(image.len().next_multiple_of(FAT_ALIGN_BYTES), 0);
    }
    image[..header.len()].copy_from_slice(&header);
    image
}
