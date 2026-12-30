//! Reordering lists by dragging: the payload of a track drag, the move itself, and the small seeded
//! random generator for orders and patterns that must be the same every time.

use std::collections::HashSet;

use crate::model::Tracks;

/// Tracks being dragged between track lists, the queue and the library sidebar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraggedTracks {
    /// Track ids in display order.
    pub track_ids: Vec<String>,
    /// Where the drag started, e.g. "playlist:<id>", "album:<id>", "queue:manual".
    pub origin: String,
    /// Positions inside the origin list (used for reordering within the same list).
    pub indices: Vec<usize>,
    /// The tracks themselves; drop targets like the queue need full tracks. May be empty.
    pub tracks: Tracks,
}

impl DraggedTracks {
    pub fn new(origin: impl Into<String>, tracks: Tracks, indices: Vec<usize>) -> Self {
        Self {
            track_ids: tracks.iter().map(|t| t.id.clone()).collect(),
            origin: origin.into(),
            indices,
            tracks,
        }
    }
}

/// Moves the items at `from` (sorted, unique indices) to `to` (insertion index in the original list)
/// and returns the new list. Keeps the moved items' relative order.
pub fn move_items<T: Clone>(items: &[T], from: &[usize], to: usize) -> Vec<T> {
    let moving: HashSet<usize> = from.iter().copied().collect();
    let moved = from.iter().filter_map(|&i| items.get(i).cloned());
    let mut result: Vec<T> = items
        .iter()
        .enumerate()
        .filter(|(i, _)| !moving.contains(i))
        .map(|(_, item)| item.clone())
        .collect();
    let insert_at = to
        .saturating_sub(from.iter().filter(|&&i| i < to).count())
        .min(result.len());
    result.splice(insert_at..insert_at, moved);
    result
}

/// Small seeded PRNG (mulberry32): the same seed always gives the same sequence in [0, 1).
pub fn seeded_random(seed: u32) -> impl FnMut() -> f64 {
    let mut a = seed;
    move || {
        a = a.wrapping_add(0x6d2b_79f5);
        let mut t = a;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: [&str; 5] = ["a", "b", "c", "d", "e"];

    #[test]
    fn moves_one_item_down_and_up() {
        assert_eq!(move_items(&LIST, &[1], 4), ["a", "c", "d", "b", "e"]);
        assert_eq!(move_items(&LIST, &[3], 0), ["d", "a", "b", "c", "e"]);
    }

    #[test]
    fn moves_several_items_keeping_their_order() {
        assert_eq!(move_items(&LIST, &[0, 2], 5), ["b", "d", "e", "a", "c"]);
        assert_eq!(move_items(&LIST, &[3, 4], 1), ["a", "d", "e", "b", "c"]);
    }

    #[test]
    fn dropping_in_place_changes_nothing() {
        assert_eq!(move_items(&LIST, &[2], 2), LIST);
        assert_eq!(move_items(&LIST, &[2], 3), LIST);
    }

    #[test]
    fn indices_outside_the_list_are_ignored() {
        assert_eq!(move_items(&LIST, &[9], 0), LIST);
        assert_eq!(move_items(&LIST, &[0], 99), ["b", "c", "d", "e", "a"]);
    }

    #[test]
    fn the_same_seed_gives_the_same_sequence() {
        let mut a = seeded_random(2026);
        let mut b = seeded_random(2026);
        let mut other = seeded_random(2027);
        let first: Vec<f64> = (0..100).map(|_| a()).collect();
        assert!(first.iter().all(|v| (0.0..1.0).contains(v)));
        assert!(first.iter().all(|&v| v == b()));
        assert!(first.iter().any(|&v| v != other()));
    }
}
