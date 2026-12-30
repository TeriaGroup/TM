use super::*;
use std::collections::HashSet;
use tm_core::ProcessKey;
use tm_windows::performance::paging::ProcessMemory;

struct Group {
    name: String,
    commit: Option<u64>,
    resident: Option<u64>,
    instances: HashSet<ProcessKey>,
    identified: bool,
}
type Groups = HashMap<String, Group>;
fn group(processes: &[ProcessMemory]) -> Groups {
    let mut groups = Groups::new();
    for p in processes {
        let g = groups
            .entry(p.name.to_lowercase())
            .or_insert_with(|| Group {
                name: p.name.clone(),
                commit: Some(0),
                resident: Some(0),
                instances: Default::default(),
                identified: true,
            });
        g.commit = g.commit.zip(p.commit).and_then(|(a, b)| a.checked_add(b));
        g.resident = g
            .resident
            .zip(p.private_ws)
            .and_then(|(a, b)| a.checked_add(b));
        g.instances.insert(p.key);
        g.identified &= p.key.created_at.is_some();
    }
    groups
}
#[derive(Default, Clone)]
pub(super) struct History {
    checkpoints: VecDeque<(Instant, Arc<Groups>)>,
    latest: Option<(Instant, Arc<Groups>)>,
}
pub(super) struct Delta {
    pub name: String,
    pub commit: Option<i128>,
    pub resident: Option<i128>,
    pub new: Option<usize>,
    pub current_commit: Option<u64>,
    pub current_resident: Option<u64>,
}
impl History {
    pub fn ingest(&mut self, at: Instant, rows: &[ProcessMemory]) {
        // Leave room for an irregularly spaced checkpoint on either side of the target.
        self.checkpoints
            .retain(|(t, _)| at - *t <= Duration::from_secs(310));
        if rows.is_empty() {
            self.latest = None;
            return;
        }
        let groups = Arc::new(group(rows));
        if self
            .checkpoints
            .back()
            .is_none_or(|(t, _)| at - *t >= Duration::from_secs(5))
        {
            self.checkpoints.push_back((at, groups.clone()));
        }
        self.latest = Some((at, groups));
    }
    pub fn compare(&self) -> Option<(Duration, Vec<Delta>)> {
        self.compare_window(Duration::from_secs(300))
    }

    pub fn compare_window(&self, target: Duration) -> Option<(Duration, Vec<Delta>)> {
        let (end, now) = self.latest.as_ref()?;
        let (start, before) = if target == Duration::MAX {
            self.checkpoints.front()?
        } else {
            self.checkpoints
                .iter()
                .min_by_key(|(t, _)| (*end - *t).abs_diff(target))?
        };
        if end == start {
            return None;
        }
        let mut rows = Vec::new();
        for key in now
            .keys()
            .chain(before.keys().filter(|k| !now.contains_key(*k)))
        {
            let a = before.get(key);
            let b = now.get(key);
            let delta = |get: fn(&Group) -> Option<u64>| {
                Some(i128::from(b.map_or(Some(0), get)?) - i128::from(a.map_or(Some(0), get)?))
            };
            let commit = delta(|g| g.commit);
            let resident = delta(|g| g.resident);
            let new =
                (a.is_none_or(|g| g.identified) && b.is_none_or(|g| g.identified)).then(|| {
                    b.map_or(0, |g| {
                        g.instances
                            .iter()
                            .filter(|p| a.is_none_or(|v| !v.instances.contains(*p)))
                            .count()
                    })
                });
            if commit != Some(0) || resident != Some(0) || new != Some(0) {
                rows.push(Delta {
                    name: b.or(a)?.name.clone(),
                    commit,
                    resident,
                    new,
                    current_commit: b.map_or(Some(0), |g| g.commit),
                    current_resident: b.map_or(Some(0), |g| g.resident),
                });
            }
        }
        rows.sort_by(|a, b| {
            b.commit
                .cmp(&a.commit)
                .then(b.resident.cmp(&a.resident))
                .then(a.name.cmp(&b.name))
        });
        Some((*end - *start, rows))
    }
}
