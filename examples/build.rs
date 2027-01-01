fn main() {
    // The library tells where this file is: see ../programs/build.rs.
    println!("cargo:rustc-link-arg-bins=-Tprogram.ld");
    // Without this, segments are aligned to 64 KiB and the file fills up with zeros.
    println!("cargo:rustc-link-arg-bins=-zmax-page-size=4096");
    println!("cargo:rerun-if-changed=../programs/program.ld");
}
