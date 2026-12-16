//! Timers on the main thread, as the app had them with Slint.
//!
//! The callbacks stay on the main thread (they hold `Rc`s); a small clock thread only knows
//! when the next one is due and wakes the main thread then.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub enum TimerMode {
    Repeated,
}

type Callback = Rc<RefCell<dyn FnMut()>>;

struct Entry {
    due: Instant,
    every: Option<Duration>,
    f: Callback,
}

thread_local! {
    static TIMERS: RefCell<BTreeMap<u64, Entry>> = const { RefCell::new(BTreeMap::new()) };
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The soonest deadline, shared with the clock thread.
struct Clock {
    next: Mutex<Option<Instant>>,
    wake: Condvar,
}

fn clock() -> &'static Clock {
    static CLOCK: OnceLock<Clock> = OnceLock::new();
    CLOCK.get_or_init(|| {
        std::thread::Builder::new()
            .name("timers".into())
            .spawn(clock_thread)
            .expect("timer thread");
        Clock {
            next: Mutex::new(None),
            wake: Condvar::new(),
        }
    })
}

fn clock_thread() {
    let c = clock();
    let mut next = c.next.lock().unwrap();
    loop {
        match *next {
            None => next = c.wake.wait(next).unwrap(),
            Some(due) => {
                let now = Instant::now();
                if due > now {
                    next = c.wake.wait_timeout(next, due - now).unwrap().0;
                    continue;
                }
                *next = None;
                drop(next);
                // Not running yet: try again shortly.
                if super::invoke_from_event_loop(run_due).is_err() {
                    std::thread::sleep(Duration::from_millis(20));
                    *clock().next.lock().unwrap() = Some(Instant::now());
                }
                next = c.next.lock().unwrap();
            }
        }
    }
}

fn schedule() {
    let soonest = TIMERS.with(|t| t.borrow().values().map(|e| e.due).min());
    let c = clock();
    let mut next = c.next.lock().unwrap();
    if soonest.is_some() && (next.is_none() || soonest < *next) {
        *next = soonest;
        c.wake.notify_one();
    }
}

/// Runs every timer that is due (on the main thread).
fn run_due() {
    let now = Instant::now();
    let due: Vec<Callback> = TIMERS.with(|t| {
        let mut t = t.borrow_mut();
        let ids: Vec<u64> = t
            .iter()
            .filter(|(_, e)| e.due <= now)
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter_map(|id| {
                let e = t.get_mut(&id)?;
                let f = e.f.clone();
                match e.every {
                    Some(every) => e.due = now + every,
                    None => {
                        t.remove(&id);
                    }
                }
                Some(f)
            })
            .collect()
    });
    for f in due {
        // A timer that is already running (it called back into the loop) is skipped.
        if let Ok(mut f) = f.try_borrow_mut() {
            f();
        }
    }
    schedule();
}

/// A timer; dropping it stops it.
#[derive(Default)]
pub struct Timer {
    id: std::cell::Cell<Option<u64>>,
}

impl Timer {
    pub fn start(&self, mode: TimerMode, interval: Duration, f: impl FnMut() + 'static) {
        self.stop();
        let TimerMode::Repeated = mode;
        let id = add(interval, Some(interval), f);
        self.id.set(Some(id));
    }

    pub fn stop(&self) {
        if let Some(id) = self.id.take() {
            TIMERS.with(|t| t.borrow_mut().remove(&id));
        }
    }

    /// Runs `f` once after `delay`.
    pub fn single_shot(delay: Duration, f: impl FnOnce() + 'static) {
        let mut f = Some(f);
        add(delay, None, move || {
            if let Some(f) = f.take() {
                f()
            }
        });
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn add(delay: Duration, every: Option<Duration>, f: impl FnMut() + 'static) -> u64 {
    let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let f: Callback = Rc::new(RefCell::new(f));
    TIMERS.with(|t| {
        t.borrow_mut().insert(
            id,
            Entry {
                due: Instant::now() + delay,
                every,
                f,
            },
        )
    });
    schedule();
    id
}
