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
    tauri_build::build();
}
