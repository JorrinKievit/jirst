//! A place between two ranks, until Jira gives the real one.

use std::collections::HashSet;

use crate::{
    edits::{Change, Place},
    facts::{Fact, Facts, Index},
};

/// The letters we use. Jira's own ranks, such as `0|i000z8:`, sort among them.
const FIRST: u16 = b'0' as u16;
const LAST: u16 = b'z' as u16;

/// A rank that sorts after `above` and before `below`. `None` is the end of the list.
pub fn between(above: Option<&str>, below: Option<&str>) -> String {
    // Everything before the "|" is the same for all ranks of a site.
    let bucket = above.or(below).and_then(|rank| rank.find('|'));
    let bucket = bucket.map_or("", |end| &above.or(below).unwrap_or_default()[..=end]);
    let rest = |rank: Option<&str>| {
        let rank = rank?.as_bytes();
        Some(
            rank.strip_prefix(bucket.as_bytes())
                .unwrap_or(rank)
                .to_vec(),
        )
    };
    let above = rest(above).unwrap_or_default();
    let mut below = rest(below);
    let mut rank = bucket.as_bytes().to_vec();
    for at in 0.. {
        let low = above.get(at).map_or(FIRST, |letter| (*letter).into());
        // Without anything below, or when they are in the wrong order, there is room to the end.
        let high = below.as_ref().and_then(|below| below.get(at));
        let high = high.map_or(LAST + 1, |letter| (*letter).into());
        if high > low + 1 {
            rank.push(((low + high) / 2) as u8);
            break;
        }
        rank.push(low as u8);
        if high != low {
            below = None;
        }
    }
    String::from_utf8_lossy(&rank).into_owned()
}

/// The place between the cards before and after `at`. Only those that `counts` decide a place.
/// `items` are those that go there. `None` when they are there already, next to each other.
pub fn place(
    ids: &[u64],
    at: usize,
    items: &HashSet<u64>,
    counts: impl Fn(u64) -> bool,
) -> Option<Place> {
    let counts = |id: &&u64| !items.contains(id) && counts(**id);
    let around = |at: usize| {
        let above = ids[..at].iter().rev().find(counts).copied();
        (above, ids[at..].iter().find(counts).copied())
    };
    let was = ids.iter().position(|id| items.contains(id));
    let was = was.filter(|was| {
        let together = ids[*was..].iter().take_while(|id| items.contains(id));
        together.count() == items.len()
    });
    if was.is_some_and(|was| around(was) == around(at)) {
        return None;
    }
    match around(at) {
        (_, Some(below)) => Some(Place::Before(below)),
        (Some(above), None) => Some(Place::After(above)),
        (None, None) => None,
    }
}

/// The changes that give work items a place in the order, one after the other. `field` is the one
/// with the ranks. `None` when the work item at that place has no rank.
pub fn changes(
    field: &str,
    items: &[u64],
    place: Place,
    index: &Index,
) -> Option<Vec<(u64, Change)>> {
    let rank = |it: &Facts| match it.get(field) {
        Some(Fact::Text(rank)) => Some(rank.to_string()),
        _ => None,
    };
    let (Place::Before(next) | Place::After(next)) = place;
    let next = rank(index.item(next)?)?;
    let moving: HashSet<u64> = items.iter().copied().collect();
    let others = index.iter().filter(|it| !moving.contains(&it.id));
    let others = others.filter_map(rank);
    let (mut above, below) = match place {
        Place::Before(_) => (others.filter(|it| *it < next).max(), Some(next)),
        Place::After(_) => {
            let below = others.filter(|it| *it > next).min();
            (Some(next), below)
        }
    };
    let mut place = place;
    let changes = items.iter().map(|item| {
        let shown = between(above.as_deref(), below.as_deref());
        above = Some(shown.clone());
        let change = Change::Rank {
            field: field.into(),
            place,
            shown,
        };
        // That way they go to Jira in one request.
        place = Place::After(*item);
        (*item, change)
    });
    Some(changes.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_between_cards() {
        use Place::{After, Before};
        let ids = [1, 2, 3];
        let all = |_| true;
        let one = |id| HashSet::from([id]);
        assert_eq!(place(&ids, 0, &one(9), all), Some(Before(1)));
        assert_eq!(place(&ids, 3, &one(9), all), Some(After(3)));
        assert_eq!(place(&[], 0, &one(9), all), None);
        // On both sides of itself it stays where it is.
        assert_eq!(place(&ids, 1, &one(2), all), None);
        assert_eq!(place(&ids, 2, &one(2), all), None);
        assert_eq!(place(&ids, 0, &one(2), all), Some(Before(1)));
        // 2 is a sub-task, which says nothing about the place of another card.
        assert_eq!(place(&ids, 1, &one(9), |id| id != 2), Some(Before(3)));
        assert_eq!(place(&ids, 2, &one(1), |id| id != 2), None);
        assert_eq!(place(&[1, 2], 2, &one(9), |id| id != 2), Some(After(1)));
        // Several that are next to each other stay too, and others come together.
        let two = |a, b| HashSet::from([a, b]);
        let ids = [1, 2, 3, 4];
        assert_eq!(place(&ids, 2, &two(2, 3), all), None);
        assert_eq!(place(&ids, 2, &two(2, 4), all), Some(Before(3)));
        assert_eq!(place(&ids, 4, &two(1, 2), all), Some(After(4)));
        assert_eq!(place(&ids, 1, &two(1, 9), all), Some(Before(2)));
    }

    #[test]
    fn rank_between() {
        let ranks = [
            None,
            Some("0|i000z8:"),
            Some("0|i000z8:i"),
            Some("0|i000ze:"),
            Some("0|i000zz:"),
            Some("0|i00100:"),
            Some("0|zzzzzz:"),
        ];
        for (at, above) in ranks.iter().enumerate() {
            for below in ranks[at + 1..].iter().chain([&None]) {
                let rank = between(*above, *below);
                assert!(above.is_none_or(|above| *above < *rank), "{above:?} {rank}");
                assert!(below.is_none_or(|below| *rank < *below), "{rank} {below:?}");
                assert!(rank.starts_with("0|") || (above.is_none() && below.is_none()));
            }
        }
    }

    #[test]
    fn a_thousand_times_at_the_same_spot() {
        let (top, bottom) = ("0|i000z8:", "0|i000z9:");
        for (first, last) in [
            (Some(top), Some(bottom)),
            (None, Some(bottom)),
            (Some(top), None),
        ] {
            let mut below = last.map(String::from);
            let mut above = first.map(String::from);
            for _ in 0..1000 {
                let rank = between(first, below.as_deref());
                assert!(first.is_none_or(|first| *first < *rank));
                assert!(below.is_none_or(|below| rank < below));
                // Longer texts aren't kept in the facts.
                assert!(rank.len() < 255, "{}", rank.len());
                below = Some(rank);
                let rank = between(above.as_deref(), last);
                assert!(above.is_none_or(|above| above < rank));
                assert!(last.is_none_or(|last| *rank < *last));
                assert!(rank.len() < 255, "{}", rank.len());
                above = Some(rank);
            }
        }
    }

    #[test]
    fn strange_ranks_give_something() {
        for (above, below) in [("b", "a"), ("a", "a"), ("a", "a0"), ("é", "ü"), ("", "")] {
            between(Some(above), Some(below));
        }
    }
}
