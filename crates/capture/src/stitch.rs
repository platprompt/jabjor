//! Joins pictures of a page, taken while it scrolls down, into one long picture.
//!
//! Each picture is cut into cells one pixel high. Cells that changed since the last picture vote for
//! the distance that brings them back to where they were. Voting by cell instead of by row keeps the
//! result right when something on the page moves by itself, or stays put, such as a sidebar.
use jab_core::image::Image;

const CELL: usize = 48;
/// A scrollbar is at most this wide.
const BAR: usize = 40;

#[derive(Debug, PartialEq)]
pub enum Step {
    /// The page moved up by this many pixels.
    Moved(usize),
    /// Same place: the end of the page, or it did not scroll.
    Still,
    /// The two pictures have too little in common.
    Lost,
}

/// Brightness of each cell, row by row.
pub struct Marks {
    cols: usize,
    v: Vec<i32>,
}
impl Marks {
    pub fn of(i: &Image) -> Marks {
        let cols = (i.w as usize / CELL).max(1);
        let mut v = Vec::with_capacity(cols * i.h as usize);
        for row in i.px.chunks_exact(i.w as usize * 4) {
            v.extend(row.chunks_exact(CELL.min(i.w as usize) * 4).take(cols).map(|c| c.chunks_exact(4).map(|p| p[0] as i32 + 2 * p[1] as i32 + p[2] as i32).sum::<i32>()));
        }
        Marks { cols, v }
    }
    fn at(&self, y: usize, c: usize) -> i32 {
        self.v[y * self.cols + c]
    }
    /// The cell differs from the one above it, so it can tell places apart.
    fn detail(&self, y: usize, c: usize) -> bool {
        y > 0 && (self.at(y, c) - self.at(y - 1, c)).abs() > CELL as i32 * 12
    }
    /// How many cells look different.
    pub fn differs(&self, o: &Marks) -> usize {
        self.v.iter().zip(&o.v).filter(|(a, b)| !same(**a, **b)).count()
    }
    pub fn len(&self) -> usize {
        self.v.len()
    }
}
fn same(a: i32, b: i32) -> bool {
    (a - b).abs() <= CELL as i32 * 2
}

pub struct Stitch {
    w: usize,
    h: usize,
    last: Image,
    marks: Marks,
    /// Page row at the top of the last picture.
    pos: usize,
    /// Finished rows.
    out: Vec<u8>,
    /// Rows at the top and bottom that stay in place while the page scrolls.
    head: usize,
    foot: usize,
    /// For every cell, in how many steps in a row it stayed in place.
    stays: Vec<u16>,
    /// Left edge of the scrollbar, as seen in each step.
    bars: Vec<usize>,
    steps: usize,
}

impl Stitch {
    pub fn new(first: Image) -> Stitch {
        let marks = Marks::of(&first);
        let stays = vec![0; marks.len()];
        Stitch { stays, w: first.w as usize, h: first.h as usize, out: first.px.clone(), last: first, marks, pos: 0, head: 0, foot: 0, bars: vec![], steps: 0 }
    }
    pub fn marks(&self) -> &Marks {
        &self.marks
    }
    /// Height of the page so far.
    pub fn height(&self) -> usize {
        self.pos + self.h
    }
    /// Width the finished picture will have, as far as is known: without the scrollbar once that is found.
    pub fn width(&self) -> usize {
        let mut bars = self.bars.clone();
        bars.sort();
        match bars.get(bars.len() / 2) {
            Some(&x) if bars.len() * 2 >= self.steps => x,
            _ => self.w,
        }
    }
    /// Longest scroll that still leaves enough in common with the last picture.
    pub fn reach(&self) -> usize {
        (self.h - self.head - self.hold()) * 4 / 5
    }
    /// Rows at the bottom that are left for a later picture: a bar that stays in place, and pictures
    /// that the page is still loading.
    fn hold(&self) -> usize {
        self.foot.max(self.h / 3).min(self.h - self.head - 1)
    }
    fn filled(&self) -> usize {
        self.out.len() / (self.w * 4)
    }

    /// Add the next picture. `expected` is how far the page should have moved, if known.
    pub fn push(&mut self, cur: Image, expected: Option<usize>) -> Step {
        assert!((cur.w as usize, cur.h as usize) == (self.w, self.h));
        let now = Marks::of(&cur);
        let step = distance(&self.marks, &now, self.head..self.h - self.foot, expected);
        if let Step::Moved(d) = step {
            self.fixed_parts(&now);
            self.bars.extend(scrollbar(&self.last, &cur, d));
            self.steps += 1;
            let hold = self.hold().min((self.h - d).saturating_sub(self.head));
            self.out.truncate((self.pos + self.h - hold).min(self.filled()) * self.w * 4);
            self.pos += d;
            let from = self.filled() - self.pos.min(self.filled());
            let hold = self.hold();
            self.out.extend_from_slice(&cur.px[from * self.w * 4..(self.h - hold).max(from) * self.w * 4]);
        }
        if step != Step::Lost {
            (self.last, self.marks) = (cur, now);
        }
        step
    }

