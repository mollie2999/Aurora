//! Which cards of a hub stand beside each other. Steam's page sorts a card by
//! the shape of its picture or the length of its text, goes through a fixed
//! list of rows, and gives each place of a row the first card that fits it.
//! Its numbers were read off the page; the code is our own.

use egui::{Rect, pos2, vec2};

/// Shapes, one bit each. The last three: it may be cut to fit such a place.
const SMALL: u8 = 1;
const MEDIUM: u8 = 2;
const LARGE: u8 = 4;
const WIDE: u8 = 8;
const TALL: u8 = 16;
const CUT_MEDIUM: u8 = 32;
const CUT_LARGE: u8 = 64;
const CUT_TALL: u8 = 128;

/// Between two cards.
pub const GAP: f32 = 10.0;
/// What a card has beside its picture or its text: the names under it and the edge.
const REST: f32 = 97.0;
/// How high Steam makes the text of a card.
const TEXT: f32 = 250.0;

/// The shapes that a card can pass for, and those that suit it best.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shape {
    any: u8,
    best: u8,
}

impl Shape {
    /// A card with a picture of this size. A height of 0: it did not load.
    pub fn picture((width, height): (f32, f32)) -> Shape {
        let ratio = if height > 0.0 { width / height } else { 1.0 };
        let same = |any| Shape { any, best: any };
        match ratio {
            _ if ratio > 2.0 => same(WIDE),
            _ if ratio > 1.4 => same(LARGE | CUT_LARGE | if width >= 1024.0 { WIDE } else { 0 }),
            _ if ratio > 1.33 => same(MEDIUM | CUT_MEDIUM),
            _ if ratio <= 1.0 && width >= 512.0 => Shape { any: SMALL | TALL | CUT_TALL, best: TALL | CUT_TALL },
            _ => same(SMALL),
        }
    }

    /// A card with a text of so many letters of HTML, `pictured` with a
    /// picture in it. News also stand in a small place.
    pub fn text(letters: u32, pictured: bool, news: bool) -> Shape {
        let (any, best) = match letters {
            1501.. => (TALL, TALL),
            1201.. if pictured => (TALL, TALL),
            701.. => (MEDIUM | LARGE, LARGE),
            _ if pictured => (MEDIUM | LARGE, LARGE),
            301.. => (MEDIUM, MEDIUM),
            _ => (SMALL | MEDIUM, SMALL),
        };
        let more = if news { SMALL | CUT_MEDIUM } else { 0 };
        Shape { any: any | more, best: best | more }
    }
}

/// The part of the width that a place has.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    All,
    Half,
    Third,
    TwoThirds,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum High {
    /// As high as the lowest card. The others are cut.
    Least,
    /// Two small cards beside a tall one, which stands at the left or at the right.
    TallLeft,
    TallRight,
    /// As high as wide.
    Square,
}

/// A row: the shapes of the card that begins it, and what its places take.
#[derive(PartialEq, Debug)]
pub struct Row {
    begins: u8,
    places: &'static [(Part, u8)],
    high: High,
}

const BESIDE_TALL: u8 = SMALL | CUT_MEDIUM | CUT_LARGE | CUT_TALL;

static ROWS: [Row; 8] = [
    Row { begins: TALL, places: &[(Part::TwoThirds, TALL), (Part::Third, BESIDE_TALL), (Part::Third, BESIDE_TALL)], high: High::TallLeft },
    Row { begins: WIDE, places: &[(Part::All, WIDE)], high: High::Least },
    Row { begins: SMALL | MEDIUM, places: &[(Part::Half, SMALL | CUT_MEDIUM); 2], high: High::Least },
    Row { begins: LARGE, places: &[(Part::TwoThirds, CUT_LARGE), (Part::Third, SMALL)], high: High::Least },
    Row { begins: TALL, places: &[(Part::TwoThirds, TALL), (Part::Third, BESIDE_TALL), (Part::Third, BESIDE_TALL)], high: High::TallRight },
    Row { begins: SMALL | MEDIUM, places: &[(Part::Third, SMALL | CUT_MEDIUM); 3], high: High::Least },
    Row { begins: MEDIUM | LARGE, places: &[(Part::Half, CUT_MEDIUM | CUT_LARGE); 2], high: High::Least },
    Row { begins: SMALL, places: &[(Part::Third, SMALL), (Part::TwoThirds, CUT_LARGE)], high: High::Least },
];

