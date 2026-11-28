use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const PARALLELISM: usize = 4;
const PER_SCOPE_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(debug_assertions)]
#[derive(Clone, Default)]
pub(crate) struct ScopeDelayTestControl {
    scope_id: Option<String>,
    delay_ms: Option<u64>,
}

#[cfg(debug_assertions)]
impl ScopeDelayTestControl {
    pub(crate) fn new(scope_id: Option<String>, delay_ms: Option<u64>) -> Self {
        Self { scope_id, delay_ms }
    }
}

#[cfg(not(debug_assertions))]
#[derive(Clone, Default)]
pub(crate) struct ScopeDelayTestControl;

/// A deadline owned by one scope execution. Queue time is deliberately excluded:
/// the clock starts only after a worker claims the scope.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScopeDeadline {
    expires_at: Instant,
}

impl ScopeDeadline {
    fn from_now(timeout: Duration) -> Self {
        Self {
            expires_at: Instant::now() + timeout,
        }
    }

    pub(crate) fn is_expired(self) -> bool {
        Instant::now() >= self.expires_at
    }

    #[cfg(debug_assertions)]
    fn remaining(self) -> Duration {
        self.expires_at.saturating_duration_since(Instant::now())
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum ScopeExecution<T> {
    Completed(T),
    TimedOut,
}

/// Execute indexed jobs with a bounded scoped worker pool and return results in
/// input order, independent of completion order. Scoped threads are joined before
/// this function returns; no timeout path can leave detached work behind.
pub(crate) fn run_ordered<T, F>(job_count: usize, run: F) -> Vec<ScopeExecution<T>>
where
    T: Send,
    F: Fn(usize, ScopeDeadline) -> T + Sync,
{
    if job_count == 0 {
        return Vec::new();
    }

    let worker_count = PARALLELISM.min(job_count);
    let next_job = AtomicUsize::new(0);
    let batches = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let run = &run;
            let next_job = &next_job;
            handles.push(scope.spawn(move || {
                let mut batch = Vec::new();
                loop {
                    let index = next_job.fetch_add(1, Ordering::Relaxed);
                    if index >= job_count {
                        break;
                    }
                    let deadline = ScopeDeadline::from_now(PER_SCOPE_TIMEOUT);
                    let result = run(index, deadline);
                    let execution = if deadline.is_expired() {
                        ScopeExecution::TimedOut
                    } else {
                        ScopeExecution::Completed(result)
                    };
                    batch.push((index, execution));
                }
                batch
            }));
        }

        handles
            .into_iter()
            .map(|handle| match handle.join() {
                Ok(batch) => batch,
                Err(payload) => std::panic::resume_unwind(payload),
            })
            .collect::<Vec<_>>()
    });

    let mut ordered = std::iter::repeat_with(|| None)
        .take(job_count)
        .collect::<Vec<_>>();
    for (index, execution) in batches.into_iter().flatten() {
        ordered[index] = Some(execution);
    }
    ordered
        .into_iter()
        .map(|entry| entry.expect("every claimed multi-scope job returns exactly once"))
        .collect()
}

/// Deterministic integration-test seam for completion-order and timeout tests.
/// It is unavailable in release builds and wakes in short intervals so the same
/// scope deadline still bounds the injected delay.
#[cfg(debug_assertions)]
pub(crate) fn maybe_delay_scope_for_test(
    scope_id: &str,
    deadline: ScopeDeadline,
    control: &ScopeDelayTestControl,
) {
    if control.scope_id.as_deref() != Some(scope_id) {
        return;
    }
    let Some(delay) = control.delay_ms.map(Duration::from_millis) else {
        return;
    };
    let started = Instant::now();
    loop {
        let elapsed = started.elapsed();
        if elapsed >= delay || deadline.is_expired() {
            return;
        }
        let delay_left = delay.saturating_sub(elapsed);
        let sleep_for = delay_left
            .min(deadline.remaining())
            .min(Duration::from_millis(10));
        if sleep_for.is_zero() {
            thread::yield_now();
        } else {
            thread::sleep(sleep_for);
        }
    }
}

#[cfg(not(debug_assertions))]
pub(crate) fn maybe_delay_scope_for_test(
    _scope_id: &str,
    _deadline: ScopeDeadline,
    _control: &ScopeDelayTestControl,
) {
}

#[cfg(test)]
mod tests {
    use super::{PARALLELISM, ScopeExecution, run_ordered};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    fn update_max(maximum: &AtomicUsize, value: usize) {
        let mut seen = maximum.load(Ordering::Relaxed);
        while value > seen {
            match maximum.compare_exchange_weak(seen, value, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return,
                Err(actual) => seen = actual,
            }
        }
    }

    #[test]
    fn results_keep_input_order_while_completion_order_reverses() {
        let active = AtomicUsize::new(0);
        let maximum = AtomicUsize::new(0);
        let executions = run_ordered(8, |index, _deadline| {
            let now_active = active.fetch_add(1, Ordering::SeqCst) + 1;
            update_max(&maximum, now_active);
            thread::sleep(Duration::from_millis(((8 - index) * 10) as u64));
            active.fetch_sub(1, Ordering::SeqCst);
            index
        });

        assert_eq!(maximum.load(Ordering::SeqCst), PARALLELISM);
        assert_eq!(
            executions,
            (0..8).map(ScopeExecution::Completed).collect::<Vec<_>>()
        );
    }

    #[test]
    fn timeout_is_classified_at_each_worker_completion() {
        let executions = run_ordered(2, |index, deadline| {
            if index == 0 {
                while !deadline.is_expired() {
                    thread::yield_now();
                }
            }
            index
        });
        assert_eq!(executions[0], ScopeExecution::TimedOut);
        assert_eq!(executions[1], ScopeExecution::Completed(1));
    }

    #[test]
    fn queued_job_receives_a_fresh_deadline_when_claimed() {
        // With more jobs than workers, the last job can start only after a
        // worker finishes one of the initial jobs.
        let executions = run_ordered(PARALLELISM + 1, |index, deadline| {
            if index < PARALLELISM {
                thread::sleep(Duration::from_millis(10));
            }
            deadline.expires_at
        });
        let completed = executions
            .into_iter()
            .map(|execution| match execution {
                ScopeExecution::Completed(value) => value,
                ScopeExecution::TimedOut => panic!("wide-margin queue test timed out"),
            })
            .collect::<Vec<_>>();
        assert!(completed[PARALLELISM] > *completed[..PARALLELISM].iter().min().unwrap());
    }
}
