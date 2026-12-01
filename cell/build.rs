// The connection rows this release carries (deploy/providers), compiled in
// as one JSON list (`OUT_DIR/providers.json`, read by src/config.rs): a
// deployment's `FRAGMENT_PROVIDERS` picks them by name, so its Worker
// variable carries its picks and not the rows (FIN-857), and the rows it
// reads are those its deploy checked (`devstack::rows::release`, which
// xtask reads too). Compiled in rather than a Static Asset: the cell reads
// its configuration synchronously, once an isolate (src/config.rs).
use std::path::Path;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    // relative, so the folder watched is this checkout's (cargo resolves it
    // against the package), whatever a kept target directory last built
    println!("cargo:rerun-if-changed=../{}", fragment_devstack::rows::DIR);
    let rows = fragment_devstack::rows::release(&Path::new(&manifest).join("..")).unwrap_or_else(|e| panic!("the release's rows: {e:#}"));
    std::fs::write(Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("providers.json"), rows).expect("write providers.json");
}
