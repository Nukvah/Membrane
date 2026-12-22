#![no_main]
//! Every target is this file, built under the target's name.

use libfuzzer_sys::fuzz_target;
use membrane_engine::fuzz;

const NAME: &str = env!("CARGO_BIN_NAME");

fuzz_target!(
    init: {
        // The good input to start from.
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("corpus")
            .join(NAME);
        std::fs::create_dir_all(&corpus).unwrap();
        for (i, e) in fuzz::examples(NAME).iter().enumerate() {
            std::fs::write(corpus.join(format!("example-{i}")), e).unwrap();
        }
    },
    |data: &[u8]| fuzz::run(NAME, data)
);
