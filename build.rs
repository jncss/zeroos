use std::{env, fs, path::Path, process::Command};

/// The code of the administration page. It is written in several files, which are joined here: the browser only
/// asks for one, `/app.js`.
///
/// They share everything, as if they were one. The order matters only for what is used while the
/// page is loading, which has to come before.
const SCRIPTS: [&str; 35] = [
    "start",
    // What the sections use.
    "crypto",
    "board",
    "elements",
    "dialogs",
    "restart",
    "transfers",
    "zip",
    "editor",
    "settings-file",
    "views",
    // The sections, in the order of the menu.
    "overview",
    "programs",
    "schedule",
    "files",
    // The databases are opened from the files.
    "database",
    "pages",
    "records",
    "structure",
    "values",
    "wifi",
    "network",
    "diagnosis",
    "speed",
    "connections",
    "devices",
    "services",
    "wake",
    "settings",
    "update",
    "backup",
    // The console and the logs show the same messages.
    "messages",
    "console",
    "logs",
    // The menu, and signing in.
    "page",
];

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/linker.ld");
    println!("cargo:rerun-if-changed=linker.ld");

    println!("cargo:rerun-if-changed=src/admin");
    let read = |path: &str| fs::read_to_string(format!("src/admin/{path}")).expect(path);
    let scripts = SCRIPTS.map(|name| read(&format!("app/{name}.js")));
    compress("app.js", &scripts.join("\n"));
    compress("style.css", &read("style.css"));
}

/// Leaves a file compressed, as the browsers can receive it: it takes up a quarter in the kernel.
fn compress(name: &str, content: &str) {
    let path = Path::new(&env::var("OUT_DIR").unwrap()).join(name);
    fs::write(&path, content).expect(name);
    // Without the name nor the date, so that the same files always give the same kernel.
    let gzip = Command::new("gzip").args(["-9nf"]).arg(&path).status();
    let is_done = gzip.expect("gzip is needed to build the kernel").success();
    assert!(is_done, "gzip cannot compress {name}");
}
