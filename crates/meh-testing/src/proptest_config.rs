use proptest::test_runner::{Config, RngSeed};

const USUAL: u64 = 515;
const MORE_WITH_ANOTHER_SEED: u32 = 8;

pub fn proptest_config(cases: u32) -> Config {
    let usual = Config::default();
    let asked = std::env::var_os("PROPTEST_CASES").map(|_| usual.cases);
    let (seed, many) = match usual.rng_seed {
        RngSeed::Random => (USUAL, cases),
        RngSeed::Fixed(seed) => (seed, cases * MORE_WITH_ANOTHER_SEED),
    };
    Config {
        cases: asked.unwrap_or(many),
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        ..usual
    }
}
