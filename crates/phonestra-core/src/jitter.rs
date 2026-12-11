//! Video jitter buffer (D-006: one implementation in the core, so both apps behave the same).
//!
//! A pts-paced release queue. With `delay_ms == 0` it is a passthrough: every frame is released
//! immediately, with no thread and no copy. That is the USB default. With a delay, frame *n* is
//! released at `t0 + (pts_n - pts_0) + delay`, where `t0` is the local receive time of the first
//! frame after a [`crate::video::VideoConfig`]. A frame that arrives later than its slot is
//! released at once. If the queue runs more than `2 × delay` behind, the clock is re-anchored on
//! the newest frame, dropping nothing (decoders need every frame). Config events are never
//! delayed relative to the frames that follow them.
//!
//! "Runs behind" is measured per frame at arrival: how far its slot is from `arrival + delay`.
//! A frame more than `2 × delay` late for that target (a stall drained the buffer), or held more
//! than `2 × delay` beyond it (the anchor frame itself arrived late), re-anchors the clock on it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crate::video::VideoEvent;

type Emit = Box<dyn Fn(VideoEvent) + Send>;

pub struct Pacer {
    delay_ms: u32,
    mode: Mode,
}

enum Mode {
    /// `delay_ms == 0`: `push` calls `emit` directly. The mutex only makes `Pacer` `Sync`; it is
    /// uncontended (one reader thread pushes).
    Inline { emit: Mutex<Option<Emit>> },
    Thread { tx: Mutex<Option<Sender<(VideoEvent, Instant)>>>, closed: Arc<AtomicBool>, handle: Mutex<Option<JoinHandle<()>>>, thread_id: ThreadId },
}

impl Pacer {
    /// `emit` receives every event in the original order: inline from `push` when
    /// `delay_ms == 0`, otherwise from the pacer's own thread.
    pub fn new(delay_ms: u32, emit: Box<dyn Fn(VideoEvent) + Send>) -> Self {
        if delay_ms == 0 {
            return Pacer { delay_ms, mode: Mode::Inline { emit: Mutex::new(Some(emit)) } };
        }
        let (tx, rx) = mpsc::channel();
        let closed = Arc::new(AtomicBool::new(false));
        let delay = Duration::from_millis(delay_ms as u64);
        let thread_closed = closed.clone();
        let handle = thread::Builder::new()
            .name("phonestra-pacer".into())
            .spawn(move || run(rx, delay, emit, thread_closed))
            .expect("spawn pacer thread");
        let thread_id = handle.thread().id();
        Pacer { delay_ms, mode: Mode::Thread { tx: Mutex::new(Some(tx)), closed, handle: Mutex::new(Some(handle)), thread_id } }
    }

    /// The configured delay.
    pub fn delay_ms(&self) -> u32 {
        self.delay_ms
    }

    /// Feed events as they arrive.
    pub fn push(&self, event: VideoEvent) {
        match &self.mode {
            Mode::Inline { emit } => {
                if let Some(emit) = lock(emit).as_ref() {
                    emit(event);
                }
            }
            Mode::Thread { tx, .. } => {
                if let Some(tx) = lock(tx).as_ref() {
                    let _ = tx.send((event, Instant::now()));
                }
            }
        }
    }

    /// Stop the pacer thread (if any); queued events are dropped.
    pub fn close(&self) {
        match &self.mode {
            Mode::Inline { emit } => {
                lock(emit).take();
            }
            Mode::Thread { tx, closed, handle, thread_id } => {
                closed.store(true, Ordering::SeqCst);
                lock(tx).take(); // wakes the thread: the channel disconnects
                if thread::current().id() != *thread_id
                    && let Some(h) = lock(handle).take() {
                        let _ = h.join();
                    }
            }
        }
    }
}

