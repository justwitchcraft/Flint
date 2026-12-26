//! The command `flint` in a terminal on Windows. The program with the window is `flint.exe`, and a
//! terminal neither waits for such programs nor shows what they say. This becomes `flint.com`,
//! which terminals find first, and which does both.

use std::process::{Command, exit};

fn main() {
    let program = std::env::current_exe().map(|path| path.with_extension("exe"));
    let status = program.and_then(|p| Command::new(p).args(std::env::args_os().skip(1)).status());
    match status {
        Ok(status) => exit(status.code().unwrap_or(1)),
        Err(why) => {
            eprintln!("Could not start flint.exe: {why}");
            exit(1);
        }
    }
}
