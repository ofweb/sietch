//! A device's job queue as a state machine: what waits, in which order, and
//! what starts next.

use serde::{Deserialize, Serialize};
use sietch_types::{DestinationId, DeviceId, JobId, JobPriority, PlanId};

use crate::Unmet;

/// What a job does.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobKind {
    /// Back up a plan.
    Run { plan: PlanId },
    /// Apply a plan's retention to its snapshots, in this device's own
    /// repositories.
    Cleanup {
        plan: PlanId,
        #[serde(default)]
        dry_run: bool,
    },
    /// Restore paths of a snapshot into an empty folder, or over what's
    /// there with `overwrite`.
    Restore {
        snapshot: String,
        /// Whose snapshot: another device's, read with the key it sealed
        /// for this one. This device's if not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<PlanId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<DestinationId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        to: String,
        /// Write into a folder that isn't empty, over the files there: `/`
        /// with this restores in place.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        overwrite: bool,
        /// Each path goes straight into `to` under its own name, not at its
        /// full path below it: a copy of a file or folder.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flat: bool,
    },
    /// Bring a receive's copies up to date with the device it receives
    /// from: fetch, update and remove them.
    Receive {
        receive: String,
        /// The destination it reads from first: where the other device's
        /// newest run is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<DestinationId>,
    },
    /// Check this device's own repository in a destination: that what it
    /// holds is all there and reads back as it was written.
    Check {
        destination: DestinationId,
        /// Read every pack back, not only the index and the snapshots'
        /// structure.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        read_data: bool,
    },
}

impl JobKind {
    /// The plan the job belongs to, if any.
    pub fn plan(&self) -> Option<&PlanId> {
        match self {
            Self::Run { plan } | Self::Cleanup { plan, .. } => Some(plan),
            Self::Restore { plan, .. } => plan.as_ref(),
            Self::Receive { .. } | Self::Check { .. } => None,
        }
    }

    /// Whether a new job of this kind adds nothing to `waiting`: another run
    /// of a plan that's already waiting to run would back up the same files.
    fn coalesces_with(&self, waiting: &Self) -> bool {
        match (self, waiting) {
            (Self::Run { .. } | Self::Cleanup { .. } | Self::Check { .. }, _) => self == waiting,
            (Self::Restore { .. }, _) => false,
            (Self::Receive { receive, .. }, Self::Receive { receive: other, .. }) => {
                receive == other
            }
            (Self::Receive { .. }, _) => false,
        }
    }
}

/// A job in the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    pub priority: JobPriority,
    /// The priority the job was queued with; it differs from `priority`
    /// when someone changed it for this job.
    pub queued_as: JobPriority,
}

impl Job {
    pub fn new(id: JobId, kind: JobKind, priority: JobPriority) -> Self {
        Self {
            id,
            kind,
            priority,
            queued_as: priority,
        }
    }
}

/// Where to move a waiting job. Jobs move within their priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Move {
    Up,
    Down,
    /// First in its priority: it runs next.
    Next,
    /// Last in its priority.
    End,
}

/// The result of [`Queue::push`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pushed {
    Added,
    /// The same work was already waiting, as this job.
    AlreadyWaiting(JobId),
}

/// The result of [`Queue::cancel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cancelled {
    /// It hadn't started; it's out of the queue.
    Waiting(Job),
    /// It's running; it leaves the queue when it stops ([`Queue::finish`]).
    Running,
}

/// Why a waiting job hasn't started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Blocked {
    Paused,
    /// As many jobs as allowed are running.
    Limit,
    /// Another job is using its destination.
    DestinationBusy {
        destination: DestinationId,
    },
    Unmet {
        unmet: Unmet,
    },
    /// Jobs ahead of it start first.
    Behind,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    #[error("there's no job {0} in the queue")]
    NoSuchJob(JobId),
    #[error("job {0} is running; only waiting jobs can be moved")]
    Running(JobId),
}

#[derive(Debug, Clone)]
struct Started {
    job: Job,
    destination: Option<DestinationId>,
    cancelling: bool,
}

/// Waiting jobs in the order they'll start, and the running ones.
///
/// Waiting jobs are ordered by priority, then by position within it; a job
/// whose destination is busy or whose conditions aren't met is passed over,
/// so it never blocks the jobs behind it.
#[derive(Debug, Clone)]
pub struct Queue {
    waiting: Vec<Job>,
    running: Vec<Started>,
    paused: bool,
    limit: usize,
}

