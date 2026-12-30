//! Play order when shuffling, and the small random generator behind it.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::Track;
use crate::settings::ShuffleAlgorithm;

/// Small seeded generator (mulberry32): the same seed always gives the same sequence. Good enough
/// for play orders and decorative patterns, not for secrets.
#[derive(Clone, Debug)]
pub struct Random {
    state: u32,
}

impl Random {
    pub fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    /// Seeded from the system, so every call gives a different sequence.
    pub fn from_entropy() -> Self {
        let mut seed = [0; 4];
        if getrandom::fill(&mut seed).is_err() {
            // A predictable shuffle is better than none.
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            return Self::new(nanos);
        }
        Self::new(u32::from_le_bytes(seed))
    }

    /// The next number in `[0, 1)`.
    pub fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

fn fisher_yates(items: &mut [usize], random: &mut Random) {
    for i in (1..items.len()).rev() {
        let j = (random.next_f64() * (i + 1) as f64) as usize;
        items.swap(i, j);
    }
}

fn artist_key(track: &Track) -> String {
    let artist = track.artists.first();
    artist
        .map(|a| a.id.as_deref().unwrap_or(&a.name))
        .unwrap_or(&track.artist_line)
        .to_lowercase()
}

/// Play order over the indices of `tracks` that starts with `first`.
///
/// - `Random`: uniform Fisher–Yates.
/// - `Balanced`: spreads each artist's tracks evenly over the list (each artist gets positions
///   k/n with a random offset and a little jitter), so the same artist rarely plays twice in a row.
pub fn shuffle_order<T: Borrow<Track>>(
    tracks: &[T],
    first: usize,
    algorithm: ShuffleAlgorithm,
    random: &mut Random,
) -> Vec<usize> {
    let mut rest: Vec<usize> = (0..tracks.len()).filter(|&i| i != first).collect();
    let mut order = Vec::with_capacity(rest.len() + 1);
    order.push(first);
    if algorithm == ShuffleAlgorithm::Random {
        fisher_yates(&mut rest, random);
        order.extend(rest);
        return order;
    }

    // Groups in the order their artists first appear, so a seed gives the same result every time.
    let mut group_of: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in rest {
        let group = *group_of
            .entry(artist_key(tracks[i].borrow()))
            .or_insert(groups.len());
        if group == groups.len() {
            groups.push(Vec::new());
        }
        groups[group].push(i);
    }
    let mut placed: Vec<(f64, usize)> = Vec::new();
    for mut group in groups {
        fisher_yates(&mut group, random);
        let n = group.len() as f64;
        let offset = random.next_f64() / n;
        for (k, index) in group.into_iter().enumerate() {
            let jitter = (random.next_f64() - 0.5) * 0.2 / n;
            placed.push((k as f64 / n + offset + jitter, index));
        }
    }
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    order.extend(placed.into_iter().map(|(_, index)| index));
    order
}

/// Interleaves recommendations into an order: after every `every` items one of the `recommended`
/// indices is inserted (the app uses 3).
pub fn interleave(order: &[usize], recommended: &[usize], every: usize) -> Vec<usize> {
    let mut result = Vec::with_capacity(order.len() + recommended.len());
    let mut recommendations = recommended.iter();
    for (i, &index) in order.iter().enumerate() {
        result.push(index);
        if every > 0
            && (i + 1).is_multiple_of(every)
            && let Some(&extra) = recommendations.next()
        {
            result.push(extra);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ArtistRef;
    use std::sync::Arc;

    fn library(artists: usize, per_artist: usize) -> Vec<Arc<Track>> {
        (0..artists)
            .flat_map(|a| (0..per_artist).map(move |t| (a, t)))
            .map(|(a, t)| {
                Arc::new(Track {
                    id: format!("a{a}t{t}"),
                    artists: vec![ArtistRef {
                        id: Some(format!("artist{a}")),
                        name: format!("Artist {a}"),
                    }],
                    artist_line: format!("Artist {a}"),
                    ..Track::default()
                })
            })
            .collect()
    }

    fn adjacent_repeats(tracks: &[Arc<Track>], order: &[usize]) -> usize {
        order
            .windows(2)
            .filter(|w| tracks[w[0]].artists == tracks[w[1]].artists)
            .count()
    }

    #[test]
    fn is_a_permutation_that_starts_with_the_chosen_track() {
        let tracks = library(4, 5);
        for algorithm in [ShuffleAlgorithm::Random, ShuffleAlgorithm::Balanced] {
            let order = shuffle_order(&tracks, 7, algorithm, &mut Random::new(1));
            assert_eq!(order[0], 7);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..tracks.len()).collect::<Vec<_>>());
        }
    }

    #[test]
    fn balanced_repeats_artists_back_to_back_far_less_than_random() {
        let tracks = library(5, 8);
        let repeats = |algorithm| {
            (1..=50)
                .map(|seed| {
                    let order = shuffle_order(&tracks, 0, algorithm, &mut Random::new(seed));
                    adjacent_repeats(&tracks, &order)
                })
                .sum::<usize>()
        };
        let random = repeats(ShuffleAlgorithm::Random);
        let balanced = repeats(ShuffleAlgorithm::Balanced);
        assert!(balanced * 2 < random, "{balanced} vs {random}");
    }

    #[test]
    fn the_same_seed_gives_the_same_numbers_in_range() {
        let mut a = Random::new(42);
        let mut b = Random::new(42);
        for _ in 0..1000 {
            let value = a.next_f64();
            assert_eq!(value, b.next_f64());
            assert!((0.0..1.0).contains(&value));
        }
        assert_ne!(Random::new(1).next_f64(), Random::new(2).next_f64());
    }

    #[test]
    fn inserts_one_recommendation_after_every_third_item() {
        assert_eq!(
            interleave(&[0, 1, 2, 3, 4, 5, 6], &[10, 11, 12], 3),
            [0, 1, 2, 10, 3, 4, 5, 11, 6]
        );
        assert_eq!(interleave(&[0, 1], &[10], 0), [0, 1]);
    }
}