/// Where nothing of that can be filled. The last one always can.
static LAST: [Row; 4] = [
    Row { begins: TALL, places: &[(Part::Half, TALL); 2], high: High::Square },
    Row { begins: TALL, places: &[(Part::Half, TALL), (Part::Half, MEDIUM | LARGE)], high: High::Least },
    Row { begins: LARGE, places: &[(Part::Third, LARGE); 3], high: High::Least },
    Row { begins: !0, places: &[(Part::All, !0)], high: High::Least },
];

/// The next row from `from` on, round and round, that `left` cards can fill and
/// whose first card may have this shape.
fn next(rows: &[Row], from: usize, best: u8, left: usize) -> Option<usize> {
    (0..rows.len()).map(|i| (from + i) % rows.len()).find(|i| rows[*i].begins & best != 0 && rows[*i].places.len() <= left)
}

/// Take a card for each place out of `left`. When one stays empty, those that
/// were taken go back, to the front, and there is no row.
fn fill(row: &Row, left: &mut Vec<(usize, Shape)>) -> Option<Vec<usize>> {
    let mut taken: Vec<(usize, Shape)> = Vec::new();
    for (_, takes) in row.places {
        match left.iter().position(|c| c.1.best & takes != 0).or_else(|| left.iter().position(|c| c.1.any & takes != 0)) {
            Some(i) => taken.push(left.remove(i)),
            None => {
                left.splice(0..0, taken);
                return None;
            }
        }
    }
    Some(taken.into_iter().map(|c| c.0).collect())
}

/// The rows of a page of cards, each with the numbers of its cards. A page
/// begins with the row that has its number, `page` counting from 1.
pub fn lay(page: usize, cards: &[Shape]) -> Vec<(&'static Row, Vec<usize>)> {
    let first = page.saturating_sub(1) % ROWS.len();
    let mut left: Vec<(usize, Shape)> = cards.iter().copied().enumerate().collect();
    let mut out = Vec::new();
    let mut at = first;
    while !left.is_empty() {
        let mut found = None;
        // Steam gives up after nine rows that could not be filled.
        for _ in 0..=ROWS.len() {
            let Some(i) = next(&ROWS, at, left[0].1.best, left.len()) else { break };
            at = (i + 1) % ROWS.len();
            found = fill(&ROWS[i], &mut left).map(|cards| (&ROWS[i], cards));
            if found.is_some() {
                break;
            }
        }
        if found.is_none() {
            at = first;
            found = LAST.iter().find_map(|row| (row.begins & left[0].1.best != 0 && row.places.len() <= left.len()).then(|| fill(row, &mut left).map(|cards| (row, cards)))?);
        }
        let Some(row) = found else { break };
        out.push(row);
    }
    out
}

/// The places of a row that is `wide` points wide, and its height. `content`:
/// how high the picture of each card would be over a width, `None` for text.
pub fn places(row: &Row, wide: f32, content: &[Option<f32>]) -> (Vec<Rect>, f32) {
    let page = wide + GAP;
    let width = |part| match part {
        Part::All => wide,
        Part::Half => page / 2.0 - GAP,
        Part::Third => page / 3.0 - GAP,
        Part::TwoThirds => page * 2.0 / 3.0 - GAP,
    };
    let widths: Vec<f32> = row.places.iter().map(|p| width(p.0)).collect();
    let place = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
    match row.high {
        High::TallLeft | High::TallRight => {
            let tall = (page * 628.0 / 960.0).floor().max(400.0);
            let small = ((tall - 108.0) / 2.0).floor();
            let (x, beside) = if row.high == High::TallLeft { (0.0, widths[0] + GAP) } else { (widths[1] + GAP, 0.0) };
            let rects = vec![place(x, 0.0, widths[0], tall + REST), place(beside, 0.0, widths[1], small + REST), place(beside, small + REST + GAP, widths[2], small + 1.0 + REST)];
            (rects, tall + REST)
        }
        High::Square | High::Least => {
            let high = match row.high {
                High::Square => widths[0] - 2.0,
                _ => widths.iter().zip(content).map(|(w, ratio)| ratio.map_or(TEXT, |r| picture(*w, r) + GAP)).fold(f32::INFINITY, f32::min),
            } + REST;
            let mut x = 0.0;
            let rects = widths.iter().map(|w| {
                let rect = place(x, 0.0, *w, high);
                x += w + GAP;
                rect
            });
            (rects.collect(), high)
        }
    }
}

