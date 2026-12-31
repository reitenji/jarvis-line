//! The local opt-in survives updates. The mixer only lives for this session.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

const ACTIVE: u8 = 1;
const FAILED: u8 = 2;
const DONE: u8 = 3;
const UNSUPPORTED: u8 = 5;
const DIFFERENT_OUTPUT: u8 = 6;
const CLEANUP_FAILED: u8 = 7;

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Stage {
    #[default]
    Off,
    Review,
    Starting,
    On,
    Stopping,
    Unavailable,
    Unsupported,
    DifferentOutput,
    RestartRequired,
}

#[derive(Default)]
pub(crate) struct Control {
    stop: AtomicBool,
    status: AtomicU8,
}

#[derive(Default)]
pub(crate) struct Session {
    pub(crate) stage: Stage,
    task: Option<Arc<Control>>,
    requested: bool,
}

pub(crate) fn remembered() -> bool {
    unsafe extern "C" {
        fn JLRememberedDucking() -> bool;
    }
    !cfg!(test)
        && !std::env::args_os().any(|arg| arg == "--runtime")
        && unsafe { JLRememberedDucking() }
}

pub(crate) fn remember(enabled: bool) -> bool {
    unsafe extern "C" {
        fn JLRememberDucking(enabled: bool) -> bool;
    }
    cfg!(test)
        || (!std::env::args_os().any(|arg| arg == "--runtime")
            && unsafe { JLRememberDucking(enabled) })
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(t) = &self.task {
            t.stop.store(true, Ordering::Release);
        }
    }
}

impl Session {
    pub(crate) fn needs_poll(&self) -> bool {
        self.task.is_some()
    }

    pub(crate) fn enabled(&self) -> bool {
        matches!(self.stage, Stage::Starting | Stage::On)
    }

    pub(crate) fn requested(&self) -> bool {
        self.requested
    }

    pub(crate) fn stop_processing(&mut self) {
        if let Some(t) = &self.task {
            t.stop.store(true, Ordering::Release);
            self.stage = Stage::Stopping;
        }
    }

    pub(crate) fn toggle(&mut self) {
        if self.requested {
            self.requested = false;
            self.stop_processing();
            if self.task.is_none() && self.stage != Stage::RestartRequired {
                self.stage = Stage::Off;
            }
        } else if self.stage == Stage::Review {
            self.cancel_review();
        } else if self.stage == Stage::Off {
            self.stage = Stage::Review;
        }
    }

    pub(crate) fn cancel_review(&mut self) {
        if self.stage == Stage::Review {
            self.stage = Stage::Off;
        }
    }

    pub(crate) fn confirm(&mut self) -> Option<Arc<Control>> {
        if self.stage != Stage::Review {
            return None;
        }
        Some(self.begin())
    }

    pub(crate) fn restore(&mut self, saved: bool) -> Option<Arc<Control>> {
        (saved && self.stage == Stage::Off).then(|| self.begin())
    }

    fn begin(&mut self) -> Arc<Control> {
        self.requested = true;
        self.stage = Stage::Starting;
        let task = Arc::new(Control::default());
        self.task = Some(task.clone());
        task
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some(task) = &self.task else { return false };
        let old = self.stage;
        match task.status.load(Ordering::Acquire) {
            0 | ACTIVE if old == Stage::Stopping => (),
            0 => self.stage = Stage::Starting,
            ACTIVE => self.stage = Stage::On,
            status => {
                self.task = None;
                self.stage = match status {
                    CLEANUP_FAILED => Stage::RestartRequired,
                    _ if !self.requested => Stage::Off,
                    _ if old == Stage::Stopping => Stage::DifferentOutput,
                    DONE => Stage::Unavailable,
                    UNSUPPORTED => Stage::Unsupported,
                    DIFFERENT_OUTPUT => Stage::DifferentOutput,
                    _ => Stage::Unavailable,
                };
            }
        }
        old != self.stage
    }
}

#[cfg(not(test))]
pub(crate) fn start(task: Arc<Control>, marker: std::path::PathBuf, output: String) {
    use std::ffi::c_void;
    struct Worker {
        task: Arc<Control>,
        marker: std::path::PathBuf,
    }
    // Synchronous control thread only. Never touch the filesystem on the audio thread.
    extern "C" fn tick(ptr: *const c_void, active: bool) -> i32 {
        let w = unsafe { &*ptr.cast::<Worker>() };
        if w.task.stop.load(Ordering::Acquire) {
            return -1;
        }
        w.task
            .status
            .store(if active { ACTIVE } else { 0 }, Ordering::Release);
        if !active {
            return 0;
        }
        i32::from(crate::shell::playback(&w.marker).is_some())
    }
    unsafe extern "C" {
        fn JLRunDucking(
            output: *const u8,
            len: usize,
            context: *const c_void,
            tick: extern "C" fn(*const c_void, bool) -> i32,
        ) -> u8;
    }
    let w = Worker {
        task: task.clone(),
        marker,
    };
    if std::thread::Builder::new()
        .name("Jarvis ducking".into())
        .spawn(move || {
            // The bridge returns only after removing the device callback.
            let result =
                unsafe { JLRunDucking(output.as_ptr(), output.len(), (&raw const w).cast(), tick) };
            w.task.status.store(result, Ordering::Release);
        })
        .is_err()
    {
        task.status.store(FAILED, Ordering::Release);
    }
}

