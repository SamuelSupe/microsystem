use super::*;
#[path = "app_view.rs"]
mod app_view;
#[path = "power_view.rs"]
mod power_view;
use alloc::format;
use paint::{BODY, CAPTION, Canvas, Face, LABEL, NUMBER, rect};
const INK: u32 = 0x17283a;
const SUB: u32 = 0x50677b;
const BG: u32 = 0xf0f4f8;
const WHITE: u32 = 0xffffff;
const TEAL: u32 = 0x086863;
const LIGHT: u32 = 0xd9f5ec;

use microui::{Command, Field};

struct View<'a> {
    c: Canvas<'a>,
    font: &'a mut FontCache,
    large: bool,
}

impl View<'_> {
    fn label(&mut self, x: i32, y: i32, text: &str, color: u32) {
        if self.large {
            self.c.large_text(self.font, x, y - 14, text, color);
        } else {
            self.c.unicode(self.font, BODY, x, y - 9, text, color);
        }
    }
    fn center(&mut self, x: i32, y: i32, text: &str, color: u32) {
        let width = if self.large {
            text.chars()
                .map(|ch| (BODY.width(ch.encode_utf8(&mut [0; 4])) * 3 + 1) / 2)
                .sum()
        } else {
            BODY.width(text)
        };
        self.label(x - width / 2, y, text, color);
    }
    fn button(&mut self, x: i32, y: i32, w: u32, text: &str, bg: u32, color: u32) {
        self.c.round(rect(x, y, w, 48), 14, bg);
        self.center(x + w as i32 / 2, y + 24, text, color);
    }
    fn clock(&mut self, face: Face, x: i32, y: i32, text: &str, color: u32) {
        self.c.centered(face, x, y, text, color);
    }

    fn home(&mut self, s: &Shell, time: &str) {
        self.c.mobile_wallpaper();
        let (w, h) = s.size();
        self.c.round_alpha(
            rect(0, 0, w as u32, h as u32),
            0,
            0x092c45,
            if s.page == Lock { 86 } else { 50 },
        );
        let x = if s.page == Lock { w / 2 } else { 180 };
        self.clock(LABEL, x, if s.wide { 60 } else { 84 }, "MICROSYSTEM", WHITE);
        self.clock(NUMBER, x, if s.wide { 98 } else { 124 }, time, WHITE);
        self.clock(
            CAPTION,
            x,
            if s.wide { 148 } else { 177 },
            "UTC    /    MOBILE  0.4",
            WHITE,
        );
        if s.page == Lock {
            self.center(x, if s.wide { 197 } else { 626 }, "滑动锁屏仅防误触", WHITE);
        } else {
            self.c.round_alpha(
                if s.wide {
                    rect(406, 106, 368, 100)
                } else {
                    rect(16, 442, 328, 143)
                },
                22,
                0x0d243d,
                192,
            );
        }
    }
    fn icon(&mut self, x: i32, y: i32, app: Page) {
        let color = match app {
            Notes => 0xffdc91,
            Files => 0x8adbd0,
            _ => 0xb8c9fd,
        };
        self.c.round(rect(x - 27, y - 27, 54, 54), 15, color);
        match app {
            Notes => {
                self.c.round(rect(x - 13, y - 17, 26, 34), 5, INK);
                for (dy, w) in [(-9, 16), (-2, 16), (5, 10)] {
                    self.c.fill(rect(x - 8, y + dy, w, 2), color);
                }
            }
            Files => {
                self.c.round(rect(x - 17, y - 12, 16, 11), 3, INK);
                self.c.round(rect(x - 17, y - 8, 34, 22), 4, INK);
                self.c.fill(rect(x - 14, y - 3, 28, 2), color);
            }
            _ => {
                for (dy, k) in [(-10, -6), (0, 7), (10, -3)] {
                    self.c.fill(rect(x - 15, y + dy - 1, 30, 2), INK);
                    self.c.round(rect(x + k - 4, y + dy - 4, 8, 8), 4, INK);
                }
            }
        }
    }
    fn keyboard(&mut self, s: &Shell) {
        let (dx, dy) = if s.wide { (420, -420) } else { (0, 0) };
        self.c.fill(rect(dx, dy + 440, 360, 306), 0xdbe4eb);
        self.c.fill(rect(dx, dy + 440, 360, 68), WHITE);
        if s.ime.text().is_empty() {
            for (i, key) in ["左移", "右移", "。", "收起"].iter().enumerate() {
                self.center(dx + i as i32 * 90 + 45, 474 + dy, key, TEAL);
            }
        } else {
            self.c.text(CAPTION, dx + 16, dy + 442, s.ime.text(), SUB);
            for (i, key) in s.ime.candidates().iter().take(4).enumerate() {
                if !key.is_empty() {
                    self.center(
                        dx + i as i32 * 90 + 45,
                        483 + dy,
                        &BODY.fit(key, 86),
                        if i == 0 { TEAL } else { INK },
                    );
                }
            }
        }
        for (i, (chars, nums, center)) in touch::ROWS.iter().enumerate() {
            let y = dy + 540 + i as i32 * 56;
            for (j, ch) in (if s.numeric { nums } else { chars }).chars().enumerate() {
                let x = dx + center + j as i32 * 36;
                self.c.round(rect(x - 16, y - 24, 32, 48), 7, WHITE);
                let letter = if s.shift { ch.to_ascii_uppercase() } else { ch };
                self.c
                    .centered(LABEL, x, y - 9, letter.encode_utf8(&mut [0; 4]), INK);
            }
        }
        self.button(
            dx + 3,
            dy + 628,
            48,
            "↑",
            if s.shift { LIGHT } else { 0xbccbd8 },
            INK,
        );
        self.button(dx + 309, dy + 628, 48, "删除", 0xbccbd8, INK);
        self.button(
            dx + 3,
            dy + 686,
            48,
            if s.ime.enabled { "中" } else { "英" },
            0xbccbd8,
            INK,
        );
        self.button(
            dx + 56,
            dy + 686,
            48,
            if s.numeric { "ABC" } else { "123" },
            0xbccbd8,
            INK,
        );
        self.button(dx + 110, dy + 686, 128, "空格", WHITE, INK);
        self.center(dx + 259, dy + 710, "↓", INK);
        self.button(dx + 281, dy + 686, 76, "换行", TEAL, WHITE);
    }

    fn document(&mut self, s: &mut Shell) {
        let field = Field::new(s);
        let editing = s.page == Editor;
        let d = if editing {
            &mut s.editor
        } else {
            &mut s.reader
        };
        let rows = field.rows();
        let lines = field.lines(&d.text);
        let caret = lines
            .partition_point(|(i, _)| *i <= d.cursor)
            .saturating_sub(1);
        if d.follow {
            d.scroll = d.scroll.min(caret).max((caret + 1).saturating_sub(rows));
            d.follow = false;
        }
        d.scroll = d.scroll.min(lines.len().saturating_sub(rows));
        self.c.round(field.rect, 18, WHITE);
        s.caret_visible = false;
        for (idx, (offset, line)) in lines.iter().enumerate().skip(d.scroll).take(rows) {
            let y = field.y(idx - d.scroll);
            let at =
                |pos: usize| 24 + field.width(&line[..pos.saturating_sub(*offset).min(line.len())]);
            let (a, b) = (at(d.anchor.min(d.cursor)), at(d.anchor.max(d.cursor)));
            if b > a {
                self.c.fill(
                    rect(
                        a,
                        y - field.height() / 2,
                        (b - a) as u32,
                        field.height() as u32,
                    ),
                    0xb7e6e2,
                );
            }
            self.label(24, y, line, INK);
            if idx == caret
                && (editing && (s.keyboard || d.anchor != d.cursor) || !editing && d.cursor != 0)
            {
                self.c.fill(
                    rect(
                        at(d.cursor),
                        y - field.height() / 2,
                        2,
                        field.height() as u32,
                    ),
                    TEAL,
                );
                s.caret_visible = true;
            }
        }
        if d.text.is_empty() {
            self.center(
                field.rect.width as i32 / 2 + 12,
                field.y(0),
                if editing {
                    "轻点此处开始记录"
                } else {
                    "空文档"
                },
                SUB,
            );
        }
        let status = if d.load {
            "正在打开"
        } else if !d.notice.is_empty() {
            d.notice
        } else if !editing {
            if s.truncated {
                "只读预览 · 仅前 4 KiB"
            } else {
                "只读预览"
            }
        } else if s.op == Some(Operation::Save) {
            "保存中"
        } else if s.op == Some(Operation::Verify) {
            "正在核对保存结果"
        } else if d.dirty || d.version == 0 {
            "未保存"
        } else {
            "已保存"
        };
        let bottom = field.rect.y + field.rect.height as i32;
        self.large = false;
        self.label(
            24,
            bottom - 21,
            status,
            if d.notice.is_empty() { TEAL } else { 0xa23724 },
        );
        self.c.text(
            CAPTION,
            field.rect.width as i32 - 62,
            bottom - 28,
            &format!("{}/{}", d.scroll + 1, lines.len()),
            SUB,
        );
        if s.keyboard {
            self.keyboard(s);
        }
        self.large = s.large;
    }

    fn body(&mut self, s: &mut Shell) {
        use Command::*;
        let screen = Screen::build(s);
        let (w, h) = s.size();
        let time = format!("{:02}:{:02}", s.minute / 60 % 24, s.minute % 60);
        let photo = matches!(s.page, Home | Lock);
        if photo {
            self.home(s, &time);
        } else {
            self.c.fill(rect(0, 0, w as u32, h as u32), BG);
        }
        let color = if photo { WHITE } else { INK };
        self.clock(LABEL, 44, 7, &time, color);
        self.c.text(CAPTION, 266, 8, "MS   /   0.4", color);
        if s.page == Recovery {
            self.clock(LABEL, w / 2, h / 2 - 24, "User storage unavailable", INK);
            self.clock(BODY, w / 2, h / 2 + 18, "Waiting for account recovery", SUB);
            return;
        }
        if s.page != Lock {
            self.c.round_alpha(
                rect(122, 2, 116, 27),
                13,
                if photo { 0x123454 } else { 0xd9e7ee },
                204,
            );
            self.center(
                180,
                15,
                if s.wide {
                    "转为竖屏"
                } else {
                    "转为横屏"
                },
                color,
            );
            if !s.notifications.is_empty() {
                self.c
                    .round(rect(87, 9, 10, 10), 5, if photo { 0xfdd18e } else { TEAL });
            }
        }
        self.large = s.large;
        if !photo {
            let title = match s.page {
                Notes => "我的便签",
                Editor => "编辑便签",
                Files => "文档",
                Preview => "文件预览",
                Settings => "设置",
                Panel => "通知中心",
                Power => "电源与任务",
                Tasks => "最近任务",
                Confirm => "未保存",
                Conflict => "草稿冲突",
                Catalog => "企业应用",
                Details => "应用管理",
                Install => {
                    if s.apps.version == 0 {
                        "安装应用"
                    } else {
                        "更新应用"
                    }
                }
                Rollback => "回滚应用",
                Uninstall => "卸载应用",
                RunApp => s.apps.name(),
                Picker => "选择便签",
                Consent => "文档授权",
                WriteBack => "确认写回",
                _ => "",
            };
            self.center(178, 60, title, INK);
        }
        match s.page {
            Power => self.power_page(s),
            Settings if !s.wide => {
                self.large = false;
                self.center(180, 702, "MicroSystem Mobile  0.4  ·  QEMU", SUB);
                self.center(
                    180,
                    729,
                    &format!("AArch64   {} × {}    UTC", gui::WIDTH, gui::HEIGHT),
                    SUB,
                );
            }
            Confirm | Conflict => {
                self.center(
                    180,
                    if s.wide { 160 } else { 225 },
                    if s.page == Conflict {
                        "正文版本已更改"
                    } else {
                        "保存本次编辑？"
                    },
                    INK,
                );
                if s.page == Conflict {
                    self.large = false;
                    self.center(
                        180,
                        if s.wide { 207 } else { 265 },
                        "另存副本会保留原文",
                        SUB,
                    );
                }
            }
            Tasks if s.recent.is_empty() => self.center(w / 2, h / 2, "没有打开的任务", SUB),
            Notes | Files if s.ids.is_empty() && s.op.is_none() => {
                self.center(w / 2, h / 2, "还没有文档", SUB)
            }
            Panel => {
                self.label(24, if s.wide { 256 } else { 302 }, "本地通知", SUB);
                if s.notifications.is_empty() {
                    self.center(
                        if s.wide { 586 } else { 180 },
                        if s.wide { 164 } else { 390 },
                        "暂无通知",
                        SUB,
                    );
                }
            }
            Catalog | Details | Install | Rollback | Uninstall | RunApp | Consent | WriteBack
            | Picker => self.app_page(s),
            _ => {}
        }
        for (i, control) in screen.controls.iter().enumerate() {
            let r = control.rect;
            let (x, y) = (r.x + r.width as i32 / 2, r.y + r.height as i32 / 2);
            let name = control.name.as_str();
            self.large = s.large;
            match control.command {
                Energy(action) => self.power_control(s, r, name, action),
                Managed(action) => self.app_control(s, r, name, action),
                Document => self.document(s),
                Rotate if r.y == 0 => {}
                _ if r.y == h - 42 => self.center(x, y, name, color),
                New if s.page == Home => {
                    self.c.round_alpha(r, 21, WHITE, 246);
                    self.c.round(rect(r.x + 16, y - 21, 42, 42), 21, TEAL);
                    self.c.fill(rect(r.x + 27, y - 1, 20, 2), WHITE);
                    self.c.fill(rect(r.x + 36, y - 10, 2, 20), WHITE);
                    self.label(r.x + 76, y, name, INK);
                    self.large = false;
                    self.label(r.x + r.width as i32 - 100, y, "离线可用", TEAL);
                }
                Open(p @ (Notes | Files | Settings)) if s.page == Home => {
                    self.icon(x, y - 17, p);
                    self.center(x, y + 31, name, WHITE);
                }
                Toggle(k) => {
                    self.c.round(r, 15, WHITE);
                    self.label(r.x + 16, y, name, INK);
                    let enabled = [
                        s.chinese,
                        s.buttons,
                        s.reduced_motion,
                        s.large,
                        s.mute_notes,
                        s.mute_files,
                    ][k];
                    let left = r.x + r.width as i32 - 66;
                    self.c.round(
                        rect(left, y - 13, 46, 26),
                        13,
                        if enabled { TEAL } else { 0xa4b4c2 },
                    );
                    let remaining = match s.switch {
                        Some((row, start)) if row == k => {
                            20 - (now().saturating_sub(start) / 6_000_000).min(20) as i32
                        }
                        _ => 0,
                    };
                    self.c.round(
                        rect(
                            left + if enabled {
                                23 - remaining
                            } else {
                                3 + remaining
                            },
                            y - 10,
                            20,
                            20,
                        ),
                        10,
                        WHITE,
                    );
                }
                Select(_) => {
                    self.c.round(r, 15, WHITE);
                    self.c.round(rect(r.x + 14, y - 14, 5, 28), 2, TEAL);
                    self.label(r.x + 32, y, name, INK);
                    self.label(
                        r.x + r.width as i32 - 94,
                        y,
                        if s.page == Files {
                            "预览 >"
                        } else {
                            "打开 >"
                        },
                        TEAL,
                    );
                }
                Open(p) if s.page == Tasks && p != Power => {
                    self.c.round(r, 14, WHITE);
                    self.label(r.x + 16, y, name, INK);
                    if matches!(p, Notes | Files) {
                        self.large = false;
                        let task = &s.resources.tasks[usize::from(p == Files)];
                        let label = if p == Notes && s.editor.dirty {
                            "未保存"
                        } else if task.frozen() {
                            "已冻结"
                        } else if task.evicted {
                            "可重建"
                        } else {
                            ""
                        };
                        self.label(r.x + 130, y, label, SUB);
                    }
                }
                command => {
                    let (bg, fg) = match command {
                        Open(_) if s.page == Home => (0x18364d, WHITE),
                        Save | New | Accept | Resume | Open(Lock) | Unlock => (TEAL, WHITE),
                        Close(_) | Discard | Remove(_) => (WHITE, 0xa23724),
                        _ => (WHITE, INK),
                    };
                    if s.large && name.chars().count() * 27 > r.width as usize - 4 {
                        self.large = false;
                    }
                    self.c.round(r, 15, bg);
                    self.center(x, y, name, fg);
                }
            }
            if s.focus == Some(i) {
                self.c.stroke(
                    paint::inset(r, 2),
                    if photo { 0xffca76 } else { 0x0373c6 },
                    3,
                );
            }
        }
        self.large = false;
        if !s.notice.is_empty() && s.page != Lock && !(s.page == Home && s.draft_failed) {
            self.button(w / 2 - 164, h - 110, 328, s.notice, INK, WHITE);
        }
        if !s.buttons || s.page == Lock {
            self.c.round(rect(w / 2 - 57, h - 19, 114, 5), 2, color);
        }
    }
}

