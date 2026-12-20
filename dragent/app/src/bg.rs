//! Fire-and-forget background work.
//!
//! `std::thread::spawn` is unsupported on wasm32 (`operation not supported on
//! this platform`) and panics at runtime, aborting the module. The web viewer
//! never runs this background work (command execution, HTTP posts, watchers are
//! all gated), so on wasm `detach` simply drops the closure. On native each job
//! runs on a thread of its own, as before, but threads are reused: a finished
//! worker waits a while for the next job instead of exiting, so the frequent
//! short jobs (activity polls, history reads, diff fetches) stop creating and
//! tearing down a thread each. A job never waits behind another one: when no
//! worker is free a new thread starts, exactly as a plain spawn would.
pub fn detach<F: FnOnce() + Send + 'static>(f: F) {
    #[cfg(not(target_family = "wasm"))]
    {
        workers::run(Box::new(f));
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = f;
    }
}

#[cfg(not(target_family = "wasm"))]
mod workers {
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::time::Duration;

    type Job = Box<dyn FnOnce() + Send + 'static>;

    /// How long an idle worker waits for another job before its thread exits.
    const IDLE: Duration = Duration::from_secs(30);

    #[derive(Default)]
    struct State {
        jobs: VecDeque<Job>,
        /// Workers waiting for a job.
        idle: usize,
    }

    struct Pool {
        state: Mutex<State>,
        wake: Condvar,
    }

    fn pool() -> &'static Pool {
        static POOL: OnceLock<Pool> = OnceLock::new();
        POOL.get_or_init(|| Pool {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        })
    }

    pub(super) fn run(job: Job) {
        let pool = pool();
        let mut state = pool.state.lock().unwrap_or_else(|e| e.into_inner());
        state.jobs.push_back(job);
        // More jobs queued than workers waiting: start one, so nothing waits.
        if state.jobs.len() > state.idle {
            drop(state);
            if std::thread::Builder::new().spawn(work).is_err() {
                // No thread could be made; run the job inline rather than lose it.
                let job = pool
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .jobs
                    .pop_back();
                if let Some(job) = job {
                    job();
                }
            }
        } else {
            pool.wake.notify_one();
        }
    }

    fn work() {
        let pool = pool();
        let mut state = pool.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(job) = state.jobs.pop_front() {
                drop(state);
                // A panicking job ends only itself, as its own thread would.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                state = pool.state.lock().unwrap_or_else(|e| e.into_inner());
                continue;
            }
            state.idle += 1;
            let (next, waited) = pool
                .wake
                .wait_timeout(state, IDLE)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
            state.idle -= 1;
            if waited.timed_out() && state.jobs.is_empty() {
                return;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Arc, Barrier};

        #[test]
        fn jobs_never_wait_behind_a_blocked_one() {
            // Eight jobs that each wait for all the others: only finishes if
            // every one gets a thread at the same time.
            let barrier = Arc::new(Barrier::new(8));
            let (tx, rx) = mpsc::channel();
            for _ in 0..8 {
                let barrier = barrier.clone();
                let tx = tx.clone();
                super::run(Box::new(move || {
                    barrier.wait();
                    let _ = tx.send(());
                }));
            }
            for _ in 0..8 {
                rx.recv_timeout(std::time::Duration::from_secs(10))
                    .expect("a job was left waiting");
            }
        }

        #[test]
        fn a_panicking_job_does_not_stop_later_ones() {
            let done = Arc::new(AtomicUsize::new(0));
            let (tx, rx) = mpsc::channel();
            super::run(Box::new(|| panic!("job failed on purpose")));
            for _ in 0..20 {
                let done = done.clone();
                let tx = tx.clone();
                super::run(Box::new(move || {
                    done.fetch_add(1, Ordering::SeqCst);
                    let _ = tx.send(());
                }));
            }
            for _ in 0..20 {
                rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            }
            assert_eq!(done.load(Ordering::SeqCst), 20);
        }
    }
}

/// Run blocking work (host RPCs, file system scans) on its own thread and
/// await its result. View and model `spawn` futures run on a small shared
/// async pool, the same one that drives timers and every other background
/// follow-up; a blocking call made inside one of those futures holds a pool
/// thread for as long as it blocks. At launch, re-attaching a few dozen
/// restored terminals to a slow host used to occupy the whole pool that way,
/// and everything else waited behind it.
///
/// A worker that stops without answering (a panic) reports an error.
pub fn run_result<T, F>(
    f: F,
) -> impl std::future::Future<Output = Result<T, String>> + Send + 'static
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = futures::channel::oneshot::channel();
    detach(move || {
        let _ = tx.send(f());
    });
    async move {
        rx.await
            .unwrap_or_else(|_| Err("background worker stopped".to_string()))
    }
}
