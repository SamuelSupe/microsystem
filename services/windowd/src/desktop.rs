use super::{
    DynamicClient, FontCache, TerminalView, composition, files::Files, monitor::Monitor, paint::*,
    window_paint_bounds,
};
use alloc::{format, string::String};
use microsystem_abi::{
    gui::{self, Application, Rect},
    identity,
};
use microsystem_gui::{
    DESKTOP_ICONS, Desktop, TITLE_BAR_HEIGHT, Window, WindowState,
    damage::{DirtyRegions, intersect_rect},
};

pub const MENU: Rect = rect(0, 0, gui::WIDTH, gui::MENU_HEIGHT);
pub const DOCK: Rect = rect(318, 648, 388, 120);
const INK: u32 = 0x1c304d;
const WHITE: u32 = 0xffffff;
const DARK: u32 = 0x111c32;
const DESKTOP_BG: u32 = 0x101e38;

pub fn content(window: Rect) -> Rect {
    rect(
        window.x + 2,
        window.y + TITLE_BAR_HEIGHT,
        window.width - 4,
        window.height - gui::TITLE_HEIGHT - 2,
    )
}

fn visible(window: &Window) -> bool {
    matches!(window.state, WindowState::Normal | WindowState::Maximized)
}

pub struct Workspace {
    pub files: Files,
    monitor: Monitor,
    next_sample: u64,
    account: Option<(u32, u32, String)>,
    clock: String,
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            files: Files::new(),
            monitor: Monitor::default(),
            next_sample: 0,
            account: None,
            clock: String::new(),
        }
    }

    pub fn hover(&self, desktop: &Desktop, p: (i32, i32)) -> Option<Rect> {
        if let Some((_, button)) = task_at(desktop, p) {
            return Some(button);
        }
        for icon in DESKTOP_ICONS {
            if contains(icon.rect, p) {
                return Some(rect(icon.rect.x - 16, 651, 96, 113));
            }
        }
        let w = desktop.window(desktop.hit_test(p.0, p.1)?)?;
        let controls = rect(w.rect.x + 7, w.rect.y + 4, 57, 24);
        if contains(controls, p) {
            return Some(controls);
        }
        if w.client == 2 {
            self.files.hover(content(w.rect), p)
        } else {
            None
        }
    }

    pub fn update(&mut self, desktop: &Desktop, dirty: &mut DirtyRegions) {
        let now = microsystem_user_rt::clock_now().unwrap_or(self.next_sample);
        let sample = now >= self.next_sample;
        if sample {
            self.next_sample = now.saturating_add(1_000_000_000);
            let time = microsystem_user_rt::clock_realtime()
                .map(|t| format!("{:02}:{:02} UTC", t / 3600 % 24, t / 60 % 60))
                .unwrap_or_else(|_| String::from("--:-- UTC"));
            if time != self.clock {
                self.clock = time;
                dirty.push(MENU);
            }
            // Use the same identity publication that MFS consults for this
            // client. Never carry a preview into a different desktop session.
            if let Ok(snapshot) =
                unsafe { microsystem_identity::read_shared(identity::SNAPSHOT_VA) }
            {
                let account = snapshot
                    .uid(snapshot.desktop_uid)
                    .filter(|u| u.enabled())
                    .map(|u| (u.uid, u.epoch, String::from(u.name())));
                if self.account != account {
                    self.account = account;
                    self.files = Files::new();
                    dirty.push(MENU);
                    if let Some(window) = desktop.window_for_client(2).filter(|w| visible(w)) {
                        dirty.push(content(window.rect));
                    }
                }
            }
            if let Some(window) = desktop.window_for_client(3).filter(|w| visible(w))
                && let Some(damage) = self.monitor.update(
                    microsystem_user_rt::clock_now().unwrap_or(now),
                    content(window.rect),
                )
            {
                dirty.push(damage);
            }
        }
        if let Some(window) = desktop.window_for_client(2).filter(|w| visible(w))
            && self
                .files
                .populate(content(window.rect), sample && self.account.is_some())
        {
            dirty.push(content(window.rect));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        desktop: &Desktop,
        terminal: &TerminalView,
        clients: &[DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
        lists: &[u8],
        font: &mut FontCache,
        pixels: &mut [u32],
        damage: Rect,
        pointer: (i32, i32),
        input: &composition::Composition,
    ) {
        let mut c = Canvas::new(pixels, damage);
        // If an opaque window covers the damage, every layer below it is
        // invisible. The inset leaves the translucent corner pixels out.
        let first = desktop
            .z_order()
            .enumerate()
            .filter(|(_, w)| visible(w))
            .filter_map(|(i, w)| {
                let r = w.rect;
                let fill = Rect {
                    x: r.x + 12,
                    width: r.width - 24,
                    ..r
                };
                let band = Rect {
                    y: r.y + 12,
                    height: r.height - 24,
                    ..r
                };
                (intersect_rect(fill, damage) == Some(damage)
                    || intersect_rect(band, damage) == Some(damage))
                .then_some(i)
            })
            .last();
        if first.is_none() {
            c.wallpaper();
        }
        for window in desktop
            .z_order()
            .skip(first.unwrap_or(0))
            .filter(|w| visible(w))
        {
            if intersect_rect(damage, window_paint_bounds(window.rect)).is_none() {
                continue;
            }
            let active = desktop.focused() == Some(window.id);
            let w = window.rect;
            chrome(&mut c, window, font, active, pointer);
            let r = content(w);
            c.client(r, window.state == WindowState::Normal, |c| {
                match window.client {
                    1 => super::terminal_view::draw(c, r, terminal, font, active),
                    2 => self.files.draw(c, r, font, pointer),
                    3 => self.monitor.draw(c, r),
                    n if n >= 4 => {
                        let index = n as usize - 4;
                        if let Some(client) = clients.get(index).filter(|client| client.active)
                            && let Ok(slot) = client.layer(window.id as u64)
                        {
                            let start =
                                (index * gui::MAX_CLIENT_WINDOWS + slot) * gui::COMMAND_BYTES;
                            let end = (start + client.layers[slot].display_bytes).min(lists.len());
                            super::display_list::draw(c, r, &lists[start..end], font);
                        }
                    }
                    _ => {}
                }
            });
            if window.state == WindowState::Normal {
                let (x, y) = (w.x + w.width as i32 - 6, w.y + w.height as i32 - 6);
                for i in [3, 7] {
                    c.line(
                        (x - i, y),
                        (x, y - i),
                        if window.client == 1 {
                            0x5d7492
                        } else {
                            0xadbed4
                        },
                        1,
                    );
                }
            }
        }
        if intersect_rect(MENU, damage).is_some() {
            self.menu(&mut c, desktop, pointer, font, input.enabled);
        }
        if intersect_rect(DOCK, damage).is_some() {
            dock(&mut c, desktop, clients, pointer);
        }
        if input.enabled && !input.text().is_empty() {
            draw_composition(&mut c, input, font);
        }
        draw_pointer(&mut c, pointer);
    }

    fn menu(
        &self,
        c: &mut Canvas,
        desktop: &Desktop,
        pointer: (i32, i32),
        font: &mut FontCache,
        ime: bool,
    ) {
        c.round_alpha(MENU, 0, DESKTOP_BG, 206);
        emblem(c, 15, 6, WHITE, 0x84d6ff);
        c.text(LABEL, 46, 5, "MicroSystem", WHITE);
        c.fill(rect(150, 7, 1, 16), 0x63799c);
        for (i, (window, title, b)) in task_buttons(desktop).enumerate() {
            let active = desktop.focused() == Some(window.id);
            if active || contains(b, pointer) {
                c.round_alpha(b, 6, WHITE, if active { 50 } else { 26 });
            }
            let color = if window.state == WindowState::Minimized {
                0xa7bad4
            } else {
                0xf4f8ff
            };
            let face = if active { LABEL } else { BODY };
            c.clipped(b, |c| {
                if b.width < 52 {
                    c.centered(
                        CAPTION,
                        b.x + b.width as i32 / 2,
                        b.y + 3,
                        &format!("{}", i + 1),
                        color,
                    );
                } else {
                    let available = b.width as i32 - 10;
                    let compact = face.width(title) > available;
                    let face = if compact { CAPTION } else { face };
                    let text = face.fit(title, available);
                    let x = b.x + ((b.width as i32 - face.width(&text)) / 2).max(5);
                    c.unicode(
                        font,
                        face,
                        x,
                        b.y + if compact { 3 } else { 1 },
                        &text,
                        color,
                    );
                }
            });
            if window.state == WindowState::Minimized {
                c.fill(rect(b.x + b.width as i32 / 2 - 6, 25, 12, 1), color);
            }
        }
        if let Some((_, _, name)) = &self.account {
            let left = (850 - CAPTION.width(name)).max(807);
            c.round(rect(left - 14, 8, 6, 6), 3, 0xdce9ff);
            c.round(rect(left - 16, 15, 10, 6), 3, 0xdce9ff);
            c.clipped(rect(left, 5, 851 - left as u32, 20), |c| {
                c.text(CAPTION, left, 7, name, 0xf1f6ff)
            });
        }
        c.round_alpha(rect(868, 6, 30, 18), 4, WHITE, 42);
        c.centered(CAPTION, 883, 7, if ime { "PY" } else { "EN" }, WHITE);
        c.fill(rect(914, 8, 1, 14), 0x657898);
        c.text(
            LABEL,
            1007 - LABEL.width(&self.clock),
            5,
            &self.clock,
            WHITE,
        );
    }
}

fn task_buttons(desktop: &Desktop) -> impl Iterator<Item = (&Window, &str, Rect)> {
    const SPACE: usize = 622;
    let count = desktop.tasks().count();
    let step = (SPACE / count.max(1)).min(100);
    let mut spare = SPACE - step * count;
    let mut left = 161;
    desktop.tasks().map(move |window| {
        let title = core::str::from_utf8(&window.title[..window.title_len as usize]).unwrap_or("");
        let title = title.split_once(" — ").map_or(title, |(app, _)| app);
        // Reserve a target for every task before giving long titles extra room.
        let natural = (LABEL.width(title) as usize + 19).min(210);
        let extra = natural.saturating_sub(step).min(spare);
        spare -= extra;
        let width = step + extra;
        let button = rect(left, 4, width as u32 - 3, 22);
        left += width as i32;
        (window, title, button)
    })
}

pub fn task_at(desktop: &Desktop, p: (i32, i32)) -> Option<(u32, Rect)> {
    if !contains(MENU, p) {
        return None;
    }
    task_buttons(desktop)
        .find(|(_, _, button)| contains(*button, p))
        .map(|(window, _, button)| (window.id, button))
}

pub fn emblem(c: &mut Canvas, x: i32, y: i32, bright: u32, shade: u32) {
    for (dx, dy, h, col) in [
        (0, 6, 10, shade),
        (5, 1, 15, bright),
        (10, 7, 9, shade),
        (15, 1, 15, bright),
        (20, 6, 10, shade),
    ] {
        c.round(rect(x + dx, y + dy, 4, h), 2, col);
    }
}

fn shadow(c: &mut Canvas, r: Rect, strength: u32) {
    let bounds = super::window_paint_bounds(r);
    let inside = inset(r, 9);
    let margins = [
        rect(
            bounds.x,
            bounds.y,
            bounds.width,
            (inside.y - bounds.y) as u32,
        ),
        rect(bounds.x, inside.y + inside.height as i32, bounds.width, 26),
        rect(bounds.x, inside.y, 23, inside.height),
        rect(inside.x + inside.width as i32, inside.y, 23, inside.height),
    ];
    for margin in margins {
        c.clipped(margin, |c| {
            for (size, offset, opacity) in [
                (12, 5, 5),
                (9, 5, 8),
                (6, 4, 13),
                (4, 3, 16),
                (2, 2, 24),
                (1, 1, 26),
            ] {
                c.round_alpha(
                    inset(
                        Rect {
                            y: r.y + offset,
                            ..r
                        },
                        -size,
                    ),
                    13 + size,
                    0x09162f,
                    opacity * strength / 100,
                );
            }
        });
    }
}

fn chrome(
    c: &mut Canvas,
    window: &Window,
    font: &mut FontCache,
    active: bool,
    pointer: (i32, i32),
) {
    let w = window.rect;
    let terminal = window.client == 1;
    let maximized = window.state == WindowState::Maximized;
    let radius = if maximized { 0 } else { 12 };
    if !maximized {
        shadow(c, w, if active { 110 } else { 70 });
    }
    let border = if terminal {
        0x435774
    } else if active {
        0xb5cff6
    } else {
        0xb6c2d6
    };
    c.round(w, radius, border);
    let inner = inset(w, 1);
    c.round(
        inner,
        (radius - 1).max(0),
        if terminal { DARK } else { WHITE },
    );
    let bar = rect(w.x + 1, w.y + 1, w.width - 2, gui::TITLE_HEIGHT - 1);
    let tint = if terminal {
        0x1a2a43
    } else if active {
        0xf9fbff
    } else {
        0xf3f6fb
    };
    c.clipped(bar, |c| c.round(inner, (radius - 1).max(0), tint));
    c.fill(
        rect(w.x + 1, w.y + TITLE_BAR_HEIGHT - 1, w.width - 2, 1),
        if terminal { 0x2c3d59 } else { 0xdce4ee },
    );
    if intersect_rect(c.clip, bar).is_none() {
        return;
    }
    let hover = contains(rect(w.x + 7, w.y + 4, 57, 24), pointer);
    for (n, color) in [0xff625d, 0xffbd42, 0x31c68c].into_iter().enumerate() {
        let x = w.x + 18 + n as i32 * 16;
        let y = w.y + TITLE_BAR_HEIGHT / 2;
        let color = if active || hover {
            color
        } else {
            mix(tint, color, 156)
        };
        c.round(rect(x - 6, y - 6, 12, 12), 6, color);
        if hover {
            let dark = 0x384450;
            match n {
                0 => {
                    c.line((x - 2, y - 2), (x + 2, y + 2), dark, 1);
                    c.line((x - 2, y + 2), (x + 2, y - 2), dark, 1);
                }
                1 => c.fill(rect(x - 3, y, 6, 1), dark),
                _ => {
                    c.fill(rect(x - 3, y, 6, 1), dark);
                    c.fill(rect(x, y - 3, 1, 6), dark);
                }
            }
        }
    }
    let text = core::str::from_utf8(&window.title[..window.title_len as usize]).unwrap_or("");
    let text = LABEL.fit(text, w.width as i32 - 80);
    let width = LABEL.width(&text);
    let left = w.x + ((w.width as i32 - width) / 2).max(68);
    let col = if terminal { 0xe8effd } else { INK };
    c.clipped(rect(w.x + 65, w.y, w.width - 75, gui::TITLE_HEIGHT), |c| {
        c.unicode(font, LABEL, left, w.y + 6, &text, col)
    });
}

fn dock(
    c: &mut Canvas,
    desktop: &Desktop,
    clients: &[DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    pointer: (i32, i32),
) {
    let outer = rect(334, 692, 356, 68);
    c.round_alpha(rect(330, 694, 364, 72), 24, 0x081c35, 72);
    c.round_alpha(outer, 21, WHITE, 160);
    c.round_alpha(inset(outer, 1), 20, 0xd4e4ff, 172);
    for icon in DESKTOP_ICONS {
        let app = icon.application;
        let x = icon.rect.x + 32;
        let hovered = contains(icon.rect, pointer);
        let y = if hovered { 696 } else { 700 };
        let running = desktop.tasks().find(|w| {
            if w.client < 4 {
                w.client == app as u8
            } else {
                clients[(w.client - 4) as usize].application == app as u16
            }
        });
        if let Some(window) = running {
            let active = desktop.focused() == Some(window.id);
            let width = if active { 14 } else { 5 };
            c.round(
                rect(x - width / 2, 751, width as u32, 4),
                2,
                if active { 0x205ed7 } else { 0x546580 },
            );
        }
        app_icon(c, x - 23, y, app);
        if hovered {
            let label = core::str::from_utf8(icon.label).unwrap_or("");
            let w = LABEL.width(label) + 26;
            c.round_alpha(rect(x - w / 2, 659, w as u32, 27), 8, 0x10223e, 240);
            c.centered(LABEL, x, 663, label, WHITE);
        }
    }
}

fn app_icon(c: &mut Canvas, x: i32, y: i32, app: Application) {
    let tile = rect(x, y, 46, 46);
    c.round_alpha(Rect { y: y + 2, ..tile }, 12, 0x1c355c, 75);
    let colors = match app {
        Application::Terminal => (0x334969, 0x0a1930),
        Application::Files => (0x66c7ff, 0x2576ed),
        Application::Monitor => (0x25bdaa, 0x087670),
        Application::Reader | Application::Review => (0x9580f7, 0x5843c9),
        Application::Editor | Application::Capture => (0xffad62, 0xe4604d),
    };
    c.gradient(tile, 12, colors.0, colors.1);
    match app {
        Application::Terminal => {
            c.line((x + 11, y + 14), (x + 20, y + 22), 0x78f4c6, 3);
            c.line((x + 20, y + 22), (x + 11, y + 30), 0x78f4c6, 3);
            c.round(rect(x + 23, y + 29, 13, 3), 1, WHITE);
        }
        Application::Files => {
            c.round(rect(x + 8, y + 11, 15, 10), 3, 0xe1f5ff);
            c.round(rect(x + 8, y + 14, 30, 21), 4, 0xc8eaff);
            c.fill(rect(x + 12, y + 16, 22, 6), 0x498ddd);
            c.gradient(rect(x + 8, y + 18, 30, 17), 4, WHITE, 0xd1ecff);
        }
        Application::Monitor => {
            c.round(rect(x + 7, y + 9, 32, 27), 6, 0x09394b);
            for i in 1..4 {
                c.fill(rect(x + 7 + i * 8, y + 12, 1, 21), 0x235562);
            }
            let points = [
                (10, 24),
                (15, 24),
                (19, 17),
                (24, 30),
                (29, 20),
                (32, 24),
                (36, 24),
            ];
            for p in points.windows(2) {
                c.line(
                    (x + p[0].0, y + p[0].1),
                    (x + p[1].0, y + p[1].1),
                    0x96ffcb,
                    2,
                );
            }
        }
        Application::Reader | Application::Review => {
            c.round(rect(x + 8, y + 9, 30, 29), 5, 0x4637ac);
            c.round(rect(x + 8, y + 10, 14, 24), 3, WHITE);
            c.round(rect(x + 24, y + 10, 14, 24), 3, 0xe5ddff);
            for y1 in [16, 20, 24] {
                c.fill(rect(x + 11, y + y1, 8, 1), 0x9683db);
                c.fill(rect(x + 27, y + y1, 8, 1), 0x9683db);
            }
        }
        Application::Editor | Application::Capture => {
            c.round(rect(x + 10, y + 8, 24, 31), 4, 0xfff5e7);
            for w in [14, 12, 9].into_iter().enumerate() {
                c.fill(rect(x + 15, y + 14 + w.0 as i32 * 5, w.1, 2), 0xefad7a);
            }
            c.line((x + 22, y + 33), (x + 37, y + 16), 0x473d65, 5);
            c.line((x + 24, y + 30), (x + 34, y + 18), 0x76678f, 2);
            c.line((x + 20, y + 35), (x + 22, y + 32), 0x473d65, 2);
        }
    }
}

fn draw_composition(c: &mut Canvas, input: &composition::Composition, font: &mut FontCache) {
    let max = super::COMPOSITION_RECT;
    if intersect_rect(c.clip, max).is_none() {
        return;
    }
    let choices = input.candidates();
    let widths = choices.map(|s| if s.is_empty() { 0 } else { 33 + LABEL.width(s) });
    let total: i32 = widths.iter().sum();
    let wrap = total + 24 > max.width as i32;
    let row_width = if wrap {
        widths[..4]
            .iter()
            .sum::<i32>()
            .max(widths[4..].iter().sum())
    } else {
        total
    };
    let width = (row_width + 24)
        .max(100 + BODY.width(input.text()))
        .max(230);
    let height = if wrap { 95 } else { 65 };
    let bounds = rect(
        max.x,
        max.y + max.height as i32 - height,
        (width as u32).min(max.width),
        height as u32,
    );
    c.round(bounds, 12, 0xbccee8);
    c.round(inset(bounds, 1), 11, 0xfafdff);
    c.text(LABEL, bounds.x + 16, bounds.y + 6, "Pinyin", 0x245ec4);
    c.text(BODY, bounds.x + 78, bounds.y + 6, input.text(), INK);
    let mut x = bounds.x + 12;
    let mut y = bounds.y + 29;
    for (i, choice) in choices
        .iter()
        .enumerate()
        .take_while(|(_, s)| !s.is_empty())
    {
        if wrap && i == 4 {
            x = bounds.x + 12;
            y += 30;
        }
        if i == input.selected() {
            c.round(rect(x, y, (widths[i] - 5) as u32, 26), 6, 0xdceaff);
        }
        c.text(CAPTION, x + 5, y + 5, &format!("{}", i + 1), 0x476389);
        c.unicode(font, LABEL, x + 19, y + 3, choice, INK);
        x += widths[i];
    }
}

fn draw_pointer(c: &mut Canvas, (x, y): (i32, i32)) {
    const SHAPE: [&[u8]; 20] = [
        b"W",
        b"WW",
        b"WBW",
        b"WBBW",
        b"WBBBW",
        b"WBBBBW",
        b"WBBBBBW",
        b"WBBBBBBW",
        b"WBBBBBBBW",
        b"WBBBBBBBBW",
        b"WBBBBBBBBBW",
        b"WBBBBBBBBBBW",
        b"WBBBBBBBBBBBW",
        b"WBBBBBBBWWWWWW",
        b"WBBBWWBBW",
        b"WBBWW WBBW",
        b"WBW   WBBW",
        b"WW     WBBW",
        b"       WBBW",
        b"        WW",
    ];
    for (dy, row) in SHAPE.iter().enumerate() {
        for (dx, px) in row.iter().enumerate() {
            if *px != b' ' {
                c.pixel(
                    x + dx as i32,
                    y + dy as i32,
                    if *px == b'W' { WHITE } else { 0x111b2a },
                    255,
                );
            }
        }
    }
}