/// Whether the cards of the row are cut in their middle. A tall row keeps the
/// top of a picture, and leaves room under one that is too low.
pub fn cut_in_the_middle(row: &Row) -> bool {
    row.high == High::Least
}

/// How high the picture of a card of this width is. `ratio`: its height over its width.
pub fn picture(width: f32, ratio: f32) -> f32 {
    ((width - 12.0) * ratio).floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(lengths: &[u32]) -> Vec<Shape> {
        lengths.iter().map(|n| Shape::text(*n, false, false)).collect()
    }

    fn order(page: usize, cards: &[Shape]) -> Vec<Vec<usize>> {
        lay(page, cards).into_iter().map(|r| r.1).collect()
    }

    #[test]
    fn a_card_has_the_shape_of_its_picture_or_its_text() {
        assert_eq!(Shape::picture((1024.0, 576.0)).best, LARGE | CUT_LARGE | WIDE);
        assert_eq!(Shape::picture((480.0, 270.0)).best, LARGE | CUT_LARGE);
        assert_eq!(Shape::picture((1024.0, 768.0)).best, MEDIUM | CUT_MEDIUM);
        assert_eq!((Shape::picture((512.0, 512.0)).any, Shape::picture((268.0, 268.0)).any), (SMALL | TALL | CUT_TALL, SMALL));
        assert_eq!(Shape::picture((512.0, 0.0)), Shape::picture((512.0, 512.0)));
        assert_eq!([300, 301, 701, 1501].map(|n| Shape::text(n, false, false).best), [SMALL, MEDIUM, LARGE, TALL]);
        assert_eq!([100, 1201].map(|n| Shape::text(n, true, false).best), [LARGE, TALL]);
        assert_eq!(Shape::text(2000, false, true).best, TALL | SMALL | CUT_MEDIUM);
    }

    #[test]
    fn cards_stand_where_steams_page_puts_them() {
        // Three pages as Steam's own script laid them out.
        assert_eq!(order(1, &texts(&[900, 400, 250, 2000, 100, 250])), [vec![0], vec![2, 4], vec![5], vec![1], vec![3]]);
        let square = Shape::picture((512.0, 512.0));
        let shot = Shape::picture((1024.0, 576.0));
        let small = Shape::text(100, false, false);
        assert_eq!(order(1, &[square, small, shot, small, shot, shot]), [vec![0, 1, 2], vec![3, 4], vec![5]]);
        assert_eq!(order(2, &[shot, shot, shot, small, square, small]), [vec![0], vec![1, 3], vec![2], vec![4, 5]]);
        // Every card has its place, and only one.
        for page in 1..12 {
            let mut all: Vec<usize> = lay(page, &[square, small, shot, small, square, shot, small]).into_iter().flat_map(|r| r.1).collect();
            all.sort_unstable();
            assert_eq!(all, [0, 1, 2, 3, 4, 5, 6]);
        }
    }

    #[test]
    fn rows_share_the_width_of_the_page() {
        let (rects, high) = places(&ROWS[0], 948.0, &[None; 3]);
        assert_eq!((high, rects[0].height(), rects[1].height()), (723.0, 723.0, 356.0));
        assert_eq!((rects[2].bottom(), rects[2].right().round()), (723.0, 948.0));
        let (mirrored, _) = places(&ROWS[4], 948.0, &[None; 3]);
        assert_eq!((mirrored[0].right().round(), mirrored[1].left()), (948.0, 0.0));
        // Text is 347 high. A lower picture lowers the text beside it.
        let two = &ROWS[2];
        assert_eq!(places(two, 948.0, &[None, None]).0[1], Rect::from_min_size(pos2(479.0, 0.0), vec2(469.0, 347.0)));
        assert_eq!(places(two, 948.0, &[Some(0.5), None]).1, 228.0 + 107.0);
        assert_eq!(places(two, 948.0, &[Some(1.0), None]).1, 347.0);
    }
}