    /// Find bars that stay at the top or bottom. A column that is also still in the middle is a sidebar.
    /// Lines of text can fall on the same spot by chance, so a cell counts after three steps in a row.
    fn fixed_parts(&mut self, now: &Marks) {
        for (n, stays) in self.stays.iter_mut().enumerate() {
            let (y, c) = (n / now.cols, n % now.cols);
            let still = same(now.v[n], self.marks.v[n]) && now.detail(y, c) && self.marks.detail(y, c);
            *stays = if still { *stays + 1 } else { 0 };
        }
        let enough = (self.steps as u16 + 1).min(3);
        let third = self.h / 3;
        (self.head, self.foot) = (0, 0);
        for c in 0..now.cols {
            let still = |y: &usize| self.stays[y * now.cols + c] >= enough;
            if (third..self.h - third).filter(still).count() > 2 {
                continue;
            }
            if let Some(y) = (0..third).rev().find(still) {
                self.head = self.head.max(y + 1);
            }
            if let Some(y) = (self.h - third..self.h).find(still) {
                self.foot = self.foot.max((self.h - y + 24).min(third));
            }
        }
    }

    /// The whole page, without its scrollbar.
    pub fn finish(mut self) -> Image {
        let from = self.filled().saturating_sub(self.pos).min(self.h);
        self.out.extend_from_slice(&self.last.px[from * self.w * 4..]);
        let rows = self.out.len() / (self.w * 4);
        let width = self.width();
        let page = Image { w: self.w as u32, h: rows as u32, px: self.out };
        if width == self.w { page } else { page.crop(0, 0, width as i32, rows as i32).unwrap_or(page) }
    }
}

/// How far the page moved up between two pictures. `rows` leaves out the bars that stay in place.
fn distance(old: &Marks, now: &Marks, rows: std::ops::Range<usize>, expected: Option<usize>) -> Step {
    let (top, h) = (rows.start, rows.end);
    let (mut moving, mut still) = (vec![], 0);
    for y in top.max(1)..h {
        for c in 0..now.cols {
            if now.detail(y, c) {
                if same(now.at(y, c), old.at(y, c)) {
                    still += 1;
                } else {
                    moving.push((y, c));
                }
            }
        }
    }
    if moving.len() < 8 {
        return Step::Still;
    }
    let every = moving.len().div_ceil(6000);
    let moving: Vec<_> = moving.into_iter().step_by(every).collect();
    // (cells that agree, cells that could be compared) for every distance
    let votes: Vec<(usize, usize)> = (1..(h - top) * 9 / 10)
        .map(|d| {
            let inside = moving.iter().take_while(|(y, _)| y + d < h);
            inside.fold((0, 0), |(yes, all), &(y, c)| (yes + same(now.at(y, c), old.at(y + d, c)) as usize, all + 1))
        })
        .collect();
    // What was asked for is right unless the pictures say otherwise.
    if let Some(e) = expected.filter(|e| (1..=votes.len()).contains(e)) {
        let (yes, all) = votes[e - 1];
        if (yes >= 8 && yes * 10 >= all * 9) || agrees(old, now, top..h, e) {
            return Step::Moved(e);
        }
    }
    let best = votes.iter().map(|v| v.0).max().unwrap_or(0);
    let near = |d: usize| expected.map_or(d, |e| e.abs_diff(d));
    let d = (1..=votes.len()).filter(|d| votes[d - 1].0 * 100 >= best * 98).min_by_key(|d| near(*d)).unwrap_or(1);
    let (yes, all) = votes[d - 1];
    // Few cells must agree well; many may include something that moves by itself.
    if yes >= 8 && yes * 10 >= all * if all < 100 { 8 } else { 5 } {
        Step::Moved(d)
    } else if still >= moving.len() {
        Step::Still // only something on the page moved by itself
    } else {
        Step::Lost
    }
}

/// Nearly every cell fits this distance.
fn agrees(old: &Marks, now: &Marks, rows: std::ops::Range<usize>, d: usize) -> bool {
    let cells = (rows.start * now.cols)..((rows.end - d).max(rows.start) * now.cols);
    let bad = cells.clone().filter(|i| !same(now.v[*i], old.v[i + d * now.cols])).count();
    bad * 50 < cells.len()
}

