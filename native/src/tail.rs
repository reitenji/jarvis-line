//! Positioned reads from the open transcript inode; no record bytes survive a poll.
#![cfg(unix)]

use std::fs::File;
use std::io::{self, ErrorKind};
use std::os::fd::{BorrowedFd, RawFd};
use std::os::unix::fs::FileExt;
use std::ptr;

const MAX_RECORD: usize = 1024 * 1024;

pub struct Tail {
    file: File,
    offset: u64,
    pending: usize,
    limit: usize,
}

impl Tail {
    pub fn from_offset(file: File, offset: u64) -> Self {
        Self {
            file,
            offset,
            pending: 0,
            limit: MAX_RECORD,
        }
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }
    pub fn pending(&self) -> usize {
        self.pending
    }

    // One poll consumes at most limit + 1 bytes, just like readline(limit + 1).
    pub fn poll(&mut self, mut emit: impl FnMut(&[u8])) -> io::Result<bool> {
        let mut scratch = [0; 8192];
        let mut consumed = 0;
        while consumed <= self.limit {
            let size = scratch.len().min(self.limit + 1 - consumed);
            let count = match self
                .file
                .read_at(&mut scratch[..size], self.offset + consumed as u64)
            {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                result => result?,
            };
            if count == 0 {
                break;
            }
            if let Some(i) = scratch[..count].iter().position(|&b| b == b'\n') {
                let length = self.pending + consumed + i + 1;
                if length <= self.limit {
                    if length == i + 1 {
                        emit(&scratch[..=i]);
                    } else {
                        // Reassemble only after a newline establishes a valid record length.
                        let mut record = vec![0; length];
                        self.file
                            .read_exact_at(&mut record, self.offset - self.pending as u64)?;
                        emit(&record);
                    }
                }
                self.offset += (consumed + i + 1) as u64;
                self.pending = 0;
                return Ok(true);
            }
            consumed += count;
        }
        self.offset += consumed as u64;
        self.pending = (self.pending + consumed).min(self.limit + 1);
        Ok(consumed != 0)
    }
}

/// # Safety
/// fd must remain open for the duration of this call. The caller owns the
/// returned cursor and must pass it to tail_close exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvis_line_tail_open(fd: RawFd, offset: i64, limit: usize) -> *mut Tail {
    if fd < 0 || offset < 0 || limit > MAX_RECORD {
        return ptr::null_mut();
    }
    let Ok(fd) = (unsafe { BorrowedFd::borrow_raw(fd) }).try_clone_to_owned() else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Tail {
        file: File::from(fd),
        offset: offset as u64,
        pending: 0,
        limit,
    }))
}

/// Returns 0 for idle, 1 for progress (including a discarded record), -1 on error.
/// # Safety
/// cursor must be exclusively borrowed from tail_open; emit may only borrow its
/// bytes during the call and must not reenter or close the cursor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvis_line_tail_next(
    cursor: *mut Tail,
    emit: extern "C" fn(*const u8, usize),
) -> i32 {
    let Some(tail) = (unsafe { cursor.as_mut() }) else {
        return -1;
    };
    match tail.poll(|bytes| emit(bytes.as_ptr(), bytes.len())) {
        Ok(progress) => i32::from(progress),
        Err(_) => -1,
    }
}

/// # Safety
/// cursor must come from tail_open and may not be used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn jarvis_line_tail_close(cursor: *mut Tail) {
    if !cursor.is_null() {
        drop(unsafe { Box::from_raw(cursor) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::io::{Seek, Write};

    #[test]
    fn overlong_partial_only_keeps_a_saturated_count_and_recovers() {
        let path = std::env::temp_dir().join(format!("jl-tail-{}", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .open(&path)
            .unwrap();
        fs::remove_file(path).unwrap();
        file.write_all(&[b'x'; 96]).unwrap();
        let mut tail = Tail {
            file: file.try_clone().unwrap(),
            offset: 0,
            pending: 0,
            limit: 7,
        };
        for _ in 0..12 {
            assert!(tail.poll(|_| panic!("unexpected record")).unwrap());
            assert_eq!(tail.pending, 8);
        }
        assert!(!tail.poll(|_| unreachable!()).unwrap());
        assert_eq!(file.stream_position().unwrap(), 96);
        file.write_all(b"\nok\n").unwrap();
        assert!(tail.poll(|_| panic!("oversized record")).unwrap());
        let mut result = Vec::new();
        assert!(tail.poll(|line| result.extend_from_slice(line)).unwrap());
        assert_eq!(result, b"ok\n");
        assert!(!tail.poll(|_| unreachable!()).unwrap());
    }
}
