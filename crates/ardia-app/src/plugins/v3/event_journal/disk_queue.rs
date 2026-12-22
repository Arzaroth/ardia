use std::collections::VecDeque;

use parking_lot::{Condvar, Mutex};

use super::DiskOp;

#[derive(Default)]
pub(super) struct DiskQueue {
    ops: VecDeque<DiskOp>,
    pub(super) writer_started: bool,
    closed: bool,
}

impl DiskQueue {
    pub(super) fn push(&mut self, mut op: DiskOp) {
        let mut at = self.ops.len();
        if let DiskOp::Rewrite { for_purge, .. } = &mut op {
            let mut index = 0;
            self.ops.retain(|queued| {
                let superseded = match queued {
                    DiskOp::Append { .. } => true,
                    DiskOp::Rewrite {
                        for_purge: purges, ..
                    } => {
                        *for_purge |= *purges;
                        true
                    }
                    DiskOp::WipeProfile { .. } | DiskOp::Flush(_) => false,
                };
                if superseded {
                    at = at.min(index);
                }
                index += 1;
                !superseded
            });
        }
        self.ops.insert(at, op);
    }
}

#[derive(Default)]
pub(super) struct DiskLane {
    pub(super) queue: Mutex<DiskQueue>,
    pub(super) changed: Condvar,
}

impl DiskLane {
    pub(super) fn take_next_op(&self) -> Option<DiskOp> {
        let mut queue = self.queue.lock();
        self.changed
            .wait_while(&mut queue, |queue| queue.ops.is_empty() && !queue.closed);
        queue.ops.pop_front()
    }

    pub(super) fn close(&self) {
        self.queue.lock().closed = true;
        self.changed.notify_one();
    }

    #[cfg(test)]
    pub(super) fn pending_bytes(&self) -> u64 {
        let queue = self.queue.lock();
        let lines = queue.ops.iter().flat_map(|op| match op {
            DiskOp::Append { lines, .. } => lines.as_slice(),
            DiskOp::Rewrite { lines, .. } => lines.as_slice(),
            DiskOp::WipeProfile { .. } | DiskOp::Flush(_) => &[],
        });
        lines.map(|line| line.len() as u64 + 1).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;

    const KINDS: [&str; 5] = ["append", "rewrite", "purge", "wipe", "flush"];

    fn check_push_order(kinds: &[&str]) {
        let mut queue = DiskQueue::default();
        let mut flushes = Vec::new();
        for (index, kind) in kinds.iter().enumerate() {
            let path = PathBuf::from(index.to_string());
            queue.push(match *kind {
                "append" => DiskOp::Append {
                    path,
                    lines: Vec::new(),
                },
                "wipe" => DiskOp::WipeProfile {
                    data_dir: path,
                    profile: String::new(),
                },
                "flush" => {
                    let (done, acked) = mpsc::channel();
                    flushes.push((index, acked));
                    DiskOp::Flush(done)
                }
                rewrite => DiskOp::Rewrite {
                    path,
                    lines: Vec::new().into_iter(),
                    for_purge: rewrite == "purge",
                },
            });
        }

        let is_barrier = |index: &usize| matches!(kinds[*index], "wipe" | "flush");
        let data_before = |end: usize| {
            let data = (0..end).filter(|index| !is_barrier(index));
            data.fold(0u32, |mask, index| mask | (1 << index))
        };
        let pushed_at = |path: &Path| path.to_str().unwrap().parse::<usize>().unwrap();
        let mut covered = 0u32;
        let mut last_data = None;
        let mut barriers = Vec::new();
        let mut rewrites = Vec::new();
        for op in &queue.ops {
            let barrier = match op {
                DiskOp::Append { path, .. } => {
                    let at = pushed_at(path);
                    assert!(last_data.is_none_or(|last| last < at), "{kinds:?}");
                    last_data = Some(at);
                    covered |= 1 << at;
                    continue;
                }
                DiskOp::Rewrite {
                    path, for_purge, ..
                } => {
                    let at = pushed_at(path);
                    assert!(last_data.is_none_or(|last| last < at), "{kinds:?}");
                    last_data = Some(at);
                    covered = data_before(at + 1);
                    rewrites.push(*for_purge);
                    continue;
                }
                DiskOp::WipeProfile { data_dir, .. } => pushed_at(data_dir),
                DiskOp::Flush(done) => {
                    done.send(()).unwrap();
                    let mut acked = flushes.iter().filter(|(_, acked)| acked.try_recv().is_ok());
                    acked.next().unwrap().0
                }
            };
            let needed = data_before(barrier);
            assert_eq!(covered & needed, needed, "{barrier} runs early: {kinds:?}");
            barriers.push(barrier);
        }
        let pushed_barriers: Vec<usize> = (0..kinds.len()).filter(is_barrier).collect();
        assert_eq!(barriers, pushed_barriers, "{kinds:?}");
        assert_eq!(covered, data_before(kinds.len()), "data lost: {kinds:?}");
        assert!(rewrites.len() <= 1, "{kinds:?}");
        assert_eq!(
            rewrites.contains(&true),
            kinds.contains(&"purge"),
            "{kinds:?}"
        );
    }

    #[test]
    fn every_short_push_order_keeps_data_barriers_and_purges() {
        for length in 1..=6 {
            for code in 0..KINDS.len().pow(length) {
                let kind_at = |place| KINDS[code / KINDS.len().pow(place) % KINDS.len()];
                check_push_order(&(0..length).map(kind_at).collect::<Vec<_>>());
            }
        }
    }
}