#[cfg(test)]
pub(crate) fn start(task: Arc<Control>, _: std::path::PathBuf, _: String) {
    // UI tests must never open the real audio route.
    task.status.store(FAILED, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ducking_preference_survives_restart_update_and_output_failure() {
        let mut first = Session::default();
        assert!(first.restore(false).is_none());
        first.toggle();
        first.cancel_review();
        assert!(!first.requested());
        first.toggle();
        let task = first.confirm().unwrap();
        let saved = first.requested();
        drop(first);
        assert!(task.stop.load(Ordering::Acquire));

        let mut next = Session::default();
        let resumed = next.restore(saved).expect("resume after upgrade");
        assert!(next.restore(saved).is_none());
        assert!(next.enabled());
        resumed.status.store(DIFFERENT_OUTPUT, Ordering::Release);
        next.poll();
        assert!(!next.enabled());
        assert!(next.requested());
        next.toggle();
        assert!(!next.requested());
        assert!(Session::default().restore(next.requested()).is_none());
    }

    #[test]
    fn ducking_manual_enable_requires_confirmation() {
        let mut session = Session::default();
        assert!(!session.enabled());
        assert!(session.confirm().is_none());
        session.toggle();
        assert_eq!(session.stage, Stage::Review);
        assert!(!session.enabled());
        session.cancel_review();
        assert!(session.confirm().is_none());
        session.toggle();
        let first = session.confirm().unwrap();
        assert!(session.enabled());
        assert!(session.confirm().is_none());
        session.toggle();
        assert!(first.stop.load(Ordering::Acquire));
        assert!(!session.enabled());
        first.status.store(ACTIVE, Ordering::Release);
        session.poll();
        assert_ne!(session.stage, Stage::On);
        first.status.store(DONE, Ordering::Release);
        session.poll();
        assert_eq!(session.stage, Stage::Off);
        assert!(session.confirm().is_none());
    }
    #[test]
    fn ducking_silence_preserves_consent_until_audio_or_stop() {
        let mut s = Session::default();
        s.toggle();
        let task = s.confirm().unwrap();
        for _ in 0..300 {
            task.status.store(0, Ordering::Release);
            s.poll();
            assert!(s.enabled() && s.needs_poll());
            assert_ne!(s.stage, Stage::On);
        }
        task.status.store(ACTIVE, Ordering::Release);
        s.poll();
        assert_eq!(s.stage, Stage::On);
        task.status.store(0, Ordering::Release);
        s.poll();
        s.toggle();
        assert!(task.stop.load(Ordering::Acquire));
        s.poll();
        assert_eq!(s.stage, Stage::Stopping);
        task.status.store(DONE, Ordering::Release);
        s.poll();
        assert_eq!(s.stage, Stage::Off);
    }
    #[test]
    fn ducking_fails_closed_and_release_stops_processing() {
        for (status, expected) in [
            (UNSUPPORTED, Stage::Unsupported),
            (DIFFERENT_OUTPUT, Stage::DifferentOutput),
        ] {
            let mut s = Session::default();
            s.toggle();
            let task = s.confirm().unwrap();
            task.status.store(status, Ordering::Release);
            assert!(s.poll());
            assert_eq!(s.stage, expected);
            assert!(!s.needs_poll());
            assert!(!s.enabled());
        }
        let mut s = Session::default();
        s.toggle();
        let task = s.confirm().unwrap();
        task.status.store(ACTIVE, Ordering::Release);
        assert!(s.poll());
        assert_eq!(s.stage, Stage::On);
        drop(s);
        assert!(task.stop.load(Ordering::Acquire));
    }
    #[test]
    fn ducking_cleanup_failure_blocks_a_second_route() {
        let mut s = Session::default();
        s.toggle();
        let task = s.confirm().unwrap();
        s.toggle();
        task.status.store(CLEANUP_FAILED, Ordering::Release);
        assert!(s.poll());
        s.toggle();
        assert_eq!(s.stage, Stage::RestartRequired);
        assert!(s.confirm().is_none());
    }

    #[test]
    fn ducking_error_never_retries_on_its_own() {
        let mut s = Session::default();
        s.toggle();
        let task = s.confirm().unwrap();
        task.status.store(FAILED, Ordering::Release);
        s.poll();
        assert_eq!(s.stage, Stage::Unavailable);
        assert!(!s.enabled());
        assert!(s.confirm().is_none());
        assert!(s.requested());
        s.toggle();
        assert_eq!(s.stage, Stage::Off);
        s.toggle();
        assert_eq!(s.stage, Stage::Review);
        assert!(!s.enabled());
    }
}
