//! Reads the locked versions of chrono and jiff, so that the output can say
//! which two versions were compared.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=Cargo.lock");
    let lock = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("Cargo.lock");
    let text = fs::read_to_string(lock).unwrap_or_default();
    for (name, var) in [("chrono", "DECHRONO_CHRONO"), ("jiff", "DECHRONO_JIFF")] {
        let key = format!("name = \"{name}\"\nversion = \"");
        let v = text
            .replace("\r\n", "\n")
            .split_once(&key)
            .and_then(|(_, t)| t.split('"').next().map(str::to_string))
            .unwrap_or_else(|| "unknown".into());
        println!("cargo:rustc-env={var}={v}");
    }
}
