use flate2::{Compression, write::GzEncoder};
use std::{env, fs, io::Write as _, path::Path};

const LICENSES: &str = "assets/licenses.json";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={LICENSES}");
    let to = Path::new(&env::var_os("OUT_DIR").unwrap()).join("licenses.gz");
    let mut packed = GzEncoder::new(vec![], Compression::best());
    packed.write_all(&fs::read(LICENSES).unwrap()).unwrap();
    fs::write(to, packed.finish().unwrap()).unwrap();
}
