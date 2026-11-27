//! Console front-end for DeskShade. Run `deskshade-cli help`.
//! A separate console exe, because terminals don't wait for, or show the output of, the windowed
//! DeskShade.exe.

fn main() {
    std::process::exit(deskshade_lib::cli::main());
}
