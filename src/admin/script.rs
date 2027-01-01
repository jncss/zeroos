//! The code of the page. It is written in several files, which the kernel joins when it is built:
//! the browser only asks for one, `/app.js`.
//!
//! They share everything, as if they were one. The order matters only for what is used while the
//! page is loading, which has to come before.

macro_rules! join {
    ($first:literal $(, $name:literal)* $(,)?) => {
        concat!(
            include_str!(concat!("app/", $first, ".js"))
            $(, "\n", include_str!(concat!("app/", $name, ".js")))*
        )
    };
}

pub const SCRIPT: &[u8] = join!(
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
    "wifi",
    "settings",
    "update",
    "backup",
    // The console and the logs show the same messages.
    "messages",
    "console",
    "logs",
    // The menu, and signing in.
    "page",
)
.as_bytes();