impl Drop for Pacer {
    fn drop(&mut self) {
        self.close();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

struct Anchor {
    t0: Instant,
    pts0: u64,
}

/// Release time of a frame, re-anchoring if it is more than `2 × delay` off its target.
fn slot(anchor: &mut Option<Anchor>, pts: u64, arrival: Instant, delay: Duration) -> Instant {
    let a = anchor.get_or_insert(Anchor { t0: arrival, pts0: pts });
    let offset_us = pts as i128 - a.pts0 as i128;
    let base = if offset_us >= 0 {
        a.t0 + Duration::from_micros(offset_us as u64)
    } else {
        a.t0.checked_sub(Duration::from_micros((-offset_us) as u64)).unwrap_or(a.t0)
    };
    let slot = base + delay;
    let target = arrival + delay;
    let off = if slot > target { slot - target } else { target - slot };
    if off > delay * 2 {
        crate::debug!("jitter buffer re-anchored ({} ms off)", off.as_millis());
        *anchor = Some(Anchor { t0: arrival, pts0: pts });
        return target;
    }
    slot
}

fn run(rx: Receiver<(VideoEvent, Instant)>, delay: Duration, emit: Emit, closed: Arc<AtomicBool>) {
    let mut anchor: Option<Anchor> = None;
    // Events with their release time, in arrival order.
    let mut queue: VecDeque<(VideoEvent, Instant)> = VecDeque::new();
    let mut disconnected = false;
    loop {
        if closed.load(Ordering::SeqCst) {
            return;
        }
        // Release everything that is due, in order.
        let now = Instant::now();
        while let Some((_, at)) = queue.front() {
            if *at > now {
                break;
            }
            let (event, _) = queue.pop_front().expect("front exists");
            if closed.load(Ordering::SeqCst) {
                return;
            }
            emit(event);
        }
        if disconnected && queue.is_empty() {
            return;
        }
        let incoming = match queue.front() {
            Some((_, at)) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    disconnected = true;
                    None
                }
            },
            None if disconnected => return,
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            },
        };
        if let Some((event, arrival)) = incoming {
            let at = match &event {
                VideoEvent::Config(_) => {
                    // Released right after the frames queued before it; the next frame
                    // re-anchors the clock.
                    anchor = None;
                    queue.back().map_or(arrival, |(_, at)| (*at).max(arrival))
                }
                VideoEvent::Frame(f) => {
                    let at = slot(&mut anchor, f.pts_us, arrival, delay);
                    // Never before an earlier event (keeps the order if pts go backwards).
                    queue.back().map_or(at, |(_, prev)| at.max(*prev))
                }
            };
            queue.push_back((event, at));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::{VideoCodec, VideoConfig, VideoFrame};

    fn frame(pts_us: u64) -> VideoEvent {
        VideoEvent::Frame(VideoFrame { data: vec![pts_us as u8], pts_us, key_frame: false, received_us: 0 })
    }

    fn config(width: u32) -> VideoEvent {
        VideoEvent::Config(VideoConfig { codec: VideoCodec::H265, width, height: 8, parameter_sets: vec![], raw: vec![] })
    }

    fn label(e: &VideoEvent) -> String {
        match e {
            VideoEvent::Config(c) => format!("c{}", c.width),
            VideoEvent::Frame(f) => format!("f{}", f.pts_us),
        }
    }

    type Log = Arc<Mutex<Vec<(String, Instant, ThreadId)>>>;

    fn recorder() -> (Log, Emit) {
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        (log, Box::new(move |e| l.lock().unwrap().push((label(&e), Instant::now(), thread::current().id()))))
    }

    #[test]
    fn zero_delay_is_inline_passthrough() {
        let (log, emit) = recorder();
        let p = Pacer::new(0, emit);
        p.push(config(1));
        p.push(frame(0));
        p.push(frame(16_000));
        // Delivered synchronously, on this thread, before push returned.
        let got = log.lock().unwrap().clone();
        assert_eq!(got.iter().map(|g| g.0.clone()).collect::<Vec<_>>(), ["c1", "f0", "f16000"]);
        assert!(got.iter().all(|g| g.2 == thread::current().id()));
        p.close();
        p.push(frame(1));
        assert_eq!(log.lock().unwrap().len(), 3);
    }

    // Timing on shared CI machines is unreliable (sleeps overshoot by tens of ms), so the
    // release-time rule is tested deterministically through `slot`, and the threaded pacer only
    // for order, "never early" and a generous lateness bound.

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn slot_follows_pts_spacing_plus_delay() {
        let t0 = Instant::now();
        let delay = 40 * MS;
        let mut a = None;
        // First frame anchors the clock: released one delay after it arrived.
        assert_eq!(slot(&mut a, 1_000_000, t0, delay), t0 + 40 * MS);
        // Later frames keep the pts spacing, whenever they arrive (within 2 x delay).
        assert_eq!(slot(&mut a, 1_020_000, t0 + 3 * MS, delay), t0 + 60 * MS);
        assert_eq!(slot(&mut a, 1_040_000, t0 + 70 * MS, delay), t0 + 80 * MS);
    }

    #[test]
    fn slot_late_frame_keeps_its_slot_so_it_goes_out_at_once() {
        let t0 = Instant::now();
        let delay = 30 * MS;
        let mut a = None;
        slot(&mut a, 0, t0, delay);
        // pts 50 ms → slot 80 ms; it arrives at 90 ms: 40 ms off the 120 ms target (< 2 x delay),
        // so the slot (already past) stands and the queue releases it immediately.
        assert_eq!(slot(&mut a, 50_000, t0 + 90 * MS, delay), t0 + 80 * MS);
    }

    #[test]
    fn slot_far_behind_reanchors() {
        let t0 = Instant::now();
        let delay = 20 * MS;
        let mut a = None;
        slot(&mut a, 0, t0, delay);
        // A stall: pts 10 ms arrives at 150 ms. Its slot (30 ms) is 140 ms before arrival + delay
        // (> 2 x delay): re-anchor on it, so it waits one delay again instead of running unbuffered.
        assert_eq!(slot(&mut a, 10_000, t0 + 150 * MS, delay), t0 + 170 * MS);
        // And the next frame is paced from the new anchor.
        assert_eq!(slot(&mut a, 20_000, t0 + 151 * MS, delay), t0 + 180 * MS);
    }

    #[test]
    fn slot_anchor_held_too_long_reanchors() {
        let t0 = Instant::now();
        let delay = 20 * MS;
        let mut a = None;
        // The anchor frame itself arrived late; the next frame (pts +100 ms) arrives right after,
        // so its slot would hold it ~100 ms beyond arrival + delay: re-anchor instead.
        slot(&mut a, 0, t0, delay);
        assert_eq!(slot(&mut a, 100_000, t0 + MS, delay), t0 + 21 * MS);
    }

    #[test]
    fn threaded_pacer_keeps_order_and_is_never_early() {
        let (log, emit) = recorder();
        let p = Pacer::new(40, emit);
        let start = Instant::now();
        p.push(config(1));
        p.push(frame(1_000_000));
        p.push(frame(1_020_000)); // +20 ms
        p.push(frame(1_040_000)); // +40 ms
        p.push(config(2)); // after the queued frames; resets the anchor
        p.push(frame(9_000_000));
        // Wait until everything is out (bounded), however slow the machine is.
        let deadline = Instant::now() + Duration::from_secs(5);
        while log.lock().unwrap().len() < 6 && Instant::now() < deadline {
            thread::sleep(5 * MS);
        }
        p.close();
        let got = log.lock().unwrap().clone();
        assert_eq!(got.iter().map(|g| g.0.clone()).collect::<Vec<_>>(), ["c1", "f1000000", "f1020000", "f1040000", "c2", "f9000000"]);
        assert!(got.iter().all(|g| g.2 != thread::current().id()));
        let ms = |i: usize| got[i].1.duration_since(start).as_millis() as i64;
        // Never early (frames 1–3 are due at 40, 60, 80 ms; f9000000 one delay after its arrival).
        for (i, due) in [(1, 40), (2, 60), (3, 80), (5, 40)] {
            assert!(ms(i) >= due - 1, "event {i} at {} ms, due at {due}", ms(i));
        }
        // Not absurdly late either (generous: CI machines stall).
        assert!(ms(5) < 1000, "last event at {} ms", ms(5));
    }

    #[test]
    fn close_drops_queue_and_stops_emitting() {
        let (log, emit) = recorder();
        // A long delay so a slow machine can't reach the frame's slot before close().
        let p = Pacer::new(3000, emit);
        p.push(config(1));
        p.push(frame(0));
        let deadline = Instant::now() + Duration::from_secs(2);
        while log.lock().unwrap().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        p.close();
        let n = log.lock().unwrap().len();
        assert_eq!(n, 1, "only the config was due");
        p.push(frame(1));
        thread::sleep(Duration::from_millis(250));
        assert_eq!(log.lock().unwrap().len(), 1);
    }
}
