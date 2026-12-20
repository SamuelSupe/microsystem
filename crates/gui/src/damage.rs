//! Damage is expressed in screen coordinates. Keep disjoint updates separate
//! when a single bounding box would include large untouched areas.
use microsystem_abi::gui::{self, Rect};

pub const FULL_SCREEN: Rect = Rect {
    x: 0,
    y: 0,
    width: gui::WIDTH,
    height: gui::HEIGHT,
};
const CAPACITY: usize = gui::MAX_DAMAGE_RECTS * 2;

pub fn intersect_rect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right =
        a.x.saturating_add_unsigned(a.width)
            .min(b.x.saturating_add_unsigned(b.width));
    let bottom =
        a.y.saturating_add_unsigned(a.height)
            .min(b.y.saturating_add_unsigned(b.height));
    (right > x && bottom > y).then(|| Rect {
        x,
        y,
        width: right.abs_diff(x),
        height: bottom.abs_diff(y),
    })
}

// The rectangles have already been clipped to the display.
fn bounds(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let right = (a.x + a.width as i32).max(b.x + b.width as i32);
    let bottom = (a.y + a.height as i32).max(b.y + b.height as i32);
    Rect {
        x,
        y,
        width: (right - x) as u32,
        height: (bottom - y) as u32,
    }
}

pub struct DirtyRegions {
    regions: [Rect; CAPACITY],
    count: usize,
}

impl Default for DirtyRegions {
    fn default() -> Self {
        Self::new()
    }
}

impl DirtyRegions {
    pub const fn new() -> Self {
        Self {
            regions: [FULL_SCREEN; CAPACITY],
            count: 0,
        }
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }

    pub fn mark_full(&mut self) {
        self.regions[0] = FULL_SCREEN;
        self.count = 1;
    }

    pub fn push(&mut self, rect: Rect) {
        let Some(mut merged) = intersect_rect(rect, FULL_SCREEN) else {
            return;
        };
        let mut index = 0;
        while index < self.count {
            let other = self.regions[index];
            let combined = bounds(merged, other);
            // Submit short pointer movements in one operation. A 4 KiB
            // patch avoids showing the erase before the new cursor arrives.
            if combined.width * combined.height <= 1024 || intersect_rect(merged, other).is_some() {
                merged = combined;
                self.count -= 1;
                self.regions[index] = self.regions[self.count];
                // The expanded box can now intersect an earlier rectangle.
                index = 0;
            } else {
                index += 1;
            }
        }
        if self.count == self.regions.len() {
            self.mark_full();
            return;
        }
        self.regions[self.count] = merged;
        self.count += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Bound the number of GPU submissions per frame. A compact cluster
    /// merits one transfer, but a pointer jump usually merits two tiny ones.
    pub fn for_present(&mut self) -> &[Rect] {
        if self.count > 1 {
            let rects = &self.regions[..self.count];
            let union = rects.iter().copied().reduce(bounds).unwrap();
            let pixels: u32 = rects.iter().map(|r| r.width * r.height).sum();
            if self.count > 6 || union.width * union.height <= pixels + pixels / 4 {
                self.regions[0] = union;
                self.count = 1;
            }
        }
        &self.regions[..self.count]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn long_pointer_jump_transfers_only_the_two_visible_footprints() {
        let mut damage = DirtyRegions::new();
        let (right, bottom) = (gui::WIDTH as i32, gui::HEIGHT as i32);
        damage.push(rect(-2, -3, 16, 21));
        damage.push(rect(right - 6, bottom - 15, 16, 21));
        damage.push(rect(right, bottom, 200, 40));
        assert_eq!(
            damage.for_present(),
            [rect(0, 0, 14, 18), rect(right - 6, bottom - 15, 6, 15)]
        );
    }

    #[test]
    fn short_pointer_move_stays_together_during_a_monitor_refresh() {
        let mut damage = DirtyRegions::new();
        let monitor = rect(gui::WIDTH as i32 - 358, 412, 290, 190);
        damage.push(rect(72, 41, 14, 20));
        damage.push(monitor);
        damage.push(rect(108, 41, 14, 20));
        let updates = damage.for_present();
        assert_eq!(updates.len(), 2);
        assert!(updates.contains(&rect(72, 41, 50, 20)));
        assert!(updates.contains(&monitor));
    }

    #[test]
    fn merging_an_elbow_cannot_leave_overlapping_alpha_passes() {
        let mut damage = DirtyRegions::new();
        damage.push(rect(1, 8, 3, 4));
        damage.push(rect(0, 0, 10, 5));
        damage.push(rect(8, 4, 3, 10));
        let remote = rect(gui::WIDTH as i32 - 32, 704, 8, 8);
        damage.push(remote);
        assert_eq!(damage.for_present(), [rect(0, 0, 11, 14), remote]);
    }
}
