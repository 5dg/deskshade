// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `deskshade --set-password <rustdesk_id>` reads a password from stdin and stores it in the
    // OS credential store, so it never shows up in argv or shell history.
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 && args[1] == "--set-password" {
        std::process::exit(deskshade_lib::cli_set_password(args.get(2).map(String::as_str)));
    }
    // `deskshade --get-rustdesk` downloads and verifies the portable RustDesk, like the
    // in-app "Get RustDesk" button.
    if args.len() >= 2 && args[1] == "--get-rustdesk" {
        std::process::exit(deskshade_lib::cli_get_rustdesk());
    }
    deskshade_lib::run()
}
