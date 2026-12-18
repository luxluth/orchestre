//! Where the isles sit on the stage, in grid units.
//!
//! The stage is a [`COLS`] × [`ROWS`] grid with no empty cells: a row of
//! columns, each a stack of isles, like a tiling compositor. Every size is a
//! whole number of units, at least [`MIN_W`] wide and [`MIN_H`] tall. Closing
//! an isle hands its room to a neighbour; adding one splits an isle in two.

pub const COLS: u8 = 12;
pub const ROWS: u8 = 6;
pub const MIN_W: u8 = 3;
pub const MIN_H: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct IsleId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Slot {
    pub id: IsleId,
    pub h: u8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Column {
    pub w: u8,
    pub slots: Vec<Slot>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// A seam between two neighbours, which resizes both when dragged.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Gutter {
    /// Between column `i` and column `i + 1`.
    Col(usize),
    /// Between isle `i` and isle `i + 1` of column `col`.
    Row { col: usize, i: usize },
}

/// A rectangle in grid units.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cells {
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Layout {
    pub cols: Vec<Column>,
}

impl Layout {
    /// A stage holding `id` alone.
    pub fn single(id: IsleId) -> Self {
        Layout {
            cols: vec![Column {
                w: COLS,
                slots: vec![Slot { id, h: ROWS }],
            }],
        }
    }

    /// Column and position in it of `id`.
    pub fn find(&self, id: IsleId) -> Option<(usize, usize)> {
        self.cols
            .iter()
            .enumerate()
            .find_map(|(c, col)| col.slots.iter().position(|s| s.id == id).map(|s| (c, s)))
    }

    pub fn contains(&self, id: IsleId) -> bool {
        self.find(id).is_some()
    }

    pub fn len(&self) -> usize {
        self.cols.iter().map(|c| c.slots.len()).sum()
    }

    /// Every isle and where it sits, column by column, top to bottom.
    pub fn cells(&self) -> Vec<(IsleId, Cells)> {
        let mut out = Vec::with_capacity(self.len());
        let mut x = 0;
        for col in &self.cols {
            let mut y = 0;
            for slot in &col.slots {
                out.push((
                    slot.id,
                    Cells {
                        x,
                        y,
                        w: col.w,
                        h: slot.h,
                    },
                ));
                y += slot.h;
            }
            x += col.w;
        }
        out
    }

    /// Every seam and where it runs: a vertical one has no width, a
    /// horizontal one no height.
    pub fn gutters(&self) -> Vec<(Gutter, Cells)> {
        let mut out = Vec::new();
        let mut x = 0;
        for (c, col) in self.cols.iter().enumerate() {
            let mut y = 0;
            for (i, slot) in col.slots.iter().enumerate().take(col.slots.len() - 1) {
                y += slot.h;
                out.push((
                    Gutter::Row { col: c, i },
                    Cells {
                        x,
                        y,
                        w: col.w,
                        h: 0,
                    },
                ));
            }
            x += col.w;
            if c + 1 < self.cols.len() {
                out.push((
                    Gutter::Col(c),
                    Cells {
                        x,
                        y: 0,
                        w: 0,
                        h: ROWS,
                    },
                ));
            }
        }
        out
    }

    /// Takes `id` off the stage; the isle above it (or below) grows into its
    /// room, or if it had its column alone, the column on its left (or
    /// right). The last isle stays.
    pub fn remove(&mut self, id: IsleId) -> bool {
        let Some((c, s)) = self.find(id) else {
            return false;
        };
        let col = &mut self.cols[c];
        if col.slots.len() > 1 {
            let h = col.slots.remove(s).h;
            let heir = s.saturating_sub(1).min(col.slots.len() - 1);
            col.slots[heir].h += h;
            return true;
        }
        if self.cols.len() == 1 {
            return false;
        }
        let w = self.cols.remove(c).w;
        let heir = c.saturating_sub(1).min(self.cols.len() - 1);
        self.cols[heir].w += w;
        true
    }

    /// Whether `target` has room to be split on `side`.
    pub fn can_split(&self, target: IsleId, side: Side) -> bool {
        let Some((c, s)) = self.find(target) else {
            return false;
        };
        match side {
            Side::Top | Side::Bottom => self.cols[c].slots[s].h >= 2 * MIN_H,
            Side::Left | Side::Right => self.cols[c].w >= 2 * MIN_W,
        }
    }

    /// Puts `new` on `side` of `target`, which gives it half its room.
    /// Above or below, it shares `target`'s height; beside it, it takes half
    /// of its column's width, as a column of its own.
    pub fn split(&mut self, target: IsleId, new: IsleId, side: Side) -> bool {
        if self.contains(new) || !self.can_split(target, side) {
            return false;
        }
        let (c, s) = self.find(target).unwrap();
        match side {
            Side::Top | Side::Bottom => {
                let slots = &mut self.cols[c].slots;
                let h = slots[s].h / 2;
                slots[s].h -= h;
                let at = if side == Side::Top { s } else { s + 1 };
                slots.insert(at, Slot { id: new, h });
            }
            Side::Left | Side::Right => {
                let w = self.cols[c].w / 2;
                self.cols[c].w -= w;
                let at = if side == Side::Left { c } else { c + 1 };
                self.cols.insert(
                    at,
                    Column {
                        w,
                        slots: vec![Slot { id: new, h: ROWS }],
                    },
                );
            }
        }
        true
    }

    /// Finds room for `new` by splitting the biggest isle that can take it:
    /// beside it if it is wider than tall on screen, under it otherwise.
    /// `cell_aspect` is a grid cell's width over its height, in pixels.
    pub fn place(&mut self, new: IsleId, cell_aspect: f32) -> bool {
        let mut isles = self.cells();
        isles.sort_by_key(|(_, r)| std::cmp::Reverse(r.w as u16 * r.h as u16));
        for (id, r) in isles {
            let wide = r.w as f32 * cell_aspect >= r.h as f32;
            let sides = if wide {
                [Side::Right, Side::Bottom]
            } else {
                [Side::Bottom, Side::Right]
            };
            for side in sides {
                if self.split(id, new, side) {
                    return true;
                }
            }
        }
        false
    }

    /// Exchanges the places of `a` and `b`, sizes included.
    pub fn swap(&mut self, a: IsleId, b: IsleId) -> bool {
        let (Some((ac, as_)), Some((bc, bs))) = (self.find(a), self.find(b)) else {
            return false;
        };
        if a == b {
            return false;
        }
        self.cols[ac].slots[as_].id = b;
        self.cols[bc].slots[bs].id = a;
        true
    }

    /// Takes `id` from its place and puts it on `side` of `target`: its room
    /// goes to a neighbour, and `target` gives it half of its own. Nothing
    /// changes when `target` is too small for that.
    pub fn move_to(&mut self, id: IsleId, target: IsleId, side: Side) -> bool {
        if id == target || !self.contains(target) {
            return false;
        }
        let mut moved = self.clone();
        if !moved.remove(id) || !moved.split(target, id, side) {
            return false;
        }
        *self = moved;
        true
    }

    /// Moves `gutter` by `delta` units, toward the right or the bottom when
    /// positive, as far as both its neighbours keep their minimum size.
    pub fn nudge(&mut self, gutter: Gutter, delta: i32) -> bool {
        let (a, b, min) = match gutter {
            Gutter::Col(i) if i + 1 < self.cols.len() => {
                let (l, r) = self.cols.split_at_mut(i + 1);
                (&mut l[i].w, &mut r[0].w, MIN_W)
            }
            Gutter::Row { col, i } => {
                let Some(slots) = self.cols.get_mut(col).map(|c| &mut c.slots) else {
                    return false;
                };
                if i + 1 >= slots.len() {
                    return false;
                }
                let (t, b) = slots.split_at_mut(i + 1);
                (&mut t[i].h, &mut b[0].h, MIN_H)
            }
            Gutter::Col(_) => return false,
        };
        let lo = min as i32 - *a as i32;
        let hi = *b as i32 - min as i32;
        let delta = delta.clamp(lo, hi.max(lo));
        if delta == 0 {
            return false;
        }
        *a = (*a as i32 + delta) as u8;
        *b = (*b as i32 - delta) as u8;
        true
    }

    /// Whether the columns fill the stage's width and each the height,
    /// without an isle under its minimum size.
    #[cfg(test)]
    fn is_tiled(&self) -> bool {
        self.cols.iter().map(|c| c.w as u32).sum::<u32>() == COLS as u32
            && self.cols.iter().all(|c| {
                c.w >= MIN_W
                    && !c.slots.is_empty()
                    && c.slots.iter().map(|s| s.h as u32).sum::<u32>() == ROWS as u32
                    && c.slots.iter().all(|s| s.h >= MIN_H)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: IsleId = IsleId(1);
    const B: IsleId = IsleId(2);
    const C: IsleId = IsleId(3);
    const D: IsleId = IsleId(4);

    /// | A A A A A | B B B B | C C C |, with D under A.
    fn sample() -> Layout {
        Layout {
            cols: vec![
                Column {
                    w: 5,
                    slots: vec![Slot { id: A, h: 4 }, Slot { id: D, h: 2 }],
                },
                Column {
                    w: 4,
                    slots: vec![Slot { id: B, h: 6 }],
                },
                Column {
                    w: 3,
                    slots: vec![Slot { id: C, h: 6 }],
                },
            ],
        }
    }

    #[test]
    fn cells_cover_the_grid() {
        let l = sample();
        assert!(l.is_tiled());
        assert_eq!(
            l.cells(),
            vec![
                (
                    A,
                    Cells {
                        x: 0,
                        y: 0,
                        w: 5,
                        h: 4
                    }
                ),
                (
                    D,
                    Cells {
                        x: 0,
                        y: 4,
                        w: 5,
                        h: 2
                    }
                ),
                (
                    B,
                    Cells {
                        x: 5,
                        y: 0,
                        w: 4,
                        h: 6
                    }
                ),
                (
                    C,
                    Cells {
                        x: 9,
                        y: 0,
                        w: 3,
                        h: 6
                    }
                ),
            ]
        );
        assert_eq!(
            l.gutters().iter().map(|g| g.0).collect::<Vec<_>>(),
            vec![Gutter::Row { col: 0, i: 0 }, Gutter::Col(0), Gutter::Col(1)]
        );
    }

    #[test]
    fn removing_hands_the_room_to_a_neighbour() {
        let mut l = sample();
        assert!(l.remove(D));
        assert_eq!(l.cols[0].slots, vec![Slot { id: A, h: 6 }]);

        assert!(l.remove(A));
        assert_eq!(l.cols[0].w, 9, "the column on the right took the width");

        assert!(l.remove(C));
        assert_eq!(l.cols[0].w, 12, "the column on the left took the width");
        assert!(l.is_tiled());

        assert!(!l.remove(B), "the last isle stays");
    }

    #[test]
    fn splitting_halves_the_target() {
        let mut l = Layout::single(A);
        assert!(l.split(A, B, Side::Right));
        assert_eq!((l.cols[0].w, l.cols[1].w), (6, 6));
        assert!(l.split(B, C, Side::Top));
        assert_eq!(
            l.cols[1].slots,
            vec![Slot { id: C, h: 3 }, Slot { id: B, h: 3 }]
        );
        assert!(!l.split(B, D, Side::Bottom), "3 rows cannot hold two isles");
        assert!(!l.split(A, B, Side::Left), "B is already on the stage");
        assert!(l.is_tiled());
    }

    #[test]
    fn placing_fills_the_biggest_isle_until_full() {
        let mut l = Layout::single(A);
        let mut placed = 0;
        for id in 2..40 {
            if !l.place(IsleId(id), 1.0) {
                break;
            }
            placed += 1;
            assert!(l.is_tiled());
        }
        // 12 × 6 holds at most 4 columns of 3 isles at the minimum size.
        assert_eq!(l.len(), 1 + placed);
        assert!(l.len() <= 12);
        assert!(!l.place(IsleId(99), 1.0));
    }

    #[test]
    fn swapping_exchanges_places() {
        let mut l = sample();
        assert!(l.swap(A, C));
        assert_eq!(l.cols[0].slots[0], Slot { id: C, h: 4 });
        assert_eq!(l.cols[2].slots[0], Slot { id: A, h: 6 });
        assert!(!l.swap(A, A));
        assert!(!l.swap(A, IsleId(9)));
    }

    #[test]
    fn moving_takes_half_the_target() {
        let mut l = sample();
        // D leaves column 0 (A grows back to 6 rows) and goes under B.
        assert!(l.move_to(D, B, Side::Bottom));
        assert_eq!(l.cols[0].slots, vec![Slot { id: A, h: 6 }]);
        assert_eq!(
            l.cols[1].slots,
            vec![Slot { id: B, h: 3 }, Slot { id: D, h: 3 }]
        );
        assert!(l.is_tiled());

        // C had its column alone: B's column takes its width (4 + 3), then
        // C goes to its left as a column of its own, with half of it.
        assert!(!l.move_to(C, A, Side::Left), "A is 5 wide");
        assert!(l.move_to(C, B, Side::Left));
        assert_eq!(
            l.cols.iter().map(|c| c.w).collect::<Vec<_>>(),
            vec![5, 3, 4]
        );
        assert_eq!(l.cols[1].slots, vec![Slot { id: C, h: 6 }]);
        assert!(l.is_tiled());
    }

    #[test]
    fn moving_refuses_a_target_too_small() {
        let mut l = sample();
        let before = l.clone();
        assert!(!l.move_to(A, C, Side::Left), "C is 3 wide");
        assert!(!l.move_to(A, A, Side::Top));
        assert_eq!(l, before);
    }

    #[test]
    fn nudging_stops_at_the_minimum_size() {
        let mut l = sample();
        assert!(l.nudge(Gutter::Col(0), 1));
        assert_eq!((l.cols[0].w, l.cols[1].w), (6, 3));
        assert!(!l.nudge(Gutter::Col(0), 1), "B is at its minimum width");
        assert!(l.nudge(Gutter::Col(0), -10));
        assert_eq!((l.cols[0].w, l.cols[1].w), (3, 6));

        assert!(l.nudge(Gutter::Row { col: 0, i: 0 }, -2));
        assert_eq!((l.cols[0].slots[0].h, l.cols[0].slots[1].h), (2, 4));
        assert!(!l.nudge(Gutter::Row { col: 1, i: 0 }, 1), "no such seam");
        assert!(l.is_tiled());
    }
}