/// Left edge of a scrollbar: columns at the right that changed, but not together with the page.
fn scrollbar(old: &Image, now: &Image, d: usize) -> Option<usize> {
    let (w, h) = (now.w as usize, now.h as usize);
    let differ = |a: usize, b: usize| (0..3).any(|n| old.px[a * 4 + n].abs_diff(now.px[b * 4 + n]) > 8);
    let moved: Vec<usize> = (w.saturating_sub(BAR)..w)
        .filter(|x| {
            let alone = (0..h - d).filter(|y| differ((y + d) * w + x, y * w + x) && differ(y * w + x, y * w + x)).count();
            alone >= 4
        })
        .collect();
    let (first, last) = (*moved.first()?, *moved.last()?);
    // The thumb sits in the middle of its track, so the track ends as far left as it does right.
    let left = first.checked_sub(w - 1 - last)?;
    (moved.len() == last - first + 1 && first > w.saturating_sub(BAR) && w - left <= BAR).then_some(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 480;
    const H: usize = 400;

    /// A page with text-like marks that differ from line to line, and wide blank gaps.
    fn page(h: usize) -> Image {
        let mut i = Image::new(W as u32, h as u32);
        let mut seed = 7u32;
        for line in (20..h - 20).step_by(24).filter(|l| l / 240 % 3 != 1) {
            for x in (30..W - 60).step_by(6) {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                for y in 0..10 {
                    if seed >> (y + 8) & 1 == 1 {
                        for n in 0..4 {
                            let p = ((line + y) * W + x + n) * 4;
                            i.px[p..p + 3].copy_from_slice(&[30, 30, 30]);
                        }
                    }
                }
            }
        }
        i
    }
    fn fill(i: &mut Image, x: std::ops::Range<usize>, y: std::ops::Range<usize>, c: [u8; 3]) {
        for y in y {
            for x in x.clone() {
                let p = (y * i.w as usize + x) * 4;
                i.px[p..p + 3].copy_from_slice(&c);
            }
        }
    }
    fn seen(page: &Image, top: usize) -> Image {
        page.crop(0, top as i32, W as i32, H as i32).unwrap()
    }
    fn run(page: &Image, by: usize, dress: impl Fn(&mut Image, usize)) -> Image {
        let look = |top| {
            let mut i = seen(page, top);
            dress(&mut i, top);
            i
        };
        let (mut s, mut top, end) = (Stitch::new(look(0)), 0, page.h as usize - H);
        loop {
            let next = (top + by).min(end);
            let step = s.push(look(next), Some(by));
            assert_eq!(step, if next == top { Step::Still } else { Step::Moved(next - top) }, "at {top}");
            if next == top {
                return s.finish();
            }
            top = next;
        }
    }

    #[test]
    fn long_page_comes_back_exactly() {
        let p = page(2350);
        for by in [40, 100, 190] {
            assert!(run(&p, by, |_, _| {}) == p, "steps of {by}");
        }
    }

    #[test]
    fn header_and_chat_button_that_stay_in_place_appear_once() {
        let p = page(1900);
        let out = run(&p, 100, |i, _| {
            fill(i, 0..W, 0..40, [90, 20, 20]);
            fill(i, 20..90, 12..28, [255, 255, 255]);
            fill(i, 400..450, 340..380, [20, 160, 20]);
        });
        assert_eq!((out.w, out.h), (p.w, p.h));
        let count = |x: usize, c: [u8; 3]| (0..out.h as usize).filter(|y| out.px[(y * W + x) * 4..][..3] == c).count();
        assert_eq!(count(5, [90, 20, 20]), 40, "header");
        assert_eq!(count(425, [20, 160, 20]), 40, "chat button");
        // Everything between them is the page itself.
        assert!(out.crop(0, 40, W as i32, 1700) == p.crop(0, 40, W as i32, 1700));
    }

    #[test]
    fn scrollbar_is_cut_off() {
        let p = page(2000);
        let out = run(&p, 100, |i, top| {
            fill(i, W - 16..W, 0..H, [240, 240, 240]);
            let y = top * H / 2000;
            fill(i, W - 12..W - 4, y..y + H * H / 2000, [130, 130, 130]);
        });
        assert_eq!(out.w as usize, W - 16);
        assert!(out == p.crop(0, 0, W as i32 - 16, 2000).unwrap());
    }

    #[test]
    fn moving_picture_does_not_disturb_the_join() {
        let p = page(1900);
        let out = run(&p, 100, |i, top| {
            // A video near the top of the page: different in every picture.
            for y in (60..200).filter(|y| *y >= top && *y - top < H) {
                fill(i, 300..400, y - top..y - top + 1, [(y * 37 + top * 11) as u8, (y * 91 + top) as u8, 90]);
            }
        });
        assert!(out.crop(0, 200, W as i32, 1700) == p.crop(0, 200, W as i32, 1700));
    }

    #[test]
    fn unrelated_picture_is_refused() {
        let (a, mut b) = (page(H), page(3000));
        b = seen(&b, 2400);
        let mut s = Stitch::new(a.clone());
        assert_eq!(s.push(b, Some(100)), Step::Lost);
        assert!(s.finish() == a);
    }
}
