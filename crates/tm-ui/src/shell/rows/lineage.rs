use tm_core::ProcessKey;
use tm_windows::details::Record;

use std::collections::HashMap;

/// Indices are local to this projection. Only link a child to an unambiguous, older
/// instance in the same snapshot. Strict creation order makes the graph acyclic.
fn roots<'a>(
    len: usize,
    row: impl Fn(usize) -> &'a Record,
    link: impl Fn(&Record, &Record) -> bool,
) -> Vec<usize> {
    let mut by_pid = HashMap::with_capacity(len);
    for i in 0..len {
        by_pid
            .entry(row(i).key.pid)
            .and_modify(|p| *p = usize::MAX)
            .or_insert(i);
    }
    let mut parent: Vec<_> = (0..len)
        .map(|i| {
            let child = row(i);
            if child.parent != 0
                && let Some(&p) = by_pid.get(&child.parent)
                && p != usize::MAX
            {
                let candidate = row(p);
                if matches!((candidate.key.created_at, child.key.created_at), (Some(a), Some(b)) if a < b)
                    && link(child, candidate)
                {
                    return p;
                }
            }
            i
        })
        .collect();
    // Flatten each discovered path. Later siblings do not walk their ancestry again.
    for i in 0..len {
        let mut root = i;
        while parent[root] != root {
            root = parent[root];
        }
        let mut p = i;
        while parent[p] != root {
            let next = parent[p];
            parent[p] = root;
            p = next;
        }
    }
    parent
}

pub(super) fn families(records: &[Record], visible: &[usize]) -> Vec<usize> {
    roots(
        visible.len(),
        |i| &records[visible[i]],
        |child, parent| parent.path.is_some() && parent.path == child.path,
    )
}

pub(super) fn branch(records: &[Record], key: ProcessKey) -> Vec<usize> {
    let Some(anchor) = records.iter().position(|r| r.key == key) else {
        return Vec::new();
    };
    // Stop at the selected instance even if it has a live parent of its own.
    roots(records.len(), |i| &records[i], |child, _| child.key != key)
        .into_iter()
        .enumerate()
        .filter_map(|(i, root)| (root == anchor).then_some(i))
        .collect()
}
