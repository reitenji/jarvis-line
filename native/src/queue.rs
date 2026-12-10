use std::{cmp::Reverse, slice};

/// Format an untrusted field for a single human-readable status row, never for speech.
pub fn display_field(value: &str) -> String {
    value.chars().take(80).map(|c| {
        if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}') {
            char::REPLACEMENT_CHARACTER
        } else {
            c
        }
    }).collect()
}

// Only scheduling metadata crosses the ABI: no paths, transcript, or spoken text.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Job {
    pub enqueued: i64,
    pub expires: i64,
    pub priority: u8,
    pub same_session: u8,
    pub same_message: u8,
    pub same_attention: u8,
}

fn choose(
    jobs: &[Job],
    operation: u8,
    priority: u8,
    now: Option<i64>,
    stale: i64,
) -> (Vec<usize>, usize) {
    let mut keep: Vec<usize> = jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| {
            if j.expires != 0 && now.is_some_and(|t| j.expires <= t) {
                return false;
            }
            if operation == 1 {
                return true;
            }
            if j.enqueued < stale || j.same_message != 0 {
                return false;
            }
            j.same_session == 0
                || match priority {
                    1 => false,
                    2 => j.priority == 1 || (j.priority == 2 && j.same_attention == 0),
                    _ => j.priority != 0,
                }
        })
        .map(|(i, _)| i)
        .collect();
    if operation == 1 {
        let selected = keep
            .iter()
            .enumerate()
            .min_by_key(|&(_, &i)| {
                (
                    Reverse(jobs[i].priority),
                    jobs[i].same_session,
                    jobs[i].enqueued,
                    i,
                )
            })
            .map(|(slot, _)| slot);
        return match selected {
            Some(slot) => {
                let winner = keep.remove(slot);
                (keep, winner)
            }
            None => (keep, usize::MAX),
        };
    }
    // The caller supplies the new job as the last array element. It is considered
    // for capacity eviction too, but must never be filtered out as its own duplicate.
    (keep, usize::MAX)
}

/// Returns surviving indices in FIFO order and (for dequeue) the selected index.
///
/// # Safety
/// Caller supplies n initialized Jobs, n writable index slots and one writable
/// selected index. The buffers must not overlap and must be valid for this call.
#[no_mangle]
pub unsafe extern "C" fn jarvis_queue_v1(
    rows: *const Job,
    n: usize,
    operation: u8,
    now: i64,
    has_now: u8,
    stale: i64,
    limit: usize,
    out: *mut usize,
    selected: *mut usize,
) -> isize {
    if rows.is_null()
        || out.is_null()
        || selected.is_null()
        || n > 4096
        || operation > 1
        || (operation == 0 && n == 0)
    {
        return -1;
    }
    let jobs = unsafe { slice::from_raw_parts(rows, n) };
    let now = (has_now != 0).then_some(now);
    let (mut keep, winner) = if operation == 0 {
        let i = n - 1;
        let (mut kept, winner) = choose(&jobs[..i], 0, jobs[i].priority, now, stale);
        kept.push(i);
        if limit != 0 && kept.len() > limit {
            let mut drops = kept.clone();
            drops.sort_unstable_by_key(|&k| (jobs[k].priority, jobs[k].enqueued, k));
            drops.truncate(kept.len() - limit);
            drops.sort_unstable();
            kept.retain(|k| drops.binary_search(k).is_err());
        }
        (kept, winner)
    } else {
        choose(jobs, 1, 0, now, stale)
    };
    let len = keep.len();
    for (index, value) in keep.drain(..).enumerate() {
        unsafe {
            out.add(index).write(value);
        }
    }
    unsafe {
        selected.write(winner);
    }
    len as isize
}
