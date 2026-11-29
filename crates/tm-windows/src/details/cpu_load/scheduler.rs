use super::{ProcessKey, Times};
use std::collections::HashMap;

pub(super) struct Event {
    pub time: u64,
    pub kind: Kind,
}
pub(super) enum Kind {
    Switch { cpu: usize, old: u32, new: u32 },
    Start { pid: u32, tid: u32 },
    Exit { tid: u32 },
}
#[derive(Default, Clone)]
struct Lane {
    running: Option<(u32, Option<u32>)>,
    since: u64,
    busy: HashMap<u32, u64>,
    gap: bool,
}
pub(super) type Charges = Vec<Option<HashMap<u32, u64>>>;

pub(super) fn charges(
    mut events: Vec<Event>,
    before: &Times,
    processes: &HashMap<u32, u64>,
    start: u64,
    end: u64,
    cpus: usize,
) -> Result<Charges, String> {
    let mut owners: HashMap<_, _> = before
        .keys()
        .map(|id| (id.tid, (id.born, id.pid)))
        .collect();
    let mut lanes = vec![
        Lane {
            since: start,
            ..Default::default()
        };
        cpus
    ];
    if !events.is_sorted_by_key(|e| e.time) {
        events.sort_by_key(|e| e.time);
    }
    for Event { time, kind } in events {
        match kind {
            Kind::Switch { cpu, old, new } => {
                let lane = lanes
                    .get_mut(cpu)
                    .ok_or("Во время замера изменилась конфигурация ЦП.")?;
                let at = time.clamp(start, end);
                let owner = |tid| {
                    owners
                        .get(&tid)
                        .filter(|(born, _)| *born <= time)
                        .map(|&(_, pid)| pid)
                };
                let outgoing = match lane.running {
                    Some((prev, pid)) => {
                        lane.gap |= old != prev && lane.since < at;
                        pid
                    }
                    None => owner(old),
                };
                if let Some(pid) = outgoing
                    && at > lane.since
                {
                    *lane.busy.entry(pid).or_default() += at - lane.since;
                }
                lane.running = Some((new, owner(new)));
                lane.since = at;
            }
            Kind::Start { pid, tid } => {
                if owners.get(&tid).is_some_and(|&(born, _)| born > time) {
                    continue;
                }
                if processes.contains_key(&pid) {
                    owners.insert(tid, (time, pid));
                } else {
                    owners.remove(&tid);
                }
            }
            Kind::Exit { tid } => {
                if owners.get(&tid).is_some_and(|&(born, _)| born <= time) {
                    owners.remove(&tid);
                }
            }
        }
    }
    if !lanes.iter().any(|c| c.running.is_some()) {
        return Err("Windows не передала события переключения потоков.".into());
    }
    Ok(lanes
        .into_iter()
        .map(|mut c| {
            let (_, pid) = c.running?;
            if let Some(pid) = pid
                && end > c.since
            {
                *c.busy.entry(pid).or_default() += end - c.since;
            }
            (!c.gap).then_some(c.busy)
        })
        .collect())
}

pub(super) fn percentages(
    charges: &Charges,
    keys: &std::collections::HashSet<ProcessKey>,
    interval: u64,
) -> Vec<Option<f64>> {
    charges
        .iter()
        .map(|lane| {
            let counts = lane.as_ref()?;
            let ticks = keys.iter().try_fold(0u64, |sum, k| {
                sum.checked_add(counts.get(&k.pid).copied().unwrap_or(0))
            })?;
            (interval != 0 && ticks <= interval).then(|| 100. * ticks as f64 / interval as f64)
        })
        .collect()
}
