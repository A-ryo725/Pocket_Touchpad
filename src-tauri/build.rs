use std::path::Path;

fn main() {
    let dist = Path::new("../src-mobile/dist");
    // The phone page is embedded in the binary, so a changed page means a rebuild.
    println!("cargo:rerun-if-changed={}", dist.display());
    assert!(
        dist.join("index.html").is_file(),
        "src-mobile/dist/index.html is missing: run `pnpm --dir src-mobile build` first"
    );
}