impl Queue {
    /// An empty queue running at most `limit` jobs at once (at least one).
    pub fn new(limit: usize) -> Self {
        Self {
            waiting: Vec::new(),
            running: Vec::new(),
            paused: false,
            limit: limit.max(1),
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Waiting jobs in run order, each with its 1-based position within its
    /// priority.
    pub fn waiting(&self) -> impl Iterator<Item = (&Job, usize)> {
        let mut position = 0;
        let mut priority = None;
        self.waiting.iter().map(move |job| {
            if priority != Some(job.priority) {
                priority = Some(job.priority);
                position = 0;
            }
            position += 1;
            (job, position)
        })
    }

    /// Running jobs, and whether each is being cancelled.
    pub fn running(&self) -> impl Iterator<Item = (&Job, bool)> {
        self.running.iter().map(|s| (&s.job, s.cancelling))
    }

    pub fn is_idle(&self) -> bool {
        self.waiting.is_empty() && self.running.is_empty()
    }

    fn find_waiting(&self, id: JobId) -> Result<usize, QueueError> {
        if let Some(index) = self.waiting.iter().position(|j| j.id == id) {
            return Ok(index);
        }
        if self.running.iter().any(|s| s.job.id == id) {
            return Err(QueueError::Running(id));
        }
        Err(QueueError::NoSuchJob(id))
    }

    /// Where the group of jobs with `priority` ends.
    fn group_end(&self, priority: JobPriority) -> usize {
        self.waiting.partition_point(|j| j.priority <= priority)
    }

    fn group_start(&self, priority: JobPriority) -> usize {
        self.waiting.partition_point(|j| j.priority < priority)
    }

    /// The waiting job that already does the work of `kind`, if any.
    pub fn coalesced(&self, kind: &JobKind) -> Option<JobId> {
        self.waiting
            .iter()
            .find(|w| kind.coalesces_with(&w.kind))
            .map(|w| w.id)
    }

    /// Whether a job of `kind` is waiting or running.
    pub fn has(&self, kind: &JobKind) -> bool {
        self.waiting.iter().any(|j| &j.kind == kind)
            || self.running.iter().any(|s| &s.job.kind == kind)
    }

    /// Adds `job` at the end of its priority, unless the same work is
    /// already waiting.
    pub fn push(&mut self, job: Job) -> Pushed {
        if let Some(existing) = self.coalesced(&job.kind) {
            return Pushed::AlreadyWaiting(existing);
        }
        let at = self.group_end(job.priority);
        self.waiting.insert(at, job);
        Pushed::Added
    }

    /// Puts `job` first in its priority: for a job that was interrupted
    /// while running, so it starts again before newer work.
    pub fn push_front(&mut self, job: Job) {
        let at = self.group_start(job.priority);
        self.waiting.insert(at, job);
    }

    pub fn move_job(&mut self, id: JobId, to: Move) -> Result<(), QueueError> {
        let index = self.find_waiting(id)?;
        let priority = self.waiting[index].priority;
        let target = match to {
            Move::Up => index.saturating_sub(1).max(self.group_start(priority)),
            Move::Down => (index + 1).min(self.group_end(priority) - 1),
            Move::Next => self.group_start(priority),
            Move::End => self.group_end(priority) - 1,
        };
        let job = self.waiting.remove(index);
        self.waiting.insert(target, job);
        Ok(())
    }

    /// Changes one job's priority, without changing its plan; it goes to the
    /// end of its new priority.
    pub fn set_priority(&mut self, id: JobId, priority: JobPriority) -> Result<(), QueueError> {
        let index = self.find_waiting(id)?;
        let mut job = self.waiting.remove(index);
        job.priority = priority;
        let at = self.group_end(priority);
        self.waiting.insert(at, job);
        Ok(())
    }

    pub fn cancel(&mut self, id: JobId) -> Result<Cancelled, QueueError> {
        if let Some(started) = self.running.iter_mut().find(|s| s.job.id == id) {
            started.cancelling = true;
            return Ok(Cancelled::Running);
        }
        let index = self.find_waiting(id)?;
        Ok(Cancelled::Waiting(self.waiting.remove(index)))
    }

    /// Why the waiting job `job` hasn't started, given each job's
    /// destination and the conditions it waits for.
    pub fn blocked(
        &self,
        job: &Job,
        destination: impl Fn(&Job) -> Option<DestinationId>,
        unmet: impl Fn(&Job) -> Option<Unmet>,
    ) -> Blocked {
        if self.paused {
            return Blocked::Paused;
        }
        if let Some(unmet) = unmet(job) {
            return Blocked::Unmet { unmet };
        }
        if let Some(destination) = destination(job)
            && self
                .running
                .iter()
                .any(|s| s.destination.as_ref() == Some(&destination))
        {
            return Blocked::DestinationBusy { destination };
        }
        if self.running.len() >= self.limit {
            return Blocked::Limit;
        }
        Blocked::Behind
    }

    /// Starts the first waiting job that can start: the queue isn't paused,
    /// fewer than the limit are running, its destination is free and its
    /// conditions are met.
    pub fn start_next(
        &mut self,
        destination: impl Fn(&Job) -> Option<DestinationId>,
        unmet: impl Fn(&Job) -> Option<Unmet>,
    ) -> Option<&Job> {
        if self.paused || self.running.len() >= self.limit {
            return None;
        }
        let (index, destination) = self.waiting.iter().enumerate().find_map(|(index, job)| {
            if unmet(job).is_some() {
                return None;
            }
            let destination = destination(job);
            let busy = destination.as_ref().is_some_and(|d| {
                self.running
                    .iter()
                    .any(|s| s.destination.as_ref() == Some(d))
            });
            (!busy).then_some((index, destination))
        })?;
        let job = self.waiting.remove(index);
        self.running.push(Started {
            job,
            destination,
            cancelling: false,
        });
        self.running.last().map(|s| &s.job)
    }

    /// Takes a running job out of the queue when it stops.
    pub fn finish(&mut self, id: JobId) -> Option<Job> {
        let index = self.running.iter().position(|s| s.job.id == id)?;
        Some(self.running.remove(index).job)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn plan(name: &str) -> PlanId {
        PlanId::new(name).unwrap()
    }

    fn dest(name: &str) -> DestinationId {
        DestinationId::new(name).unwrap()
    }

    fn run(id: u64, name: &str, priority: JobPriority) -> Job {
        Job::new(JobId::new(id), JobKind::Run { plan: plan(name) }, priority)
    }

    /// Plans `a*` back up to `usb`, the others to `nas`.
    fn destination(job: &Job) -> Option<DestinationId> {
        let plan = job.kind.plan()?;
        Some(dest(if plan.as_str().starts_with('a') {
            "usb"
        } else {
            "nas"
        }))
    }

    fn none(_: &Job) -> Option<Unmet> {
        None
    }

    fn order(queue: &Queue) -> Vec<(u64, usize)> {
        queue.waiting().map(|(j, p)| (j.id.get(), p)).collect()
    }

    use JobPriority::{Background, Normal, Urgent};

    #[test]
    fn jobs_wait_by_priority_then_position() {
        let mut queue = Queue::new(1);
        queue.push(run(1, "a", Normal));
        queue.push(run(2, "b", Background));
        queue.push(run(3, "c", Urgent));
        queue.push(run(4, "d", Normal));
        assert_eq!(order(&queue), [(3, 1), (1, 1), (4, 2), (2, 1)]);
    }

    #[test]
    fn a_waiting_plan_run_is_not_queued_twice() {
        let mut queue = Queue::new(1);
        assert_eq!(queue.push(run(1, "a", Normal)), Pushed::Added);
        assert_eq!(
            queue.push(run(2, "a", Urgent)),
            Pushed::AlreadyWaiting(JobId::new(1))
        );
        let cleanup = |id, dry_run| {
            Job::new(
                JobId::new(id),
                JobKind::Cleanup {
                    plan: plan("a"),
                    dry_run,
                },
                Normal,
            )
        };
        assert_eq!(queue.push(cleanup(3, false)), Pushed::Added);
        assert_eq!(queue.push(cleanup(4, true)), Pushed::Added);
        assert_eq!(
            queue.push(cleanup(5, false)),
            Pushed::AlreadyWaiting(JobId::new(3))
        );
        // Once it's running, a new run is worth queueing: files changed.
        assert_eq!(queue.start_next(destination, none).unwrap().id.get(), 1);
        assert_eq!(queue.push(run(6, "a", Normal)), Pushed::Added);
    }

    #[test]
    fn jobs_move_within_their_priority() {
        let mut queue = Queue::new(1);
        for (id, p) in [
            (1, Urgent),
            (2, Normal),
            (3, Normal),
            (4, Normal),
            (5, Background),
        ] {
            queue.push(run(id, &format!("p{id}"), p));
        }
        let ids = |q: &Queue| q.waiting().map(|(j, _)| j.id.get()).collect::<Vec<_>>();
        let id = JobId::new;
        queue.move_job(id(2), Move::Up).unwrap();
        assert_eq!(ids(&queue), [1, 2, 3, 4, 5], "already first among normal");
        queue.move_job(id(2), Move::Down).unwrap();
        assert_eq!(ids(&queue), [1, 3, 2, 4, 5]);
        queue.move_job(id(4), Move::Next).unwrap();
        assert_eq!(ids(&queue), [1, 4, 3, 2, 5]);
        queue.move_job(id(4), Move::End).unwrap();
        assert_eq!(ids(&queue), [1, 3, 2, 4, 5]);
        queue.move_job(id(4), Move::Down).unwrap();
        assert_eq!(ids(&queue), [1, 3, 2, 4, 5], "already last among normal");
        queue.set_priority(id(3), Urgent).unwrap();
        assert_eq!(ids(&queue), [1, 3, 2, 4, 5]);
        assert_eq!(order(&queue)[1], (3, 2), "second among urgent");
        let raised = queue.waiting().find(|(j, _)| j.id == id(3)).unwrap().0;
        assert_eq!((raised.priority, raised.queued_as), (Urgent, Normal));
        queue.set_priority(id(1), Background).unwrap();
        assert_eq!(ids(&queue), [3, 2, 4, 5, 1]);
        assert_eq!(
            queue.move_job(id(9), Move::Up),
            Err(QueueError::NoSuchJob(id(9)))
        );
    }

    #[test]
    fn busy_destinations_and_unmet_conditions_dont_block_others() {
        let mut queue = Queue::new(2);
        queue.push(run(1, "a1", Normal));
        queue.push(run(2, "a2", Normal));
        queue.push(run(3, "b1", Normal));
        queue.push(run(4, "b2", Normal));
        // b1 waits for AC power.
        let unmet = |job: &Job| {
            (job.kind.plan().map(PlanId::as_str) == Some("b1"))
                .then_some(Unmet::AcPower { wanted: true })
        };
        assert_eq!(queue.start_next(destination, unmet).unwrap().id.get(), 1);
        assert_eq!(queue.start_next(destination, unmet).unwrap().id.get(), 4);
        assert!(queue.start_next(destination, unmet).is_none(), "limit");
        let waiting: Vec<_> = queue.waiting().map(|(j, _)| j.clone()).collect();
        assert_eq!(
            queue.blocked(&waiting[0], destination, unmet),
            Blocked::DestinationBusy {
                destination: dest("usb")
            }
        );
        assert_eq!(
            queue.blocked(&waiting[1], destination, unmet),
            Blocked::Unmet {
                unmet: Unmet::AcPower { wanted: true }
            }
        );
        queue.finish(JobId::new(4)).unwrap();
        assert!(
            queue.start_next(destination, unmet).is_none(),
            "usb is busy"
        );
        queue.finish(JobId::new(1)).unwrap();
        assert_eq!(queue.start_next(destination, unmet).unwrap().id.get(), 2);
        assert_eq!(queue.start_next(destination, none).unwrap().id.get(), 3);
        assert!(queue.is_paused() || queue.waiting().next().is_none());
    }

    #[test]
    fn a_paused_queue_starts_nothing() {
        let mut queue = Queue::new(1);
        queue.push(run(1, "a", Normal));
        queue.set_paused(true);
        assert!(queue.start_next(destination, none).is_none());
        let job = queue.waiting().next().unwrap().0.clone();
        assert_eq!(queue.blocked(&job, destination, none), Blocked::Paused);
        queue.set_paused(false);
        assert!(queue.start_next(destination, none).is_some());
    }

    #[test]
    fn cancelling_removes_waiting_jobs_and_flags_running_ones() {
        let mut queue = Queue::new(1);
        queue.push(run(1, "a", Normal));
        queue.push(run(2, "b", Normal));
        queue.start_next(destination, none).unwrap();
        assert_eq!(queue.cancel(JobId::new(1)), Ok(Cancelled::Running));
        assert_eq!(
            queue.running().next().map(|(j, c)| (j.id.get(), c)),
            Some((1, true))
        );
        assert!(
            matches!(queue.cancel(JobId::new(2)), Ok(Cancelled::Waiting(j)) if j.id.get() == 2)
        );
        assert_eq!(
            queue.move_job(JobId::new(1), Move::Up),
            Err(QueueError::Running(JobId::new(1)))
        );
        assert!(queue.finish(JobId::new(1)).is_some());
        assert!(queue.is_idle());
    }

    #[test]
    fn interrupted_jobs_go_back_to_the_front() {
        let mut queue = Queue::new(1);
        queue.push(run(1, "a", Normal));
        queue.push(run(2, "b", Urgent));
        queue.push_front(run(3, "c", Normal));
        assert_eq!(order(&queue), [(2, 1), (3, 1), (1, 2)]);
    }

    #[derive(Debug, Clone)]
    enum Op {
        Push(u8, JobPriority),
        Move(usize, Move),
        Priority(usize, JobPriority),
        Cancel(usize),
        Start,
        Finish(usize),
    }

    fn priority() -> impl Strategy<Value = JobPriority> {
        prop_oneof![Just(Urgent), Just(Normal), Just(Background)]
    }

    fn op() -> impl Strategy<Value = Op> {
        let mv = prop_oneof![
            Just(Move::Up),
            Just(Move::Down),
            Just(Move::Next),
            Just(Move::End)
        ];
        prop_oneof![
            (0u8..6, priority()).prop_map(|(p, pr)| Op::Push(p, pr)),
            (0usize..8, mv).prop_map(|(i, m)| Op::Move(i, m)),
            (0usize..8, priority()).prop_map(|(i, p)| Op::Priority(i, p)),
            (0usize..8).prop_map(Op::Cancel),
            Just(Op::Start),
            (0usize..4).prop_map(Op::Finish),
        ]
    }

    proptest! {
        #[test]
        fn the_queue_stays_ordered_and_consistent(ops in prop::collection::vec(op(), 0..60)) {
            let mut queue = Queue::new(2);
            let mut next_id = 1;
            for op in ops {
                let waiting: Vec<JobId> = queue.waiting().map(|(j, _)| j.id).collect();
                let pick = |i: usize| waiting.get(i % waiting.len().max(1)).copied();
                match op {
                    Op::Push(p, priority) => {
                        queue.push(run(next_id, &format!("{}{p}", if p % 2 == 0 { "a" } else { "b" }), priority));
                        next_id += 1;
                    }
                    Op::Move(i, to) => if let Some(id) = pick(i) {
                        let before = queue.waiting().map(|(j, _)| j.id).collect::<std::collections::BTreeSet<_>>();
                        queue.move_job(id, to).unwrap();
                        let after = queue.waiting().map(|(j, _)| j.id).collect();
                        prop_assert_eq!(before, after);
                    },
                    Op::Priority(i, p) => if let Some(id) = pick(i) {
                        queue.set_priority(id, p).unwrap();
                    },
                    Op::Cancel(i) => if let Some(id) = pick(i) {
                        queue.cancel(id).unwrap();
                    },
                    Op::Start => { queue.start_next(destination, none); }
                    Op::Finish(i) => {
                        let running: Vec<JobId> = queue.running().map(|(j, _)| j.id).collect();
                        if let Some(id) = running.get(i % running.len().max(1)) {
                            queue.finish(*id).unwrap();
                        }
                    }
                }
                // Priorities never interleave, positions count 1, 2, 3 within
                // each, and no work waits twice.
                let mut last: Option<(JobPriority, usize)> = None;
                for (job, position) in queue.waiting() {
                    match last {
                        Some((p, n)) if p == job.priority => prop_assert_eq!(position, n + 1),
                        Some((p, _)) => { prop_assert!(p < job.priority); prop_assert_eq!(position, 1); }
                        None => prop_assert_eq!(position, 1),
                    }
                    last = Some((job.priority, position));
                }
                let kinds: Vec<_> = queue.waiting().map(|(j, _)| j.kind.clone()).collect();
                for (i, kind) in kinds.iter().enumerate() {
                    prop_assert!(!kinds[i + 1..].contains(kind));
                }
                // Running jobs respect the limit and never share a destination.
                let running: Vec<_> = queue.running().map(|(j, _)| destination(j)).collect();
                prop_assert!(running.len() <= 2);
                if let [a, b] = running.as_slice() { prop_assert_ne!(a, b); }
            }
        }
    }
}
