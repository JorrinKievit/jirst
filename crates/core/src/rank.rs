//! A place between two ranks, until Jira gives the real one.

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

#[cfg(test)]
mod tests {
    use super::*;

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
