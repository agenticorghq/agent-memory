//! Threads that run one pass of a model together, and don't wait long for one that has lost its core.
//!
//! On a busy machine the scheduler pauses each thread for a few milliseconds at a time, which is as long
//! as a whole pass takes. Threads that wait for each other after every layer (as a fork-join pool does)
//! are then all as late as the one that is paused. So here no thread is special:
//!
//! - A pass is a row of steps. The parts of a step are pure functions of the state before it, and their
//!   results together make the next state ([`Pass`]).
//! - Every thread does the same ([`Job::carry`]): it takes a part of the current step, and whoever completes
//!   the last part builds the next state. A thread that finds all parts taken waits for the others, but only for
//!   as long as a part should take. Then it does one again that is not done yet. The first result counts, and both
//!   are equal.
//!
//! The pass goes on as long as any one of its threads has a core. The caller is one of them, so it does not
//! depend on the helpers at all, and the result is the same whoever computes it. An idle helper sleeps.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Parts of a step for each thread of the crew. With more, a paused thread holds less of the step, and
/// doing its part again takes less time.
const SHARES: usize = 4;

/// How long a thread without a part looks for the next step before it sleeps. Waking up takes about as long.
const SPIN: Duration = Duration::from_micros(100);

/// How long the first part of a step may take before another thread does it again.
const FIRST: Duration = Duration::from_millis(5);

pub(crate) trait Pass: Send + Sync + 'static {
    type State: Send + Sync + 'static;

    /// Into how many parts step `step` is cut, 0 when the pass is over. Equal parts should be `most` at most.
    fn parts(&self, step: usize, state: &Self::State, most: usize) -> usize;

    /// How much work part `part` is next to the others of its step.
    fn work(&self, _step: usize, _part: usize) -> u64 {
        1
    }

    /// Part `part` of `of`.
    fn part(&self, step: usize, state: &Self::State, part: usize, of: usize) -> Vec<f32>;

    /// The state after `step`, from the results of all its parts in order.
    fn next(&self, step: usize, state: &Self::State, parts: Vec<Vec<f32>>) -> Self::State;
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Stage<S> {
    step: usize,
    state: S,
    /// Parts handed out so far.
    taken: AtomicUsize,
    done: AtomicUsize,
    results: Vec<OnceLock<Vec<f32>>>,
    /// The work in each part, and when it was last begun, in nanoseconds since `opened`.
    begun: Vec<(u64, AtomicU64)>,
    /// The longest that one unit of work took in a part that is done.
    pace: AtomicU64,
    opened: Instant,
}

impl<S> Stage<S> {
    fn now(&self) -> u64 {
        self.opened.elapsed().as_nanos() as u64
    }

    /// The part that is the first to be late, and how much longer it may take.
    fn slowest(&self) -> Option<(usize, Duration)> {
        let now = self.now();
        let open = (0..self.results.len()).filter(|&i| self.results[i].get().is_none());
        let left = open.map(|i| {
            let (work, begun) = &self.begun[i];
            let under_way = Duration::from_nanos(now.saturating_sub(begun.load(Ordering::Relaxed)));
            (i, self.patience(*work).saturating_sub(under_way))
        });
        left.min_by_key(|l| l.1)
    }

    /// How long a part with this much work may take before another thread does it again.
    fn patience(&self, work: u64) -> Duration {
        match self.pace.load(Ordering::Relaxed) {
            0 => FIRST,
            pace => Duration::from_nanos(2 * pace * work),
        }
    }
}

/// What a thread that found all parts taken does after its wait.
enum Next {
    /// The next step has begun.
    Go,
    Again(usize),
    /// All parts are done, but nobody has built the next state yet.
    Finish,
}

struct Job<P: Pass> {
    pass: P,
    shares: usize,
    stage: Mutex<Arc<Stage<P::State>>>,
    /// The step of `stage`, to look at without the lock.
    step: AtomicUsize,
    /// Told of each new stage.
    moved: Condvar,
}

impl<P: Pass> Job<P> {
    fn new(pass: P, shares: usize, state: P::State) -> Self {
        Self {
            stage: Mutex::new(Self::stage(&pass, shares, 0, state)),
            pass,
            shares,
            step: AtomicUsize::new(0),
            moved: Condvar::new(),
        }
    }

    fn stage(pass: &P, shares: usize, step: usize, state: P::State) -> Arc<Stage<P::State>> {
        let parts = pass.parts(step, &state, shares);
        Arc::new(Stage {
            step,
            state,
            taken: AtomicUsize::new(0),
            done: AtomicUsize::new(0),
            results: (0..parts).map(|_| OnceLock::new()).collect(),
            begun: (0..parts).map(|i| (pass.work(step, i).max(1), AtomicU64::new(0))).collect(),
            pace: AtomicU64::new(0),
            opened: Instant::now(),
        })
    }

