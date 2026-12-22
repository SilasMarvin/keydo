use std::env;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

fn main() -> io::Result<()> {
    println!("cargo::rustc-env=BUILD_TARGET={}", env::var("TARGET").unwrap());
    println!("cargo::rerun-if-changed=runtime");

    let mut paths = Vec::new();
    collect(Path::new("runtime/queries"), &mut paths)?;
    collect(Path::new("runtime/themes"), &mut paths)?;
    paths.sort_unstable();

    let mut index = String::from("bundle!(\n");
    for path in paths {
        index.push_str(&format!("    {path:?},\n"));
    }
    index.push_str(");\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("assets.rs"), index)
}

fn collect(dir: &Path, paths: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(&path, paths)?;
        } else if kind.is_file()
            && (matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("toml" | "scm" | "license")
            ) || entry.file_name() == "LICENSE")
        {
            let relative = path.strip_prefix("runtime").unwrap();
            paths.push(relative.to_str().expect("UTF-8 runtime path").replace('\\', "/"));
        }
    }
    Ok(())
}
