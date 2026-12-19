//! Pure list helpers behind the shuffles.

use model::QueueSong;
use std::collections::HashSet;

/// The shuffle every Shuffle button uses: songs by one artist spread apart, songs heard in the last day held back.
pub fn spread_shuffle_songs(
    songs: Vec<QueueSong>,
    recent_ids: &HashSet<String>,
    rng: &mut impl rand::Rng,
) -> Vec<QueueSong> {
    model::spread_shuffle(
        &songs,
        |q| q.song.artist.clone(),
        |q| recent_ids.contains(&q.song.id.0),
        rng,
    )
}

/// The whole shuffle `order` with `upcoming` (queue positions) playing right after `current`. Songs `upcoming` leaves
/// out keep their places. None when `upcoming` names the playing song, a song twice or one not in the order.
pub fn with_upcoming(order: &[usize], current: usize, upcoming: &[usize]) -> Option<Vec<usize>> {
    let wanted: HashSet<usize> = upcoming.iter().copied().collect();
    if wanted.contains(&current) || wanted.len() != upcoming.len() || !wanted.iter().all(|w| order.contains(w)) {
        return None;
    }
    let rest: Vec<usize> = order.iter().copied().filter(|i| !wanted.contains(i)).collect();
    let at = rest.iter().position(|&i| i == current)?;
    let mut out = rest[..=at].to_vec();
    out.extend_from_slice(upcoming);
    out.extend_from_slice(&rest[at + 1..]);
    Some(out)
}

/// `own` with one of `extra` after every `every` of them; extras that don't fit are left out.
pub fn interleave<T: Clone>(own: &[T], extra: &[T], every: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(own.len() + extra.len());
    let mut e = extra.iter();
    for (i, x) in own.iter().enumerate() {
        out.push(x.clone());
        if (i + 1) % every == 0
            && let Some(x) = e.next()
        {
            out.push(x.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleave_and_upcoming() {
        assert_eq!(
            interleave(&[1, 2, 3, 4, 5, 6, 7], &[10, 11, 12], 3),
            vec![1, 2, 3, 10, 4, 5, 6, 11, 7]
        );
        assert_eq!(with_upcoming(&[2, 0, 1, 3], 2, &[3, 1]), Some(vec![2, 3, 1, 0]));
        assert_eq!(with_upcoming(&[2, 0, 1, 3], 2, &[2]), None);
    }
}
