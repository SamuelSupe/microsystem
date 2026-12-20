use super::FontCache;
use microsystem_abi::gui::{self, Rect};
use microsystem_gui::damage::intersect_rect;

const LANDSCAPE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/landscape.bin"));

pub const fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

pub fn contains(r: Rect, (x, y): (i32, i32)) -> bool {
    x >= r.x
        && x < r.x.saturating_add_unsigned(r.width)
        && y >= r.y
        && y < r.y.saturating_add_unsigned(r.height)
}

pub fn inset(r: Rect, by: i32) -> Rect {
    rect(
        r.x + by,
        r.y + by,
        r.width.saturating_add_signed(-2 * by),
        r.height.saturating_add_signed(-2 * by),
    )
}

pub fn mix(a: u32, b: u32, alpha: u32) -> u32 {
    let inv = 256 - alpha;
    let rb = ((a & 0xff00ff) * inv + (b & 0xff00ff) * alpha) & 0xff00ff00;
    let g = ((a & 0xff00) * inv + (b & 0xff00) * alpha) & 0xff0000;
    (rb | g) >> 8
}

#[derive(Clone, Copy)]
pub struct Face(&'static [u8]);
pub const BODY: Face = Face(include_bytes!("../../../assets/fonts/body.glyphs"));
pub const LABEL: Face = Face(include_bytes!("../../../assets/fonts/label.glyphs"));
pub const CAPTION: Face = Face(include_bytes!("../../../assets/fonts/caption.glyphs"));
pub const NUMBER: Face = Face(include_bytes!("../../../assets/fonts/number.glyphs"));
pub const MONO: Face = Face(include_bytes!("../../../assets/fonts/mono.glyphs"));

impl Face {
    fn glyph(self, byte: u8) -> &'static [u8] {
        let code = if (32..=126).contains(&byte) {
            byte
        } else {
            b'?'
        };
        let index = (code - 32) as usize * 8;
        &self.0[index..index + 8]
    }
    /// Keep both the application name and the distinguishing end of a filename.
    pub fn fit(self, text: &str, available: i32) -> alloc::borrow::Cow<'_, str> {
        if self.width(text) <= available {
            return alloc::borrow::Cow::Borrowed(text);
        }
        let mut remaining = available - self.width("...");
        let mut end = text.len();
        for (index, _) in text.char_indices().rev().take(3) {
            let width = self.width(&text[index..end]);
            if width > remaining / 2 {
                break;
            }
            remaining -= width;
            end = index;
        }
        let mut start = 0;
        for ch in text[..end].chars() {
            let next = start + ch.len_utf8();
            remaining -= self.width(&text[start..next]);
            if remaining < 0 {
                break;
            }
            start = next;
        }
        alloc::borrow::Cow::Owned(alloc::format!("{}...{}", &text[..start], &text[end..]))
    }

    pub fn width(self, text: &str) -> i32 {
        text.chars()
            .map(|ch| {
                if ch.is_ascii() {
                    self.glyph(ch as u8)[6] as i32
                } else {
                    gui::WIDE_ADVANCE as i32
                }
            })
            .sum()
    }
}

