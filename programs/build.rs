fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    // Cargo also passes this one on to the programs that use the library, wherever they are. The
    // name of the file must not be that of the kernel, linker.ld: the linker looks first in the
    // directory where it runs.
    println!("cargo:rustc-link-search={dir}");
    // There are none here until somebody adds them, and then Cargo does not accept these two.
    if std::path::Path::new("src/bin").exists() {
        println!("cargo:rustc-link-arg-bins=-Tprogram.ld");
        // Without this, segments are aligned to 64 KiB and the file fills up with zeros.
        println!("cargo:rustc-link-arg-bins=-zmax-page-size=4096");
    }
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=program.ld");
}
