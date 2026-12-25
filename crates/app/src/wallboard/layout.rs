//! What goes where on a wallboard, and elements that fit what they show in the room there is.

use std::{panic::Location, time::Duration};

use gpui_kit::base::TestSupportExt;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Role, Style, Window, div, point, prelude::*,
    px, relative, size,
};
use jirst_core::dashboards::GadgetColour;

use crate::{shell::thousands, theme::ActiveRoles};

/// With this the smallest text, of 12 pixels, is 20.
pub const LEAST: f32 = 1.67;
/// Larger than this, a table shows less without being easier to read.
const MOST: f32 = 2.5;
/// A list with its title and five rows. What is higher can show the rest as "N more".
const ENOUGH: f32 = 260.;
/// Between gadgets and around them, times the scale.
const GAP: f32 = 10.;
/// A gadget needs about this much, before it is drawn larger.
const NARROWEST: f32 = 340.;

/// [`LEAST`] for a screen of this size. One with more pixels isn't larger on the wall.
pub fn least(room: gpui_kit::Size<Pixels>) -> f32 {
    let (width, height) = (f32::from(room.width), f32::from(room.height));
    LEAST * (width / 1920.).min(height / 1080.).max(1.)
}

/// A gadget, as far as its place goes.
#[derive(Clone, Copy)]
pub struct Piece {
    pub column: u16,
    pub colour: GadgetColour,
    pub is_spacer: bool,
    /// What it needs on its dashboard.
    pub height: Pixels,
}

/// The gadgets of each column, from top to bottom, by their place in `all`. Those of one colour
/// below each other are together, because they take turns. A spacer is alone, and ends such a
/// group.
pub fn stacks(all: &[Piece]) -> Vec<Vec<Vec<usize>>> {
    let mut columns: Vec<u16> = all.iter().map(|it| it.column).collect();
    columns.sort_unstable();
    columns.dedup();
    let stack = |column: u16| {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for (at, it) in all.iter().enumerate().filter(|(_, it)| it.column == column) {
            let above = groups.last_mut();
            let joins = |group: &&mut Vec<usize>| {
                let last = all[group[group.len() - 1]];
                last.colour == it.colour && !last.is_spacer && !it.is_spacer
            };
            match above.filter(joins) {
                Some(group) => group.push(at),
                None => groups.push(vec![at]),
            }
        }
        groups
    };
    columns.into_iter().map(stack).collect()
}

/// Which one of a group shows. On its own a dashboard gives each the whole interval. In a slide
/// show they divide it, so each was there before the next dashboard comes.
pub fn turn(passed: Duration, each: Duration, count: usize, is_show: bool) -> usize {
    let (passed, each) = (
        passed.as_millis() as usize,
        each.as_millis().max(1) as usize,
    );
    match is_show {
        true => (passed * count / each).min(count - 1),
        false => passed / each % count,
    }
}

/// Where each group goes in a room of this size, and how much larger than usual it is drawn. All
/// of them always fit.
// ponytail: with very many groups in one column, each only has room for its title. Jira has the
// same, and its help says to use fewer gadgets.
pub fn places(
    all: &[Piece],
    stacks: &[Vec<Vec<usize>>],
    room: gpui_kit::Size<Pixels>,
) -> (Vec<Vec<Bounds<Pixels>>>, f32) {
    let need = |group: &Vec<usize>| {
        let each = group.iter().map(|at| f32::from(all[*at].height));
        each.fold(1., f32::max)
    };
    let count = stacks.len().max(1) as f32;
    let (width, height) = (f32::from(room.width), f32::from(room.height));
    let fits = stacks.iter().map(|stack| {
        let needs: f32 = stack.iter().map(|it| need(it).min(ENOUGH)).sum();
        height / (needs + GAP * (stack.len() + 1) as f32)
    });
    let fits = fits.fold(width / count / (NARROWEST + GAP), f32::min);
    let least = least(room);
    let scale = fits.clamp(least, least / LEAST * MOST);
    let gap = GAP * scale;
    let each = (width - gap * (count + 1.)) / count;
    let stack = |(column, stack): (usize, &Vec<Vec<usize>>)| {
        let left = gap + (each + gap) * column as f32;
        let has = (height - gap * (stack.len() + 1) as f32).max(0.);
        // When there isn't enough for all, a low one gives up less than a high one, or it would
        // only have room for its title.
        let is_tight = stack.iter().map(need).sum::<f32>() * scale > has;
        let weight = |group| {
            if is_tight {
                need(group).sqrt()
            } else {
                need(group)
            }
        };
        // They share all the room, so a dashboard with little on it fills the screen too.
        let share = has / stack.iter().map(weight).sum::<f32>();
        let mut top = gap;
        let places = stack.iter().map(|group| {
            let high = weight(group) * share;
            let place = Bounds::new(point(px(left), px(top)), size(px(each), px(high)));
            top += high + gap;
            place
        });
        places.collect()
    };
    (stacks.iter().enumerate().map(stack).collect(), scale)
}

