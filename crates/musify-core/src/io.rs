//! Threads for blocking work (server requests, files, database), so the UI thread never waits.

use std::sync::OnceLock;

use crossbeam_channel::{Sender, unbounded};

type Job = Box<dyn FnOnce() + Send>;

/// Requests to one server at a time stay well below this; covers have threads of their own.
const THREADS: usize = 8;
const COVER_THREADS: usize = 6;

fn pool(name: &'static str, threads: usize) -> Sender<Job> {
    let (tx, rx) = unbounded::<Job>();
    for i in 0..threads {
        let rx = rx.clone();
        std::thread::Builder::new()
            .name(format!("musify-{name}-{i}"))
            .spawn(move || {
                for job in rx {
                    // A panicking job must not take the thread with it.
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                        log::error!("a background job panicked");
                    }
                }
            })
            .expect("spawn I/O thread");
    }
    tx
}

/// Runs `job` on an I/O thread.
pub fn run(job: impl FnOnce() + Send + 'static) {
    static POOL: OnceLock<Sender<Job>> = OnceLock::new();
    let _ = POOL.get_or_init(|| pool("io", THREADS)).send(Box::new(job));
}

/// Runs `job` on one of the threads for images, so that a page full of covers never holds up requests.
pub fn run_cover(job: impl FnOnce() + Send + 'static) {
    static POOL: OnceLock<Sender<Job>> = OnceLock::new();
    let _ = POOL
        .get_or_init(|| pool("cover", COVER_THREADS))
        .send(Box::new(job));
}

/// Runs `job` after the ones given here before: reports to the server must not overtake each other.
pub fn run_ordered(job: impl FnOnce() + Send + 'static) {
    static REPORTS: OnceLock<Ordered> = OnceLock::new();
    REPORTS.get_or_init(|| Ordered::new("reports")).run(job);
}

/// A thread of its own for jobs that have to run one after the other.
pub struct Ordered(Sender<Job>);

impl Ordered {
    pub fn new(name: &'static str) -> Self {
        Self(pool(name, 1))
    }

    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(job));
    }
}