pub struct Canvas<'a> {
    stride: usize,
    pixels: &'a mut [u32],
    pub clip: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u32], damage: Rect) -> Self {
        Self {
            pixels,
            stride: gui::LOGICAL_WIDTH as usize,
            clip: damage,
        }
    }

    pub fn surface(pixels: &'a mut [u32], width: usize, height: usize) -> Self {
        Self {
            pixels: &mut pixels[..width * height],
            stride: width,
            clip: rect(0, 0, width as u32, height as u32),
        }
    }

    /// Scale a single alpha mask so measurement, selection and hit testing use
    /// the same advances for both ASCII and Unifont glyphs.
    pub fn large_text(&mut self, font: &mut FontCache, mut x: i32, y: i32, text: &str, color: u32) {
        for ch in text.chars() {
            if x >= self.clip.x + self.clip.width as i32 {
                break;
            }
            let mut mask = [0u32; 24 * 24];
            let mut glyph = Canvas::surface(&mut mask, 24, 24);
            let width = glyph.character(font, BODY, 0, 0, ch, 0xffffff);
            let advance = (width * 3 + 1) / 2;
            for row in 0..30 {
                for col in 0..advance {
                    let alpha = mask[(row * 2 / 3 * 24 + col * 2 / 3) as usize] & 255;
                    if alpha != 0 {
                        self.pixel(x + col, y + row, color, alpha);
                    }
                }
            }
            x += advance;
        }
    }

    pub fn clipped(&mut self, bounds: Rect, draw: impl FnOnce(&mut Self)) {
        let saved = self.clip;
        if let Some(clip) = intersect_rect(saved, bounds) {
            self.clip = clip;
            draw(self);
            self.clip = saved;
        }
    }

    /// Preserve the already-composited border and background outside the two
    /// lower corners, including when only a narrow strip is being repainted.
    pub fn client(&mut self, area: Rect, rounded: bool, draw: impl FnOnce(&mut Self)) {
        const R: i32 = 10;
        let Some(visible) = intersect_rect(self.clip, area) else {
            return;
        };
        let bottom = area.y + area.height as i32;
        let right = area.x + area.width as i32;
        if !rounded
            || visible.y + visible.height as i32 <= bottom - R
            || visible.x >= area.x + R && visible.x + visible.width as i32 <= right - R
        {
            self.clipped(area, draw);
            return;
        }
        let mut saved = [0u32; (2 * R * R) as usize];
        let stride = self.stride;
        let corners = |pixels: &mut [u32], saved: &mut [u32], restore: bool| {
            for dy in 0..R {
                let y = bottom - 1 - dy;
                for dx in 0..R {
                    let a = 2 * (R - dx) - 1;
                    let b = 2 * (R - dy) - 1;
                    let inside = ((2 * R + 1).pow(2) - a * a - b * b).clamp(0, 8 * R);
                    if inside == 8 * R {
                        continue;
                    }
                    for (side, x) in [area.x + dx, right - 1 - dx].into_iter().enumerate() {
                        if !contains(visible, (x, y)) {
                            continue;
                        }
                        let slot = 2 * (dy * R + dx) as usize + side;
                        let pixel = &mut pixels[y as usize * stride + x as usize];
                        if restore {
                            *pixel = mix(saved[slot], *pixel, (inside * 256 / (8 * R)) as u32);
                        } else {
                            saved[slot] = *pixel;
                        }
                    }
                }
            }
        };
        corners(self.pixels, &mut saved, false);
        self.clipped(area, draw);
        corners(self.pixels, &mut saved, true);
    }

    pub fn wallpaper(&mut self) {
        let word = |at: usize| u32::from_le_bytes(LANDSCAPE[at..at + 4].try_into().unwrap());
        let clip = self.clip;
        let left = clip.x as usize;
        let right = left + clip.width as usize;
        for y in clip.y as usize..clip.y as usize + clip.height as usize {
            let row = &mut self.pixels[y * gui::LOGICAL_WIDTH as usize..][..self.stride];
            let mut x = 0;
            for i in (word(4 * y) as usize..word(4 * y + 4) as usize).step_by(4) {
                let run = word(i);
                let end = x + (run >> 24) as usize + 1;
                if end > left {
                    row[x.max(left)..end.min(right)].fill(run & 0xffffff);
                }
                if end >= right {
                    break;
                }
                x = end;
            }
        }
    }

    pub fn pixel(&mut self, x: i32, y: i32, color: u32, opacity: u32) {
        if contains(self.clip, (x, y)) {
            let p = &mut self.pixels[y as usize * self.stride + x as usize];
            *p = if opacity >= 255 {
                color
            } else {
                mix(*p, color, opacity)
            };
        }
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        self.round_alpha(r, 0, color, 255);
    }

    pub fn round(&mut self, r: Rect, radius: i32, color: u32) {
        self.round_alpha(r, radius, color, 255);
    }

    pub fn round_alpha(&mut self, r: Rect, radius: i32, color: u32, opacity: u32) {
        let Some(visible) = intersect_rect(self.clip, r) else {
            return;
        };
        let radius = radius.clamp(0, (r.width.min(r.height) / 2) as i32);
        let right = r.x + r.width as i32;
        let bottom = r.y + r.height as i32;
        let end = visible.x + visible.width as i32;
        for y in visible.y..visible.y + visible.height as i32 {
            let dy = radius - (y - r.y).min(bottom - 1 - y);
            let cut = if dy > 0 { radius } else { 0 };
            if cut > 0 {
                // The pixel centres are measured in half pixels. Only the
                // two corner spans need a coverage test.
                let dy = 2 * dy - 1;
                for dx in 0..cut {
                    let d = 2 * (radius - dx) - 1;
                    let coverage = ((2 * radius + 1).pow(2) - d * d - dy * dy).clamp(0, 8 * radius);
                    let alpha = opacity * coverage as u32 / (8 * radius as u32);
                    if alpha != 0 {
                        self.pixel(r.x + dx, y, color, alpha);
                        self.pixel(right - 1 - dx, y, color, alpha);
                    }
                }
            }
            let x1 = visible.x.max(r.x + cut);
            let x2 = end.min(right - cut);
            if x1 >= x2 {
                continue;
            }
            let row = y as usize * self.stride;
            let line = &mut self.pixels[row + x1 as usize..row + x2 as usize];
            if opacity >= 255 {
                line.fill(color);
            } else {
                for p in line {
                    *p = mix(*p, color, opacity);
                }
            }
        }
    }

    pub fn gradient(&mut self, r: Rect, radius: i32, top: u32, bottom: u32) {
        let Some(v) = intersect_rect(self.clip, r) else {
            return;
        };
        let original = self.clip;
        for y in v.y..v.y + v.height as i32 {
            self.clip = rect(v.x, y, v.width, 1);
            self.round(
                r,
                radius,
                mix(top, bottom, (y - r.y) as u32 * 256 / (r.height - 1).max(1)),
            );
        }
        self.clip = original;
    }

    pub fn stroke(&mut self, r: Rect, color: u32, width: u32) {
        let t = width.min(r.width).min(r.height);
        self.fill(Rect { height: t, ..r }, color);
        self.fill(
            Rect {
                y: r.y + (r.height - t) as i32,
                height: t,
                ..r
            },
            color,
        );
        self.fill(Rect { width: t, ..r }, color);
        self.fill(
            Rect {
                x: r.x + (r.width - t) as i32,
                width: t,
                ..r
            },
            color,
        );
    }

    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), color: u32, width: i32) {
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let steps = dx.abs().max(dy.abs()).max(1);
        let steep = dy.abs() > dx.abs();
        for i in 0..=steps {
            let x = a.0 * 256 + dx * i * 256 / steps;
            let y = a.1 * 256 + dy * i * 256 / steps;
            let fraction = if steep { x & 255 } else { y & 255 };
            for k in 0..=width {
                let d = k - width / 2;
                let alpha = if k == 0 {
                    255 - fraction
                } else if k == width {
                    fraction
                } else {
                    255
                };
                if alpha != 0 {
                    self.pixel(
                        (x >> 8) + if steep { d } else { 0 },
                        (y >> 8) + if steep { 0 } else { d },
                        color,
                        alpha as u32,
                    );
                }
            }
        }
    }

    pub fn text(&mut self, face: Face, mut x: i32, y: i32, text: &str, color: u32) {
        if y >= self.clip.y + self.clip.height as i32 || y + 26 <= self.clip.y {
            return;
        }
        for byte in text.bytes() {
            if x >= self.clip.x + self.clip.width as i32 {
                break;
            }
            x += self.letter(face, x, y, byte, color);
        }
    }

    pub fn centered(&mut self, face: Face, x: i32, y: i32, text: &str, color: u32) {
        self.text(face, x - face.width(text) / 2, y, text, color);
    }

    fn letter(&mut self, face: Face, x: i32, y: i32, code: u8, color: u32) -> i32 {
        let glyph = face.glyph(code);
        let start = 95 * 8 + u16::from_le_bytes([glyph[0], glyph[1]]) as usize;
        let x = x + glyph[2] as i8 as i32;
        let y = y + glyph[3] as i8 as i32;
        let width = glyph[4] as usize;
        let height = glyph[5] as usize;
        if let Some(area) = intersect_rect(self.clip, rect(x, y, width as u32, height as u32)) {
            for py in area.y..area.y + area.height as i32 {
                let mut i = (py - y) as usize * width + (area.x - x) as usize;
                for px in area.x..area.x + area.width as i32 {
                    let byte = face.0[start + i / 2];
                    let alpha = if i % 2 == 0 { byte >> 4 } else { byte & 15 };
                    if alpha > 0 {
                        self.pixel(px, py, color, alpha as u32 * 17);
                    }
                    i += 1;
                }
            }
        }
        glyph[6] as i32
    }

    pub fn character(
        &mut self,
        font: &mut FontCache,
        face: Face,
        x: i32,
        y: i32,
        ch: char,
        color: u32,
    ) -> i32 {
        if ch.is_ascii() {
            return self.letter(face, x, y, ch as u8, color);
        }
        if intersect_rect(self.clip, rect(x, y, 18, 18)).is_some() {
            if let Some(glyph) = font.glyph(ch as u32) {
                let width = glyph.width as usize;
                let start = x + (18 - width as i32) / 2;
                for row in 0..16 {
                    for col in 0..width {
                        if glyph.bitmap[(row * width + col) / 8] & (128 >> (col % 8)) != 0 {
                            self.pixel(start + col as i32, y + 1 + row as i32, color, 255);
                        }
                    }
                }
            } else {
                self.stroke(rect(x + 3, y + 2, 12, 14), color, 1);
            }
        }
        gui::WIDE_ADVANCE as i32
    }

    pub fn unicode(
        &mut self,
        font: &mut FontCache,
        face: Face,
        mut x: i32,
        y: i32,
        text: &str,
        color: u32,
    ) {
        if y >= self.clip.y + self.clip.height as i32 || y + 20 <= self.clip.y {
            return;
        }
        for ch in text.chars() {
            if x >= self.clip.x + self.clip.width as i32 {
                break;
            }
            x += self.character(font, face, x, y, ch, color);
        }
    }
}

impl Canvas<'_> {
    /// Portrait crop of the same RLE panorama used on the desktop.
    pub fn mobile_wallpaper(&mut self) {
        let word = |at| u32::from_le_bytes(LANDSCAPE[at..at + 4].try_into().unwrap());
        let width = self.stride;
        let height = self.clip.height as usize;
        let left = (1024 - width) / 2;
        let right = left + width;
        for y in 0..height {
            let offset = y * width;
            let row = &mut self.pixels[offset..offset + width];
            let source = if width > height {
                150 + y
            } else {
                y * 768 / height
            };
            let mut x = 0;
            for i in (word(4 * source) as usize..word(4 * source + 4) as usize).step_by(4) {
                let run = word(i);
                let end = x + (run >> 24) as usize + 1;
                if end > left {
                    row[x.max(left) - left..end.min(right) - left].fill(run & 0xffffff);
                }
                if end >= right {
                    break;
                }
                x = end;
            }
        }
    }
}