/// Draws what is in it larger, by the size that text goes by.
pub struct Scaled {
    rem: Pixels,
    child: AnyElement,
}

impl Scaled {
    pub fn new(scale: f32, window: &Window, child: impl IntoElement) -> Scaled {
        Scaled {
            rem: window.rem_size() * scale,
            child: child.into_any_element(),
        }
    }
}

impl Element for Scaled {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // Styles are resolved now, so nothing else has to know.
        let child = &mut self.child;
        let id = window.with_rem_size(Some(self.rem), |window| child.request_layout(window, cx));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = &mut self.child;
        window.with_rem_size(Some(self.rem), |window| {
            child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = &mut self.child;
        window.with_rem_size(Some(self.rem), |window| child.paint(window, cx));
    }
}

/// Shows as many of its parts as fit as a whole, and then how many more there are. It fills what
/// it is in.
pub struct Fits {
    parts: Vec<AnyElement>,
    gap: Pixels,
    /// They stand next to each other, as words do.
    wraps: bool,
    /// The first part is a heading, which is only there with something below it.
    has_head: bool,
    /// How many there are besides these.
    more: usize,
}

impl Fits {
    /// Below each other.
    pub fn rows(parts: Vec<AnyElement>, gap: Pixels) -> Fits {
        Fits {
            parts,
            gap,
            wraps: false,
            has_head: false,
            more: 0,
        }
    }

    pub fn words(parts: Vec<AnyElement>, gap: Pixels) -> Fits {
        Fits {
            wraps: true,
            ..Fits::rows(parts, gap)
        }
    }

    pub fn with_head(mut self) -> Fits {
        self.has_head = true;
        self
    }

