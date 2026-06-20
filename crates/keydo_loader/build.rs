use std::env;
use std::path::Path;

fn main() {
    let target = env::var("TARGET").or_else(|_| env::var("HOST")).unwrap();
    println!("cargo:rustc-env=BUILD_TARGET={}", target);

    // Bake in the absolute path to the keydo source tree's `runtime/` directory so
    // `kdc --install` can copy the curated runtime assets (queries, themes) into a
    // runtime dir the installed binary searches.
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let runtime_dir = Path::new(&manifest_dir).join("..").join("..").join("runtime");
    if let Ok(canonical) = std::fs::canonicalize(&runtime_dir) {
        println!("cargo:rustc-env=KEYDO_SOURCE_RUNTIME={}", canonical.display());
    }
}
