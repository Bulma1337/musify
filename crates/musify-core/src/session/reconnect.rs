//! Waits out the pauses between reconnect attempts, on a thread of its own.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard};

#[derive(Default)]
pub(super) struct Timer {
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    due: Option<Instant>,
    closed: bool,
}

impl Timer {
    /// Starts the thread, which calls `on_due` whenever a scheduled pause is over, until `close`.
    pub(super) fn start(self: &Arc<Self>, on_due: impl Fn() + Send + 'static) {
        let timer = Arc::clone(self);
        std::thread::Builder::new()
            .name("musify-reconnect".into())
            .spawn(move || timer.run(on_due))
            .expect("spawn reconnect thread");
    }

    fn run(&self, on_due: impl Fn()) {
        let mut state = self.state.lock();
        while !state.closed {
            let due = state.due;
            match due {
                None => self.wake.wait(&mut state),
                Some(due) if Instant::now() < due => {
                    self.wake.wait_until(&mut state, due);
                }
                Some(_) => {
                    state.due = None;
                    // The attempt schedules the next pause itself.
                    MutexGuard::unlocked(&mut state, &on_due);
                }
            }
        }
    }

    /// Replaces a pause that is still running.
    pub(super) fn schedule(&self, pause: Duration) {
        self.state.lock().due = Some(Instant::now() + pause);
        self.wake.notify_one();
    }

    pub(super) fn cancel(&self) {
        self.state.lock().due = None;
        self.wake.notify_one();
    }

    /// Ends the thread. It is not joined: the last owner of the session may be the thread itself.
    pub(super) fn close(&self) {
        self.state.lock().closed = true;
        self.wake.notify_one();
    }
}
