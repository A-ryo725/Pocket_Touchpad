use std::path::Path;

fn main() {
    for package in ["src-mobile", "src-desktop"] {
        let dist = Path::new("..").join(package).join("dist");
        // Both pages are embedded in the binary, so a changed page means a rebuild.
        println!("cargo:rerun-if-changed={}", dist.display());
        assert!(
            dist.join("index.html").is_file(),
            "{package}/dist/index.html is missing: run `pnpm build:web` first"
        );
    }
    load_late();
    tauri_build::build();
}

/// Not every edition of Windows has the libraries for video. Loaded only when
/// used, they do not keep the app from starting there.
fn load_late() {
    let target = |name: &str| std::env::var(format!("CARGO_CFG_TARGET_{name}"));
    if target("OS").as_deref() == Ok("windows") && target("ENV").as_deref() == Ok("msvc") {
        for name in ["mfplat.dll", "d3dcompiler_47.dll"] {
            println!("cargo:rustc-link-arg=/DELAYLOAD:{name}");
        }
        println!("cargo:rustc-link-arg=delayimp.lib");
    }
}
