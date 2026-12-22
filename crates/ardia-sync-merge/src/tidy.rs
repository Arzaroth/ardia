use crate::outgoing::as_float;
use crate::scope::{FileKind, FileMeta, ScopeOptions, ScopeState, Transport, covered, dominates};
use indexmap::{IndexMap, IndexSet};
use std::collections::{BTreeMap, HashMap};

const LONGEST_RUNNING_GAP: f64 = 5.0 * 60_000.0;

#[derive(Default)]
pub(crate) struct RunningTime {
    unsaved: HashMap<String, f64>,
    until: Option<f64>,
}

impl RunningTime {
    pub(crate) fn start_from(&mut self, now: f64) {
        self.until = Some(now);
    }

    fn gap_until(&mut self, now: f64) -> Option<f64> {
        let gap = now - self.until.replace(now)?;
        (gap > 0.0 && gap <= LONGEST_RUNNING_GAP).then_some(gap)
    }
}

impl ScopeState {
    pub fn keep_running_time(&mut self) {
        for (id, ran) in std::mem::take(&mut self.runtime.running.unsaved) {
            if let Some(file) = self.files.get_mut(&id) {
                file.ran = Some(file.ran.unwrap_or(0) + ran as u64);
            }
        }
    }
}

fn holds_more(vv: &BTreeMap<String, u64>, other: &BTreeMap<String, u64>) -> bool {
    dominates(vv, other) && !dominates(other, vv)
}

fn retired_by(files: &IndexMap<String, FileMeta>, vv: &BTreeMap<String, u64>) -> Vec<String> {
    files
        .iter()
        .filter(|(_, f)| match f.k {
            FileKind::Log => covered(vv, (&f.d, f.s.unwrap_or(u64::MAX))),
            FileKind::Snapshot => f.vv.as_ref().is_some_and(|known| holds_more(vv, known)),
            FileKind::Bad => false,
        })
        .map(|(id, _)| id.clone())
        .collect()
}

fn own_snapshots<'a>(
    state: &'a ScopeState,
    device: &'a str,
) -> impl Iterator<Item = (&'a String, &'a FileMeta, f64)> {
    let own = state
        .files
        .iter()
        .filter(move |(_, f)| f.k == FileKind::Snapshot && f.d == device);
    own.map(move |(id, f)| {
        let unsaved = state.runtime.running.unsaved.get(id);
        let ran = f.ran.unwrap_or(0) as f64 + unsaved.copied().unwrap_or(0.0);
        (id, f, ran)
    })
}

pub(crate) fn tidy(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    device: &str,
    options: &ScopeOptions,
) {
    let enough = as_float(options.prune_grace);
    if let Some(gap) = state.runtime.running.gap_until((options.monotonic)()) {
        let counting: Vec<String> = own_snapshots(state, device)
            .filter(|(_, _, ran)| *ran < enough)
            .map(|(id, _, _)| id.clone())
            .collect();
        for id in counting {
            *state.runtime.running.unsaved.entry(id).or_insert(0.0) += gap;
        }
    }
    let retired: IndexSet<String> = own_snapshots(state, device)
        .filter(|(_, _, ran)| *ran >= enough)
        .filter_map(|(_, f, _)| f.vv.as_ref())
        .flat_map(|vv| retired_by(&state.files, vv))
        .collect();
    let retired: Vec<String> = retired.into_iter().collect();
    if !retired.is_empty() && transport.remove(scope, &retired).is_ok() {
        for id in &retired {
            state.files.shift_remove(id);
        }
        state.keep_running_time();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_snapshots_ever_hold_more_than_each_other() {
        let counts = [None, Some(0), Some(1), Some(2), Some(u64::MAX)];
        let mut vectors = Vec::new();
        for a in counts {
            for b in counts {
                let pairs = [("a", a), ("b", b)];
                let known = pairs
                    .into_iter()
                    .filter_map(|(device, count)| Some((device.to_owned(), count?)));
                vectors.push((
                    [a.unwrap_or(0), b.unwrap_or(0)],
                    known.collect::<BTreeMap<String, u64>>(),
                ));
            }
        }
        for (x, first) in &vectors {
            for (y, second) in &vectors {
                let more = x != y && x[0] >= y[0] && x[1] >= y[1];
                assert_eq!(holds_more(first, second), more, "{first:?} {second:?}");
                assert!(!(more && holds_more(second, first)));
            }
        }
    }
}