    fn finish(&self, stage: &Arc<Stage<P::State>>) {
        let parts = stage.results.iter().filter_map(|r| r.get().cloned()).collect();
        let state = self.pass.next(stage.step, &stage.state, parts);
        let next = Self::stage(&self.pass, self.shares, stage.step + 1, state);
        let mut current = lock(&self.stage);
        if Arc::ptr_eq(&current, stage) {
            *current = next;
            self.step.store(stage.step + 1, Ordering::Release);
            self.moved.notify_all();
        }
    }

    /// Waits for the threads that have the last parts of `stage`, for as long as these should take.
    fn wait(&self, stage: &Stage<P::State>) -> Next {
        let since = Instant::now();
        loop {
            if self.step.load(Ordering::Acquire) != stage.step {
                return Next::Go;
            }
            let left = match stage.slowest() {
                Some((part, Duration::ZERO)) => return Next::Again(part),
                Some((_, left)) => left,
                None => match stage.patience(1).checked_sub(since.elapsed()) {
                    None => return Next::Finish,
                    Some(left) => left,
                },
            };
            if since.elapsed() < SPIN {
                std::hint::spin_loop();
                continue;
            }
            let current = lock(&self.stage);
            if current.step == stage.step {
                drop(self.moved.wait_timeout(current, left));
            }
        }
    }
}

/// A job as the helpers see it.
trait Carry: Send + Sync {
    /// Works on the pass until it is over.
    fn carry(&self);
    fn over(&self) -> bool;
}

impl<P: Pass> Carry for Job<P> {
    fn carry(&self) {
        loop {
            let stage = lock(&self.stage).clone();
            let parts = stage.results.len();
            if parts == 0 {
                return;
            }
            let mut part = stage.taken.fetch_add(1, Ordering::Relaxed);
            if part >= parts {
                match self.wait(&stage) {
                    Next::Go => continue,
                    Next::Again(slow) => part = slow,
                    Next::Finish => {
                        self.finish(&stage);
                        continue;
                    }
                }
            }
            let begun = stage.now();
            let (work, last_begun) = &stage.begun[part];
            last_begun.store(begun, Ordering::Relaxed);
            let result = self.pass.part(stage.step, &stage.state, part, parts);
            stage.pace.fetch_max((stage.now() - begun) / work, Ordering::Relaxed);
            if stage.results[part].set(result).is_ok() && stage.done.fetch_add(1, Ordering::AcqRel) + 1 == parts {
                self.finish(&stage);
            }
        }
    }

    fn over(&self) -> bool {
        lock(&self.stage).results.is_empty()
    }
}

/// Jobs under way, the oldest first, and whether the crew is gone.
type Board = (Vec<Arc<dyn Carry>>, bool);

pub(crate) struct Crew {
    board: Arc<(Mutex<Board>, Condvar)>,
    helpers: Vec<JoinHandle<()>>,
}

impl Crew {
    /// A crew of `threads`, the caller of [`Crew::run`] among them.
    pub(crate) fn new(threads: usize, name: &str) -> std::io::Result<Crew> {
        let mut crew = Crew::alone();
        for i in 1..threads {
            let board = crew.board.clone();
            let helper = std::thread::Builder::new()
                .name(format!("{name}-{i}"))
                .spawn(move || help(&board))?;
            crew.helpers.push(helper);
        }
        Ok(crew)
    }

    /// The calling thread only.
    pub(crate) fn alone() -> Crew {
        Crew {
            board: Arc::default(),
            helpers: Vec::new(),
        }
    }

    /// Runs `pass` from `state` and reads its last state. Several threads may call it at once: each works
    /// on its own pass, and the helpers on the oldest.
    pub(crate) fn run<P: Pass, R>(&self, pass: P, mut state: P::State, read: impl FnOnce(&P::State) -> R) -> R {
        if self.helpers.is_empty() {
            for step in 0.. {
                let parts = pass.parts(step, &state, 1);
                if parts == 0 {
                    break;
                }
                let results = (0..parts).map(|i| pass.part(step, &state, i, parts)).collect();
                state = pass.next(step, &state, results);
            }
            return read(&state);
        }
        let shares = (self.helpers.len() + 1) * SHARES;
        let job = Arc::new(Job::new(pass, shares, state));
        let parts = lock(&job.stage).results.len();
        let posted: Arc<dyn Carry> = job.clone();
        lock(&self.board.0).0.push(posted.clone());
        let _posted = Posted(self, posted);
        // The caller takes a part too. Whoever wakes up for nothing costs as much as a small part.
        for _ in 0..self.helpers.len().min(parts.saturating_sub(1)) {
            self.board.1.notify_one();
        }
        job.carry();
        let last = lock(&job.stage).clone();
        read(&last.state)
    }
}

/// Takes the job off the board, also when a part panics.
struct Posted<'a>(&'a Crew, Arc<dyn Carry>);

