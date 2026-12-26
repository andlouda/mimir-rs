//! Work that may block, done one after the other in the order it was given.
//!
//! The runtime starts a blocking job on any thread that is free, so two jobs
//! given one right after the other can change places. For the record of the
//! agents that put an entry before the one it followed, and of two changes of
//! an isolation the older mark could be written last (found on 26 December
//! 2026 by a test that failed once under load).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use crate::writing::{queued, Queued};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Line {
    /// Held while a job runs: the next one is taken only by whoever has it.
    turn: Mutex<()>,
    waiting: Mutex<VecDeque<(Job, Queued)>>,
}

/// Jobs that write, in their order.
#[derive(Clone, Default)]
pub(crate) struct InOrder {
    line: Arc<Line>,
}

impl InOrder {
    /// Has the job done after everything given before it. Never waits. From
    /// within the runtime only. A job the end of the program leaves undone
    /// makes that end an unclean one ([`queued`]).
    pub(crate) fn push(&self, job: impl FnOnce() + Send + 'static) {
        let waiting = (Box::new(job) as Job, queued());
        self.line
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(waiting);
        let line = Arc::clone(&self.line);
        // One thread for each job, and each takes the oldest that waits.
        tokio::task::spawn_blocking(move || {
            let _turn = line.turn.lock().unwrap_or_else(PoisonError::into_inner);
            let next = line
                .waiting
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            if let Some((job, queued)) = next {
                job();
                queued.done();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a job is started on a thread of its own without its turn, or
    /// if a thread takes its own job and not the oldest.
    #[test]
    fn jobs_are_done_in_the_order_they_were_given() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .build()
            .unwrap();
        let (done, order) = std::sync::mpsc::channel();
        let jobs = InOrder::default();
        runtime.block_on(async {
            for number in 0..2_000 {
                let done = done.clone();
                jobs.push(move || done.send(number).unwrap());
            }
        });
        drop(done);
        let order: Vec<i32> = order.iter().collect();
        assert_eq!(order, (0..2_000).collect::<Vec<_>>());
    }
}
