use flate2::{Compression, write::GzEncoder};
use meh_version::{VERSION, Version};
use std::{env, fs, io::Write as _, path::Path};

const LICENSES: &str = "assets/licenses.json";

fn main() {
    for file in ["build.rs", "windows/meh.rc", "icons/meh.ico", LICENSES] {
        println!("cargo:rerun-if-changed={file}");
    }
    pack_licenses();
    let [major, minor, patch, build] = Version::own().four_numbers();
    let numbers = format!("NUMBERS={major},{minor},{patch},{build}");
    let version = format!("VERSION={VERSION}");
    embed_resource::compile("windows/meh.rc", [numbers, version])
        .manifest_optional()
        .unwrap();
}

fn pack_licenses() {
    let to = Path::new(&env::var_os("OUT_DIR").unwrap()).join("licenses.gz");
    let mut packed = GzEncoder::new(vec![], Compression::best());
    packed.write_all(&fs::read(LICENSES).unwrap()).unwrap();
    fs::write(to, packed.finish().unwrap()).unwrap();
}
