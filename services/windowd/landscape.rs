//! The desktop panorama is drawn once on the build host. Independent scan
//! lines allow the compositor to restore a small exposed strip without an
//! image decoder, floating point operations or another framebuffer in EL0.
const W: usize = 1024;
const H: usize = 768;
const WATER: usize = 451;

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0., 1.);
    let channel = |n: u32| {
        let x = ((a >> n) & 255) as f32;
        let y = ((b >> n) & 255) as f32;
        (x + (y - x) * t + 0.5) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn ramp(y: usize, colors: &[(usize, u32)]) -> u32 {
    for pair in colors.windows(2) {
        let [(a, lo), (b, hi)] = pair else {
            unreachable!()
        };
        if y < *b {
            return mix(*lo, *hi, (y - a) as f32 / (b - a) as f32);
        }
    }
    colors.last().unwrap().1
}

fn hash(x: i32, y: i32) -> u32 {
    let mut v = (x as u32).wrapping_mul(0x85ebca6b) ^ (y as u32).wrapping_mul(0xc2b2ae35);
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb352d);
    v ^ (v >> 15)
}

fn noise(x: i32, seed: i32, scale: i32) -> f32 {
    let i = x.div_euclid(scale);
    let f = x.rem_euclid(scale) as f32 / scale as f32;
    let sample = |n| (hash(n, seed) % 1024) as f32 / 512. - 1.;
    sample(i) * (1. - f) + sample(i + 1) * f
}

fn ridge(x: i32, seed: i32, knots: &[i32]) -> i32 {
    let p = x as f32 / W as f32 * (knots.len() - 1) as f32;
    let i = p as usize;
    let base = knots[i] as f32 + (knots[i + 1] - knots[i]) as f32 * p.fract();
    (base
        + 13. * noise(x, seed, 42)
        + 5. * noise(x, seed, 13)
        + 2.4 * noise(x, seed, 5)
        + noise(x, seed, 2)) as i32
}

fn pine(pixels: &mut [u32], x: i32, base: i32, height: i32, color: u32) {
    let mut breadth = 0;
    for dy in 0..height {
        let y = base - height + dy;
        if !(0..H as i32).contains(&y) {
            continue;
        }
        let radius = dy * 17 / 100;
        if dy % (height / 13).max(3) == 0 {
            breadth = radius / 2;
        }
        breadth = (breadth + 1).min(radius);
        let left = breadth + (hash(x + 11, y) % (1 + radius as u32 / 3)) as i32;
        let right = breadth + (hash(x, y) % (1 + radius as u32 / 3)) as i32;
        let row = &mut pixels[y as usize * W..][..W];
        let start = (x - left).max(0) as usize;
        let end = (x + right + 1).min(W as i32) as usize;
        row[start..end].fill(color);
    }
}

