use std::env;

fn main() {
    let target = env::var("TARGET").or_else(|_| env::var("HOST")).unwrap();
    println!("cargo:rustc-env=BUILD_TARGET={}", target);
}
