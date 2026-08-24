//! Turns system time into video time. Video time starts at the first frame and skips pauses.

use std::sync::Mutex;

/// Nanoseconds on the clock ScreenCaptureKit uses for its timestamps.
pub(crate) fn now() -> i64 {
    const CLOCK_UPTIME_RAW: u32 = 8;
    unsafe extern "C" {
        safe fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    clock_gettime_nsec_np(CLOCK_UPTIME_RAW) as i64
}

#[derive(Default)]
pub(crate) struct Timeline(Mutex<Marks>);

#[derive(Clone, Copy, Default)]
struct Marks {
    start: Option<i64>,
    paused_at: Option<i64>,
    resumed_at: i64,
    /// Total length of the finished pauses.
    paused: i64,
}

impl Timeline {
    fn marks(&self) -> Marks {
        *self.0.lock().unwrap()
    }

    /// Makes `time` the start of the video, unless it has already started.
    pub fn start(&self, time: i64) {
        self.0.lock().unwrap().start.get_or_insert(time);
    }

    /// The video time at `time`, or `None` before the video and during a pause.
    /// Sound that began just before the first frame gets a negative time.
    pub fn at(&self, time: i64) -> Option<i64> {
        let marks = self.marks();
        if marks.paused_at.is_some() || time < marks.resumed_at {
            return None;
        }
        Some(time - marks.start? - marks.paused)
    }

    /// The current length of the video. It stands still during a pause.
    pub fn length(&self) -> i64 {
        let marks = self.marks();
        let end = marks.paused_at.unwrap_or_else(now);
        marks.start.map_or(0, |start| end - start - marks.paused)
    }

    pub fn is_paused(&self) -> bool {
        self.marks().paused_at.is_some()
    }

    pub fn pause(&self) {
        let mut marks = self.0.lock().unwrap();
        marks.paused_at.get_or_insert_with(now);
    }

    pub fn resume(&self) {
        let mut marks = self.0.lock().unwrap();
        if let Some(paused_at) = marks.paused_at.take() {
            marks.resumed_at = now();
            marks.paused += marks.resumed_at - paused_at;
        }
    }
}