impl Shell {
    pub fn draw(&mut self, pixels: &mut [u32], font: &mut FontCache) {
        let (w, h) = self.size();
        let mut view = View {
            c: Canvas::surface(pixels, w as usize, h as usize),
            font,
            large: false,
        };
        view.body(self);
    }
}
// Compare one physical sample per logical pixel. With integer scaling all
// samples belonging to a logical pixel are identical, including the last row.
pub(super) fn composite(
    logical: &[u32],
    physical: &mut [u32],
    wide: bool,
    full: bool,
) -> Option<gui::Rect> {
    let scale = gui::SCALE as usize;
    let width = gui::DISPLAY.oriented(wide).width as usize;
    let stride = width / scale;
    let mut left = stride;
    let mut top = 800;
    let mut right = 0;
    let mut bottom = 0;
    for (y, row) in logical[..360 * 800].chunks_exact(stride).enumerate() {
        let out = &mut physical[y * width * scale..][..width * scale];
        for (x, &color) in row.iter().enumerate() {
            // On a stride change the second physical row may still belong to
            // an unrelated portrait pixel, even if the first sample matches.
            if !full && color == out[x * scale] {
                continue;
            }
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = y + 1;
            for line in out.chunks_exact_mut(width) {
                line[x * scale..(x + 1) * scale].fill(color);
            }
        }
    }
    if right == 0 {
        return None;
    }
    Some(rect(
        (left * scale) as i32,
        (top * scale) as i32,
        ((right - left) * scale) as u32,
        ((bottom - top) * scale) as u32,
    ))
}
