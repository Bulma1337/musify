//! Which `Move` calls turn one playlist order into another.

use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub struct PlaylistMove {
    pub entry_id: String,
    /// Position of the entry after the move (Jellyfin: "NewIndex").
    pub new_index: usize,
}

/// Marks the places of one longest strictly increasing subsequence.
fn longest_increasing_subsequence(values: &[Option<usize>]) -> Vec<bool> {
    // Index into `values` of the smallest tail for each length.
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; values.len()];
    for (i, value) in values.iter().enumerate() {
        let length = tails.partition_point(|&tail| values[tail] < *value);
        if length > 0 {
            previous[i] = Some(tails[length - 1]);
        }
        if length == tails.len() {
            tails.push(i);
        } else {
            tails[length] = i;
        }
    }
    let mut keep = vec![false; values.len()];
    let mut next = tails.last().copied();
    while let Some(i) = next {
        keep[i] = true;
        next = previous[i];
    }
    keep
}

/// The fewest moves that turn the `current` entry order into `target`: entries that are already in
/// the right relative order (a longest increasing subsequence) stay, every other entry is moved
/// right behind its predecessor in the target. Both lists must hold the same unique ids.
pub fn plan_playlist_moves(
    current: &[impl AsRef<str>],
    target: &[impl AsRef<str>],
) -> Vec<PlaylistMove> {
    let mut work: Vec<&str> = current.iter().map(AsRef::as_ref).collect();
    let position: HashMap<&str, usize> = work.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let places: Vec<Option<usize>> = target
        .iter()
        .map(|id| position.get(id.as_ref()).copied())
        .collect();
    let keep = longest_increasing_subsequence(&places);
    let mut moves = Vec::new();
    for (index, entry) in target.iter().enumerate() {
        if keep[index] {
            continue;
        }
        let entry = entry.as_ref();
        let Some(at) = work.iter().position(|id| *id == entry) else {
            continue;
        };
        work.remove(at);
        let new_index = match index.checked_sub(1) {
            None => 0,
            Some(before) => {
                let before = target[before].as_ref();
                let found = work.iter().position(|id| *id == before);
                found.map_or(0, |i| i + 1)
            }
        };
        work.insert(new_index, entry);
        moves.push(PlaylistMove {
            entry_id: entry.to_owned(),
            new_index,
        });
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(current: &[&str], target: &[&str]) -> Vec<(String, usize)> {
        plan_playlist_moves(current, target)
            .into_iter()
            .map(|m| (m.entry_id, m.new_index))
            .collect()
    }

    fn expected(list: &[(&str, usize)]) -> Vec<(String, usize)> {
        list.iter().map(|(id, i)| ((*id).to_owned(), *i)).collect()
    }

    #[test]
    fn computes_minimal_moves_for_simple_cases() {
        assert_eq!(moves(&["a", "b", "c"], &["a", "b", "c"]), expected(&[]));
        assert_eq!(
            moves(&["a", "b", "c", "d"], &["b", "c", "d", "a"]),
            expected(&[("a", 3)])
        );
        assert_eq!(
            moves(&["a", "b", "c", "d"], &["d", "a", "b", "c"]),
            expected(&[("d", 0)])
        );
        assert_eq!(
            moves(&["a", "b", "c", "d", "e"], &["e", "d", "c", "b", "a"]),
            expected(&[("e", 0), ("d", 1), ("c", 2), ("b", 3)])
        );
    }

    #[test]
    fn always_reaches_the_target_order() {
        let mut seed: u64 = 12_345;
        let mut random = move |below: usize| {
            seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
            // The low bits of this generator repeat quickly.
            (seed >> 16) as usize % below
        };
        for _ in 0..300 {
            let size = 1 + random(14);
            let current: Vec<String> = (0..size).map(|i| format!("e{i}")).collect();
            let mut target = current.clone();
            for i in (1..size).rev() {
                target.swap(i, random(i + 1));
            }
            let planned = plan_playlist_moves(&current, &target);
            assert!(planned.len() < size);
            let mut work = current.clone();
            for m in planned {
                let at = work.iter().position(|id| *id == m.entry_id).unwrap();
                let entry = work.remove(at);
                work.insert(m.new_index, entry);
            }
            assert_eq!(work, target);
        }
    }
}
