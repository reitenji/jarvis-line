//! A dedicated CLI child owns one transfer. Closing its stdin requests cancellation.
//! The installer still owns staging, verification and publication.
use std::{
    io::{self, Read, Write},
    process::Child,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    time::Duration,
};
static ACTIVE: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static DONE: AtomicU64 = AtomicU64::new(0);

pub fn run(id: &str) -> Result<(), String> {
    #[cfg(unix)]
    use crate::voice_setup::assets::VOICES;
    #[cfg(windows)]
    use crate::windows::models::pins::VOICES;
    let v = VOICES
        .iter()
        .find(|v| v.id == id)
        .ok_or("Unknown package.")?;
    TOTAL.store(v.assets.iter().map(|a| a.bytes).sum(), Relaxed);
    ACTIVE.store(true, Relaxed);
    std::thread::Builder::new()
        .spawn(|| {
            let _ = io::stdin().read(&mut [0]);
            CANCEL.store(true, Relaxed);
        })
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    crate::voice_setup::do_install(id, true, true)?;
    #[cfg(windows)]
    crate::windows::models::repair(&crate::windows::store::Paths::load()?, id)?;
    println!("100");
    Ok(())
}
pub fn check() -> io::Result<()> {
    if CANCEL.load(Relaxed) {
        return Err(io::Error::other("Download cancelled."));
    }
    Ok(())
}
pub fn progress(bytes: u64) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let last = DONE.fetch_add(bytes, Relaxed);
    let total = TOTAL.load(Relaxed);
    let pct = |n: u64| (n * 98 / total).min(98);
    if pct(last) != pct(last + bytes) {
        let _ = writeln!(io::stdout(), "{}", pct(last + bytes));
    }
}
pub fn copy(child: &mut Child, out: &mut std::fs::File, limit: u64) -> io::Result<u64> {
    if !ACTIVE.load(Relaxed) {
        return io::copy(&mut child.stdout.take().unwrap().take(limit + 1), out);
    }
    let mut input = child.stdout.take().unwrap().take(limit + 1);
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    let reader = std::thread::spawn(move || loop {
        let mut chunk = vec![0; 65536];
        match input.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => chunk.truncate(n),
            Err(e) => {
                let _ = tx.send(Err(e));
                break;
            }
        }
        if tx.send(Ok(chunk)).is_err() {
            break;
        }
    });
    let result = (|| {
        let mut n = 0;
        loop {
            check()?;
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(data) => {
                    let data = data?;
                    out.write_all(&data)?;
                    n += data.len() as u64;
                    progress(data.len() as u64);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Ok(n),
            }
        }
    })();
    drop(rx);
    if result.is_err() {
        let _ = child.kill();
    }
    reader
        .join()
        .map_err(|_| io::Error::other("Download interrupted."))?;
    result
}
