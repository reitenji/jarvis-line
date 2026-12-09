use std::{
    env,
    fs::OpenOptions,
    io::{self, Write},
};

// An inaudible external TTS program used only by the packaged CLI tests.
fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let path = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    let line = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    let mut out = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(out, "{line}")
}
