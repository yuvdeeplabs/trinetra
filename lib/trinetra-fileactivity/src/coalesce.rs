//! Turns raw notifications into changes. Pure: time is a parameter and nothing touches the disk.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::Op;
use crate::rules::fold;

/// Paths waiting for their window to end; beyond this the oldest is released early.
const MAX_PENDING: usize = 10_000;
/// Files remembered as existing.
const MAX_KNOWN: usize = 10_000;
/// Unmatched rename sources.
const MAX_FROM: usize = 1_024;

/// One notification, with a rename split into its two halves.
#[derive(Debug, Clone)]
pub(crate) enum Raw {
    Create(String),
    Modify(String),
    Remove(String),
    From(String, Option<usize>),
    To(String, Option<usize>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Change {
    pub op: Op,
    pub path: String,
    pub from: Option<String>,
    pub t_ms: i64,
    pub times: u32,
}

struct Pending {
    change: Change,
    due: u64,
    seq: u64,
}

struct Source {
    path: String,
    cookie: Option<usize>,
    due: u64,
    t_ms: i64,
}

/// Names editors and programs use for scratch copies while saving.
fn scratch(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase();
    [".tmp", ".temp", "~", ".swp", "___jb_tmp___", "___jb_old___"]
        .iter()
        .any(|end| name.ends_with(end))
        || name.starts_with(".goutputstream-")
}

pub(crate) struct Coalescer {
    window: u64,
    pending: HashMap<String, Pending>,
    order: VecDeque<(String, u64)>,
    sources: VecDeque<Source>,
    ready: Vec<Change>,
    seq: u64,
    /// Files created or renamed here and not gone since. macOS repeats "created" with every later
    /// change of a file for a while: for one of these it means a change.
    known: HashSet<String>,
    known_order: VecDeque<String>,
    /// Files created and deleted within one window.
    pub temporary: u64,
}

impl Coalescer {
    pub(crate) fn new(window_ms: u64) -> Self {
        Self {
            window: window_ms,
            pending: HashMap::new(),
            order: VecDeque::new(),
            sources: VecDeque::new(),
            ready: Vec::new(),
            seq: 0,
            known: HashSet::new(),
            known_order: VecDeque::new(),
            temporary: 0,
        }
    }

    pub(crate) fn idle(&self) -> bool {
        self.pending.is_empty() && self.sources.is_empty() && self.ready.is_empty()
    }

    /// `now` is a monotonic clock in milliseconds, `t_ms` the wall clock.
    pub(crate) fn push(&mut self, raw: Raw, now: u64, t_ms: i64) {
        match raw {
            Raw::Create(p) => self.create(p, now, t_ms),
            Raw::Modify(p) => self.modify(p, now, t_ms),
            Raw::Remove(p) => self.remove(p, now, t_ms),
            Raw::From(path, cookie) => {
                if self.sources.len() == MAX_FROM
                    && let Some(old) = self.sources.pop_front()
                {
                    self.remove(old.path, now, old.t_ms);
                }
                let due = now + self.window;
                self.sources.push_back(Source {
                    path,
                    cookie,
                    due,
                    t_ms,
                });
            }
            Raw::To(path, cookie) => {
                let found = self
                    .sources
                    .iter()
                    .position(|s| s.due > now && (s.cookie == cookie || cookie.is_none()));
                match found.and_then(|i| self.sources.remove(i)) {
                    Some(source) => self.rename(source.path, path, now, t_ms),
                    None => self.create(path, now, t_ms),
                }
            }
        }
    }

    /// Changes whose window has ended.
    pub(crate) fn flush(&mut self, now: u64) -> Vec<Change> {
        while self.sources.front().is_some_and(|s| s.due <= now) {
            if let Some(s) = self.sources.pop_front() {
                self.remove(s.path, now.saturating_sub(self.window), s.t_ms);
            }
        }
        while let Some((key, seq)) = self.order.front() {
            match self.pending.get(key) {
                Some(p) if p.seq == *seq => {
                    if p.due > now {
                        break;
                    }
                    if let Some(p) = self.pending.remove(key) {
                        self.ready.push(p.change);
                    }
                }
                _ => {}
            }
            self.order.pop_front();
        }
        std::mem::take(&mut self.ready)
    }

    /// Everything still waiting, for shutdown.
    pub(crate) fn drain(&mut self) -> Vec<Change> {
        self.flush(u64::MAX)
    }

    fn insert(&mut self, change: Change, now: u64) {
        if self.pending.len() >= MAX_PENDING {
            while let Some((key, seq)) = self.order.pop_front() {
                if self.pending.get(&key).is_some_and(|p| p.seq == seq) {
                    if let Some(p) = self.pending.remove(&key) {
                        self.ready.push(p.change);
                    }
                    break;
                }
            }
        }
        if self.order.len() >= 2 * MAX_PENDING {
            let pending = &self.pending;
            self.order
                .retain(|(k, s)| pending.get(k).is_some_and(|p| p.seq == *s));
        }
        self.seq += 1;
        let key = fold(&change.path);
        self.order.push_back((key.clone(), self.seq));
        let due = now.saturating_add(self.window);
        self.pending.insert(
            key,
            Pending {
                change,
                due,
                seq: self.seq,
            },
        );
    }

    fn remember(&mut self, key: String) {
        if self.known_order.len() >= MAX_KNOWN
            && let Some(old) = self.known_order.pop_front()
        {
            self.known.remove(&old);
        }
        if self.known.insert(key.clone()) {
            self.known_order.push_back(key);
        }
    }

    fn forget(&mut self, key: &str) {
        if self.known.remove(key) {
            self.known_order.retain(|k| k != key);
        }
    }

    fn fresh(&mut self, op: Op, path: String, from: Option<String>, now: u64, t_ms: i64) {
        self.insert(
            Change {
                op,
                path,
                from,
                t_ms,
                times: 1,
            },
            now,
        );
    }

    fn create(&mut self, path: String, now: u64, t_ms: i64) {
        let key = fold(&path);
        if self.known.contains(&key) && !self.pending.contains_key(&key) {
            return self.modify(path, now, t_ms);
        }
        self.remember(key.clone());
        match self.pending.get_mut(&key) {
            Some(p) => {
                // deleted and written again: replaced
                if p.change.op == Op::Delete {
                    p.change.op = Op::Modify;
                }
                p.change.t_ms = t_ms;
            }
            None => self.fresh(Op::Create, path, None, now, t_ms),
        }
    }

    fn modify(&mut self, path: String, now: u64, t_ms: i64) {
        match self.pending.get_mut(&fold(&path)) {
            Some(p) => {
                // the first write of a new file or a replaced one is not a merged write
                match p.change.op {
                    Op::Delete => p.change.op = Op::Modify,
                    Op::Modify => p.change.times = p.change.times.saturating_add(1),
                    Op::Create | Op::Rename => {}
                }
                p.change.t_ms = t_ms;
            }
            None => self.fresh(Op::Modify, path, None, now, t_ms),
        }
    }

    fn remove(&mut self, path: String, now: u64, t_ms: i64) {
        let key = fold(&path);
        self.forget(&key);
        match self.pending.get_mut(&key) {
            Some(p) => match p.change.op {
                Op::Create => {
                    self.pending.remove(&key);
                    self.temporary += 1;
                }
                Op::Rename => {
                    // renamed, then deleted: the original is gone
                    let from = self.pending.remove(&key).and_then(|p| p.change.from);
                    self.remove(from.unwrap_or(path), now, t_ms);
                }
                Op::Modify | Op::Delete => {
                    p.change.op = Op::Delete;
                    p.change.t_ms = t_ms;
                }
            },
            None => self.fresh(Op::Delete, path, None, now, t_ms),
        }
    }

    fn rename(&mut self, from: String, to: String, now: u64, t_ms: i64) {
        let old = fold(&from);
        self.forget(&old);
        let new = fold(&to);
        let was = self.pending.get(&old).map(|p| p.change.op);
        let saving = scratch(&from) && !scratch(&to);
        if was == Some(Op::Create) || saving {
            // a new or scratch file took the target's name
            self.pending.remove(&old);
            if let Some(p) = self.pending.get_mut(&fold(&to)) {
                if p.change.op == Op::Delete {
                    p.change.op = Op::Modify;
                }
                p.change.t_ms = t_ms;
            } else {
                let op = if saving { Op::Modify } else { Op::Create };
                self.fresh(op, to, None, now, t_ms);
            }
        } else if scratch(&to) && !scratch(&from) {
            // moved aside before being rewritten: the rewrite turns this into a modify
            self.remove(from, now, t_ms);
            self.create(to, now, t_ms);
        } else {
            let earlier = self.pending.remove(&old);
            let times = earlier.as_ref().map_or(1, |p| p.change.times);
            let origin = earlier.and_then(|p| p.change.from).unwrap_or(from);
            self.pending.remove(&fold(&to));
            let change = if origin == to {
                Change {
                    op: Op::Modify,
                    path: to,
                    from: None,
                    t_ms,
                    times,
                }
            } else {
                Change {
                    op: Op::Rename,
                    path: to,
                    from: Some(origin),
                    t_ms,
                    times,
                }
            };
            self.insert(change, now);
        }
        self.remember(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Raw::{Create, From, Modify, Remove, To};

    type Seen = Vec<(Op, String, Option<String>, u32)>;

    fn run(events: Vec<Raw>) -> (Seen, u64) {
        let mut c = Coalescer::new(2000);
        for (i, e) in events.into_iter().enumerate() {
            let t = u32::try_from(i).unwrap_or(0);
            c.push(e, t.into(), t.into());
        }
        let out = c.drain();
        assert!(c.idle());
        (
            out.into_iter()
                .map(|c| (c.op, c.path, c.from, c.times))
                .collect(),
            c.temporary,
        )
    }

    fn s(v: &str) -> String {
        v.into()
    }

    fn one(op: Op, path: &str, times: u32) -> Seen {
        vec![(op, s(path), None, times)]
    }

    #[test]
    fn repeated_modifies_merge() {
        let (out, _) = run(vec![Modify(s("a")), Modify(s("a")), Modify(s("a"))]);
        assert_eq!(out, one(Op::Modify, "a", 3));
    }

    #[test]
    fn create_then_writes_is_one_create() {
        let (out, _) = run(vec![Create(s("a")), Modify(s("a")), Modify(s("a"))]);
        assert_eq!(out, one(Op::Create, "a", 1));
    }

    #[test]
    fn create_then_delete_is_temporary() {
        let (out, temporary) = run(vec![Create(s("a")), Modify(s("a")), Remove(s("a"))]);
        assert_eq!(out, []);
        assert_eq!(temporary, 1);
    }

    #[test]
    fn modify_then_delete_and_delete_then_create() {
        assert_eq!(
            run(vec![Modify(s("a")), Remove(s("a"))]).0,
            one(Op::Delete, "a", 1)
        );
        assert_eq!(
            run(vec![Remove(s("a")), Create(s("a"))]).0,
            one(Op::Modify, "a", 1)
        );
    }

    #[test]
    fn save_by_renaming_a_temporary_over_the_target() {
        // Windows: the replaced target is reported removed first
        let windows = vec![
            Create(s("d/x9f")),
            Modify(s("d/x9f")),
            Remove(s("d/a")),
            From(s("d/x9f"), None),
            To(s("d/a"), None),
        ];
        assert_eq!(run(windows).0, one(Op::Modify, "d/a", 1));
        // inotify: no removal of the target, the source name says it is scratch
        let linux = vec![
            Create(s("a.tmp")),
            From(s("a.tmp"), Some(7)),
            To(s("a"), Some(7)),
        ];
        assert_eq!(run(linux).0, one(Op::Modify, "a", 1));
    }

    #[test]
    fn save_by_moving_the_original_aside() {
        let office = vec![
            Create(s("~WRD1.tmp")),
            Modify(s("~WRD1.tmp")),
            From(s("a.docx"), None),
            To(s("~WRL2.tmp"), None),
            From(s("~WRD1.tmp"), None),
            To(s("a.docx"), None),
            Remove(s("~WRL2.tmp")),
        ];
        assert_eq!(run(office).0, one(Op::Modify, "a.docx", 1));
    }

    #[test]
    fn new_file_renamed_is_one_create() {
        let (out, _) = run(vec![
            Create(s("new")),
            From(s("new"), None),
            To(s("b"), None),
        ]);
        assert_eq!(out, one(Op::Create, "b", 1));
    }

    #[test]
    fn renames_pair_and_chain() {
        let (out, _) = run(vec![
            From(s("a"), None),
            To(s("b"), None),
            From(s("b"), None),
            To(s("c"), None),
        ]);
        assert_eq!(out, vec![(Op::Rename, s("c"), Some(s("a")), 1)]);
        let gone = vec![From(s("a"), None), To(s("b"), None), Remove(s("b"))];
        assert_eq!(run(gone).0, one(Op::Delete, "a", 1));
    }

    #[test]
    fn unmatched_halves() {
        assert_eq!(run(vec![From(s("a"), None)]).0, one(Op::Delete, "a", 1));
        assert_eq!(run(vec![To(s("b"), None)]).0, one(Op::Create, "b", 1));
        let mut c = Coalescer::new(2000);
        c.push(From(s("a"), None), 0, 0);
        assert_eq!(c.flush(2000)[0].op, Op::Delete);
        c.push(To(s("b"), None), 2001, 1);
        let ops: Vec<Op> = c.drain().iter().map(|c| c.op).collect();
        assert_eq!(ops, [Op::Create]);
    }

    #[test]
    fn windows_end_from_the_first_event() {
        let mut c = Coalescer::new(2000);
        c.push(Modify(s("a")), 0, 10);
        c.push(Modify(s("a")), 1999, 20);
        assert_eq!(c.flush(1999), []);
        let out = c.flush(2000);
        assert_eq!((out[0].times, out[0].t_ms), (2, 20));
        c.push(From(s("z"), None), 3000, 30);
        assert_eq!(c.flush(4999), []);
        assert_eq!(c.flush(5000)[0].op, Op::Delete);
        assert!(c.idle());
    }

    #[test]
    fn pending_is_bounded() {
        let mut c = Coalescer::new(2000);
        for i in 0..MAX_PENDING + 5 {
            c.push(Create(i.to_string()), 0, 0);
        }
        assert_eq!(c.pending.len(), MAX_PENDING);
        assert_eq!(c.flush(0).len(), 5);
        for _ in 0..5 * MAX_PENDING {
            c.push(Create(s("t")), 0, 0);
            c.push(Remove(s("t")), 0, 0);
        }
        assert!(c.order.len() <= 2 * MAX_PENDING);
    }

    #[test]
    fn a_repeated_created_flag_is_a_change() {
        let mut c = Coalescer::new(10);
        let ops = |c: &mut Coalescer, raw: Vec<Raw>, now: u64| -> Vec<(Op, String)> {
            for r in raw {
                c.push(r, now, 0);
            }
            c.flush(now + 10).into_iter().map(|x| (x.op, x.path)).collect()
        };
        let p = |s: &str| s.to_string();
        assert_eq!(ops(&mut c, vec![Create(p("/a")), Modify(p("/a"))], 0), [(Op::Create, p("/a"))]);
        // as macOS reports a later write, a rename and a deletion
        assert_eq!(ops(&mut c, vec![Create(p("/a")), Modify(p("/a"))], 100), [(Op::Modify, p("/a"))]);
        assert_eq!(ops(&mut c, vec![Create(p("/a")), From(p("/a"), None), To(p("/b"), None)], 200), [(Op::Rename, p("/b"))]);
        assert_eq!(ops(&mut c, vec![Create(p("/b")), Remove(p("/b"))], 300), [(Op::Delete, p("/b"))]);
        // really new again
        assert_eq!(ops(&mut c, vec![Create(p("/b"))], 400), [(Op::Create, p("/b"))]);
    }
}
