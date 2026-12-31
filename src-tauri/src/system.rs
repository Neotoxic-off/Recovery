use std::ffi::OsStr;
use std::io;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs a program of the `System32` folder and returns what it prints.
pub fn run<S: AsRef<OsStr>>(
    program: &str,
    arguments: impl IntoIterator<Item = S>,
) -> io::Result<Vec<u8>> {
    let root = std::env::var("SystemRoot").map_err(io::Error::other)?;
    // The full path matters: this process runs as administrator.
    let output = Command::new(format!(r"{root}\System32\{program}"))
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!("{program}: {message}")));
    }
    Ok(output.stdout)
}