impl Drop for Posted<'_> {
    fn drop(&mut self) {
        lock(&self.0.board.0).0.retain(|job| !Arc::ptr_eq(job, &self.1));
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        lock(&self.board.0).1 = true;
        self.board.1.notify_all();
        for helper in self.helpers.drain(..) {
            let _ = helper.join();
        }
    }
}

fn help(board: &(Mutex<Board>, Condvar)) {
    let mut jobs = lock(&board.0);
    while !jobs.1 {
        let Some(job) = jobs.0.iter().find(|job| !job.over()).cloned() else {
            jobs = board.1.wait(jobs).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        drop(jobs);
        // A part that panics does so for the caller too, which reports it.
        let failed = catch_unwind(AssertUnwindSafe(|| job.carry())).is_err();
        jobs = lock(&board.0);
        if failed {
            jobs.0.retain(|other| !Arc::ptr_eq(other, &job));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::RwLock;
    use std::thread::ThreadId;

    /// Adds up numbers in a few steps: each part of a step is the sum of some of them plus the step.
    #[derive(Default)]
    struct Sums {
        /// Helpers stop inside a part for as long as this is locked.
        paused: Arc<RwLock<()>>,
        caller: Option<ThreadId>,
        broken: bool,
    }

    impl Pass for Sums {
        type State = Vec<f32>;

        fn parts(&self, step: usize, state: &Vec<f32>, most: usize) -> usize {
            if step < 5 {
                most.min(state.len())
            } else {
                0
            }
        }

        fn part(&self, step: usize, state: &Vec<f32>, part: usize, of: usize) -> Vec<f32> {
            if self.caller.is_some_and(|id| id != std::thread::current().id()) {
                drop(self.paused.read());
            }
            assert!(!self.broken || step < 3, "broken on purpose");
            let own = state.len() * part / of..state.len() * (part + 1) / of;
            own.map(|i| state[i] + state[(i + 1) % state.len()] + step as f32).collect()
        }

        fn next(&self, _: usize, _: &Vec<f32>, parts: Vec<Vec<f32>>) -> Vec<f32> {
            parts.concat()
        }
    }

    fn numbers(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i % 7) as f32).collect()
    }

    #[test]
    fn every_crew_gives_the_same_result_to_every_caller() {
        let want = Crew::alone().run(Sums::default(), numbers(100), Clone::clone);
        for threads in 1..6 {
            let crew = Crew::new(threads, "test").unwrap();
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| (0..200).for_each(|_| assert_eq!(crew.run(Sums::default(), numbers(100), Clone::clone), want)));
                }
            });
        }
    }

    #[test]
    fn a_pass_ends_while_all_helpers_are_paused_inside_a_part() {
        let want = Crew::alone().run(Sums::default(), numbers(100), Clone::clone);
        let crew = Crew::new(4, "test").unwrap();
        let paused = Arc::new(RwLock::new(()));
        let pause = paused.write().unwrap();
        for _ in 0..50 {
            let pass = Sums {
                paused: paused.clone(),
                caller: Some(std::thread::current().id()),
                broken: false,
            };
            assert_eq!(crew.run(pass, numbers(100), Clone::clone), want);
        }
        drop(pause);
    }

    /// Parts that take as long as they say, and how often one was done.
    struct Uneven(Vec<u64>, Arc<AtomicUsize>);

    impl Pass for Uneven {
        type State = ();

        fn parts(&self, step: usize, _: &(), _: usize) -> usize {
            if step == 0 {
                self.0.len()
            } else {
                0
            }
        }

        fn work(&self, _: usize, part: usize) -> u64 {
            self.0[part]
        }

        fn part(&self, _: usize, _: &(), part: usize, _: usize) -> Vec<f32> {
            self.1.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(self.0[part]));
            vec![]
        }

        fn next(&self, _: usize, _: &(), _: Vec<Vec<f32>>) {}
    }

    #[test]
    fn a_long_part_is_not_taken_for_a_paused_one() {
        let crew = Crew::new(4, "test").unwrap();
        let done = Arc::new(AtomicUsize::new(0));
        for _ in 0..5 {
            crew.run(Uneven(vec![80, 20, 20, 20], done.clone()), (), |_| ());
        }
        // A machine that is busy with something else may pause a thread for real.
        assert!((20..23).contains(&done.load(Ordering::Relaxed)), "{done:?} parts done of 20");
    }

    #[test]
    fn a_part_that_panics_fails_its_caller_only() {
        let crew = Crew::new(3, "test").unwrap();
        let broken = Sums {
            broken: true,
            ..Sums::default()
        };
        assert!(catch_unwind(AssertUnwindSafe(|| crew.run(broken, numbers(100), Vec::len))).is_err());
        assert!(lock(&crew.board.0).0.is_empty());
        assert_eq!(crew.run(Sums::default(), numbers(100), Vec::len), 100);
    }
}