    pub fn with_more(mut self, more: usize) -> Fits {
        self.more = more;
        self
    }
}

fn more(count: usize, cx: &App) -> AnyElement {
    let text = format!("{} more", thousands(count as u64));
    div()
        .id("more")
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .text_sm()
        .line_height(relative(1.25))
        .text_color(cx.roles().text_muted)
        .child(text)
        .into_any_element()
}

impl Element for Fits {
    type RequestLayoutState = ();
    /// What is drawn.
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let width = bounds.size.width;
        let across = match self.wraps {
            true => AvailableSpace::MaxContent,
            false => AvailableSpace::Definite(width),
        };
        let space = size(across, AvailableSpace::MinContent);
        let mut parts = std::mem::take(&mut self.parts);
        if !self.wraps {
            // Otherwise a row is only as wide as what is in it, or wider than there is room.
            let wide = |part| div().w(width).child(part).into_any_element();
            parts = parts.into_iter().map(wide).collect();
        }
        if self.has_head && parts.len() > 1 {
            let two = parts.iter_mut().take(2);
            let two = two.map(|it| it.layout_as_root(space, window, cx).height);
            let two = two.fold(px(0.), |all, it| all + it);
            let line = more(1, cx).layout_as_root(space, window, cx).height;
            // Without room for it, a row says more than the heading.
            if two + self.gap + line > bounds.size.height {
                parts.remove(0);
            }
        }
        // Where each one goes, and where it ends, until they are below the edge.
        let mut placed: Vec<(AnyElement, Bounds<Pixels>)> = Vec::new();
        let (mut left, mut top, mut end) = (px(0.), px(0.), px(0.));
        let total = parts.len() + self.more;
        for mut part in parts {
            let its = part.layout_as_root(space, window, cx);
            let is_beside = self.wraps && !placed.is_empty() && left + its.width <= width;
            if !is_beside {
                left = px(0.);
                top = if placed.is_empty() {
                    px(0.)
                } else {
                    end + self.gap
                };
            }
            if top + its.height > bounds.size.height && !placed.is_empty() {
                break;
            }
            placed.push((part, Bounds::new(point(left, top), its)));
            left += its.width + self.gap;
            end = end.max(top + its.height);
        }
        let mut last = None;
        if placed.len() < total {
            // It takes the place of the last ones. The first stays, and without room below that one
            // there is no line, or it would cover it.
            loop {
                let mut line = more(total - placed.len(), cx);
                let high = line.layout_as_root(space, window, cx).height;
                let end = placed.iter().map(|(_, at)| at.bottom());
                let end = end.fold(px(0.), Pixels::max);
                if end + high <= bounds.size.height {
                    // With some space above it, when there is.
                    let top = (end + window.rem_size() * 0.25).min(bounds.size.height - high);
                    last = Some((line, Bounds::new(point(px(0.), top), size(width, high))));
                    break;
                }
                if placed.len() < 2 {
                    break;
                }
                placed.pop();
            }
        }
        let mask = ContentMask { bounds };
        window.with_content_mask(Some(mask), |window| {
            let all = placed.into_iter().chain(last);
            let all = all.map(|(mut it, at)| {
                it.prepaint_at(bounds.origin + at.origin, window, cx);
                it
            });
            all.collect()
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        shown: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for it in shown {
                it.paint(window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GadgetColour::{Blue, Red};

    fn piece(column: u16, colour: GadgetColour, is_spacer: bool) -> Piece {
        Piece {
            column,
            colour,
            is_spacer,
            height: px(300.),
        }
    }

    #[test]
    fn groups_of_one_colour() {
        let all = [
            piece(0, Blue, false),
            piece(2, Red, false),
            piece(0, Blue, false),
            piece(0, Red, false),
            piece(0, Red, true),
            piece(0, Red, false),
        ];
        let expected = vec![vec![vec![0, 2], vec![3], vec![4], vec![5]], vec![vec![1]]];
        assert_eq!(stacks(&all), expected);
    }

    #[test]
    fn turns() {
        let at = |seconds, is_show| {
            turn(
                Duration::from_secs(seconds),
                Duration::from_secs(30),
                3,
                is_show,
            )
        };
        assert_eq!([0, 29, 30, 60, 90].map(|it| at(it, false)), [0, 0, 1, 2, 0]);
        assert_eq!(
            [0, 9, 10, 20, 29, 35].map(|it| at(it, true)),
            [0, 0, 1, 2, 2, 2]
        );
    }

    #[test]
    fn all_fit() {
        for (rows, columns) in [(1, 1), (3, 2), (6, 4)] {
            let all = (0..columns).flat_map(|column| {
                (0..rows)
                    .map(move |row| piece(column, if row % 2 == 0 { Blue } else { Red }, false))
            });
            let all: Vec<_> = all.collect();
            let stacks = stacks(&all);
            let room = size(px(1920.), px(1080.));
            let (places, scale) = places(&all, &stacks, room);
            assert!((LEAST..=MOST).contains(&scale));
            assert_eq!(places.iter().flatten().count(), all.len());
            for place in places.iter().flatten() {
                assert!(place.right() < room.width && place.bottom() < room.height + px(0.1));
                assert!(place.size.height > px(80.), "{place:?}");
            }
        }
    }
}