fn panorama() -> Vec<u32> {
    let mut pixels = vec![0; W * H];
    let sky = [
        (0, 0x4b72bc),
        (80, 0x899cdd),
        (168, 0xeab4cd),
        (240, 0xffc5a4),
        (315, 0xffdfb7),
        (WATER, 0xd7b0c7),
    ];
    let (sun_x, sun_y) = (807., 159.);
    for y in 0..WATER {
        let tint = ramp(y, &sky);
        for x in 0..W {
            let dy = y as f32 - sun_y;
            let dx = x as f32 - sun_x;
            let distance = (dx * dx + dy * dy).sqrt();
            let glow = (1. - distance / 275.).max(0.);
            let mut color = mix(tint, 0xffe1ae, 0.82 * glow * glow);
            color = mix(color, 0xfff4c9, (1. - distance / 80.).max(0.) * 0.48);
            color = mix(color, 0xfff7d7, 38.5 - distance);
            if (32..110).contains(&y) && hash(x as i32, y as i32) % 3109 == 2 {
                color = mix(color, 0xfff9e8, 0.62);
            }
            pixels[y * W + x] = color;
        }
    }
    // Thin, sunlit cloud banks. Their silhouettes are linked across rows.
    for (left, y, length, height, seed) in [
        (3, 119, 361, 21, 30),
        (530, 111, 176, 11, 41),
        (874, 131, 215, 13, 53),
        (650, 193, 214, 8, 32),
        (8, 196, 541, 15, 8),
        (823, 219, 280, 18, 5),
        (404, 238, 313, 11, 7),
        (122, 168, 260, 6, 15),
    ] {
        for dx in 0..length {
            let x = left + dx;
            if x >= W {
                break;
            }
            let t = dx as f32 / length as f32;
            let fade = (4. * t * (1. - t)).powf(1.4);
            let crest = (fade
                * height as f32
                * (0.8
                    + 0.45 * noise(dx as i32, seed, 35)
                    + 0.25 * noise(dx as i32, seed, 11)
                    + 0.08 * noise(dx as i32, seed, 4))) as usize;
            for i in 0..crest {
                let p = &mut pixels[(y - i) * W + x];
                *p = mix(*p, 0xffedd6, fade * (0.42 - 0.15 * i as f32 / crest as f32));
            }
        }
    }
    for (seed, knots, top, haze) in [
        (
            9,
            [
                188, 209, 258, 219, 242, 263, 203, 234, 277, 238, 306, 272, 303, 286, 264, 210, 190,
            ],
            0xc589a5,
            0xffc8aa,
        ),
        (
            37,
            [
                228, 243, 282, 224, 261, 301, 267, 272, 323, 296, 254, 318, 348, 311, 284, 268, 227,
            ],
            0x886fa1,
            0xe3a5b4,
        ),
        (
            45,
            [
                256, 297, 266, 305, 343, 324, 358, 308, 345, 331, 321, 371, 353, 345, 339, 286, 272,
            ],
            0x545998,
            0xb28eba,
        ),
        (
            55,
            [
                304, 346, 358, 371, 348, 365, 380, 397, 379, 355, 381, 414, 395, 382, 355, 338, 307,
            ],
            0x304e84,
            0x837fba,
        ),
        (
            71,
            [
                335, 367, 421, 416, 396, 405, 418, 398, 406, 423, 437, 443, 433, 405, 398, 382, 349,
            ],
            0x1b3a69,
            0x536e9b,
        ),
    ] {
        for x in 0..W {
            let row = ridge(x as i32, seed, &knots).min(WATER as i32 - 1);
            for y in row as usize..WATER {
                let fog = (y as f32 - row as f32) / (WATER as f32 - row as f32 + 25.);
                pixels[y * W + x] = mix(top, haze, fog * 0.95);
            }
            if seed == 71 && hash(x as i32, seed) % 3 == 0 {
                pine(
                    &mut pixels,
                    x as i32,
                    row + 3,
                    4 + (hash(seed, x as i32) % 16) as i32,
                    top,
                );
            }
        }
    }
    let lake = [
        (WATER, 0xf6b8aa),
        (482, 0xbd96bb),
        (548, 0x717fb2),
        (636, 0x395a92),
        (H, 0x132b56),
    ];
    for y in WATER..H {
        let deep = (y - WATER) as f32 / (H - WATER) as f32;
        let water = ramp(y, &lake);
        let stride = 7 + (hash(y as i32, 1) % 49) as usize;
        for x in 0..W {
            let ripple = hash(((x + (y * 7) % stride) / stride) as i32, y as i32);
            let dx = (x as f32 - sun_x + ((ripple % 82) as f32 - 41.) * (0.5 + deep)).abs();
            let glow = (1. - dx / (80. + deep * 160.)).max(0.);
            let color = mix(water, 0xffc8aa, glow * (1. - deep) * 0.69);
            let wave = if ripple % 19 < 2 { 0.11 } else { 0. };
            pixels[y * W + x] = mix(
                color,
                0xfff1ce,
                if ripple % 6 == 0 {
                    glow * glow * 0.85 + wave
                } else {
                    wave
                },
            );
        }
    }
    // Two wooded headlands and their still-water reflections.
    for (seed, shore, color, width, steep) in
        [(1, 486, 0x213f6b, 240, 0.21), (2, 530, 0x172f58, 164, 0.39)]
    {
        for x in 0..W {
            let distance = if seed == 1 { x } else { W - 1 - x };
            if distance > width {
                continue;
            }
            let height =
                ((width - distance) as f32 * steep + 5. * noise(x as i32, 60, 33)).max(1.) as usize;
            let top = shore - height;
            for y in top..shore {
                pixels[y * W + x] = color;
            }
            if x % 4 == 0 {
                pine(
                    &mut pixels,
                    x as i32,
                    top as i32 + 3,
                    8 + (hash(x as i32, 3) % 18) as i32,
                    color,
                );
            }
            for y in 0..height {
                let amount = (1. - y as f32 / height as f32) * 0.55;
                let p = &mut pixels[(shore + y) * W + x];
                *p = mix(*p, color, amount);
            }
        }
    }
    for (seed, shade, spread, floor) in [(6, 0x142b50, 388, 550), (3, 0x0b1e3c, 310, 617)] {
        for x in 0..W {
            let edge = x.min(W - x - 1);
            let base =
                floor + (edge * 222 / spread) as i32 + (noise(x as i32, seed, 47) * 13.) as i32;
            if base < H as i32 {
                for y in base as usize..H {
                    pixels[y * W + x] = shade;
                }
                if hash(x as i32, seed) % 11 < 2 {
                    let tall = ((spread - edge.min(spread)) * 112 / spread) as u32;
                    pine(
                        &mut pixels,
                        x as i32,
                        base + 8,
                        19 + (hash(x as i32, seed + 5) % (tall + 12)) as i32,
                        shade,
                    );
                }
            }
        }
    }
    for (x, y, size) in [
        (678, 154, 8),
        (703, 142, 6),
        (725, 147, 4),
        (689, 170, 5),
        (649, 161, 4),
    ] {
        for i in -size..=size {
            let dy = ((i as f32 / size as f32).abs() * 2.4).round() as i32;
            let pos = ((y - dy) * W as i32 + x + i) as usize;
            pixels[pos] = 0x574e78;
            if i.abs() < size / 2 {
                pixels[pos + W] = 0x544b73;
            }
        }
    }
    pixels
}

pub fn encode() -> Vec<u8> {
    let pixels = panorama();
    let mut data = vec![0; (H + 1) * 4];
    for (y, row) in pixels.chunks_exact(W).enumerate() {
        let offset = data.len() as u32;
        data[y * 4..y * 4 + 4].copy_from_slice(&offset.to_le_bytes());
        let mut x = 0;
        while x < W {
            let color = row[x];
            let mut length = 1;
            // Compare to the first sample of this run to bound the RGB error
            // per channel, even along a very long, shallow gradient.
            while length < 256 && x + length < W {
                let next = row[x + length];
                if [0, 8, 16]
                    .into_iter()
                    .any(|n| ((color >> n) & 255u32).abs_diff((next >> n) & 255) > 2)
                {
                    break;
                }
                length += 1;
            }
            data.extend_from_slice(&(color | ((length as u32 - 1) << 24)).to_le_bytes());
            x += length;
        }
    }
    let end = data.len() as u32;
    data[H * 4..]
        .get_mut(..4)
        .unwrap()
        .copy_from_slice(&end.to_le_bytes());
    data
}
