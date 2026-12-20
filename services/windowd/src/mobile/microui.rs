//! Shared, bounded mobile layout. Hit tests, accessibility order and rendering
//! consume the same controls. A document has a list root and one detail level.
use super::*;
use alloc::format;
use gui::Rect;
use paint::{BODY, contains, rect};

pub(super) struct Navigation {
    pub root: Page,
    pub detail: Option<Page>,
    pub top: usize,
}
impl Navigation {
    pub fn new(root: Page) -> Self {
        Self {
            root,
            detail: None,
            top: 0,
        }
    }
    pub fn current(&self) -> Page {
        self.detail.unwrap_or(self.root)
    }
    pub fn pop(&mut self) -> Page {
        self.detail = None;
        self.root
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    Managed(managed::Action),
    Energy(power::Action),
    Back,
    Unlock,
    New,
    Open(Page),
    Resume,
    Rotate,
    Save,
    Document,
    Select(u32),
    Toggle(usize),
    Notify(usize),
    Remove(usize),
    Clear,
    Close(Page),
    Accept,
    Discard,
    Cancel,
}
pub(super) struct Control {
    pub rect: Rect,
    pub name: String,
    pub command: Command,
}

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub rect: Rect,
    pub large: bool,
}
impl Field {
    pub fn new(s: &Shell) -> Self {
        let bottom = if s.wide {
            318
        } else if s.keyboard {
            430
        } else {
            730
        };
        let w = if s.wide && !s.keyboard { 776 } else { 336 };
        let top = if s.wide { 90 } else { 108 };
        Self {
            rect: rect(12, top, w, (bottom - top) as u32),
            large: s.large,
        }
    }
    pub fn height(self) -> i32 {
        if self.large { 34 } else { 24 }
    }
    pub fn rows(self) -> usize {
        ((self.rect.height as i32 - 54) / self.height()).max(1) as usize
    }
    pub fn y(self, row: usize) -> i32 {
        self.rect.y + 24 + row as i32 * self.height()
    }
    pub fn width(self, text: &str) -> i32 {
        if !self.large {
            return BODY.width(text);
        }
        text.chars()
            .map(|c| (BODY.width(c.encode_utf8(&mut [0; 4])) * 3 + 1) / 2)
            .sum()
    }
    pub fn lines(self, text: &str) -> Vec<(usize, &str)> {
        let mut lines = Vec::new();
        let (mut start, mut width) = (0, 0);
        for (i, ch) in text.char_indices() {
            let w = self.width(ch.encode_utf8(&mut [0; 4]));
            if ch == '\n' || width + w > self.rect.width as i32 - 26 {
                lines.push((start, &text[start..i]));
                start = i + usize::from(ch == '\n');
                width = 0;
            }
            if ch != '\n' {
                width += w;
            }
        }
        lines.push((start, &text[start..]));
        lines
    }
    pub fn hit(self, doc: &editor::Editor, x: i32, y: i32) -> usize {
        let row =
            doc.scroll + ((y - self.y(0) + self.height() / 2).max(0) / self.height()) as usize;
        let lines = self.lines(&doc.text);
        let Some((start, line)) = lines.get(row) else {
            return doc.text.len();
        };
        let mut at = 24;
        for (i, ch) in line.char_indices() {
            let step = self.width(ch.encode_utf8(&mut [0; 4]));
            if x < at + step / 2 {
                return start + i;
            }
            at += step;
        }
        start + line.len()
    }
}

pub(super) struct Screen {
    pub controls: Vec<Control>,
    pub w: i32,
}
impl Screen {
    pub(super) fn button(&mut self, rect: Rect, name: impl Into<String>, command: Command) {
        self.controls.push(Control {
            rect,
            name: name.into(),
            command,
        });
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Command> {
        self.controls
            .iter()
            .find(|c| contains(c.rect, (x, y)))
            .map(|c| c.command)
    }
    pub(super) fn row(&self, i: usize) -> Rect {
        if self.w == 800 {
            rect(16 + 400 * (i / 4) as i32, 94 + 56 * (i % 4) as i32, 368, 50)
        } else {
            rect(16, 114 + 72 * i as i32, 328, 62)
        }
    }
    pub fn build(s: &Shell) -> Self {
        use Command::*;
        let wide = s.wide;
        let (w, h) = s.size();
        let mut ui = Self {
            controls: Vec::with_capacity(20),
            w,
        };
        if s.page == Recovery {
            return ui;
        }
        if s.page == Lock {
            ui.button(
                rect(w / 2 - 117, if wide { 236 } else { 674 }, 234, 56),
                "上滑或轻点解锁",
                Unlock,
            );
            return ui;
        }
        if !matches!(s.page, Home) {
            ui.button(rect(8, 34, 72, 52), "返回", Back);
        }
        if matches!(s.page, Panel | Settings | Tasks) {
            ui.button(rect(255, 34, 96, 52), "电源", Open(Power));
        }
        match s.page {
            Power => ui.power_controls(s),
            Home => {
                ui.button(
                    if wide {
                        rect(406, 48, 368, 56)
                    } else {
                        rect(16, 342, 328, 72)
                    },
                    "新建便签",
                    New,
                );
                for (i, (p, name)) in [(Notes, "便签"), (Files, "文件"), (Settings, "设置")]
                    .iter()
                    .enumerate()
                {
                    ui.button(
                        if wide {
                            rect(410 + i as i32 * 122, 108, 116, 98)
                        } else {
                            rect(18 + i as i32 * 110, 450, 104, 124)
                        },
                        *name,
                        Open(*p),
                    );
                }
                let (x, y) = if wide { (406, 210) } else { (16, 618) };
                ui.button(rect(x, y, 158, 48), "最近任务", Open(Tasks));
                ui.button(rect(x + 170, y, 158, 48), "锁屏", Open(Lock));
                ui.button(
                    if wide {
                        rect(37, 222, 286, 56)
                    } else {
                        rect(16, 267, 328, 56)
                    },
                    "企业应用",
                    Managed(managed::Action::Browse),
                );
                if s.draft.is_some() || s.draft_failed {
                    ui.button(
                        if wide {
                            rect(406, 267, 328, 48)
                        } else {
                            rect(16, 684, 328, 48)
                        },
                        if s.draft_failed {
                            "草稿未写入 · 返回编辑"
                        } else {
                            "继续编辑草稿"
                        },
                        Resume,
                    );
                }
            }
            Notes | Files => {
                if s.page == Notes {
                    ui.button(rect(266, 34, 86, 52), "新建", New)
                }
                for (i, id) in s.ids.iter().skip(s.list_top).take(8).enumerate() {
                    ui.button(ui.row(i), format!("便签  {id:03}"), Select(*id));
                }
                if s.page == Notes && s.draft.is_some() {
                    ui.button(
                        rect(
                            if wide { 422 } else { 16 },
                            if wide { 34 } else { 684 },
                            if wide { 308 } else { 328 },
                            48,
                        ),
                        "继续编辑草稿",
                        Resume,
                    );
                }
            }
            Editor | Preview => {
                ui.button(
                    Field::new(s).rect,
                    if s.page == Editor {
                        "便签正文"
                    } else {
                        "只读正文"
                    },
                    Document,
                );
                if s.page == Editor {
                    ui.button(rect(266, 34, 86, 52), "保存", Save)
                }
            }
            Settings => {
                for (i, name) in [
                    "默认中文输入",
                    "三键导航",
                    "减少动画",
                    "大号文字",
                    "静音便签通知",
                    "静音文件通知",
                    "旋转屏幕",
                    "锁屏",
                ]
                .iter()
                .enumerate()
                {
                    ui.button(
                        ui.row(i),
                        *name,
                        match i {
                            6 => Rotate,
                            7 => Open(Lock),
                            _ => Toggle(i),
                        },
                    )
                }
            }
            Tasks => {
                for (i, p) in s.recent.iter().enumerate() {
                    let r = ui.row(i);
                    ui.button(
                        Rect {
                            width: r.width - 76,
                            ..r
                        },
                        match p {
                            Notes => "便签",
                            Files => "文件",
                            _ => "设置",
                        },
                        Open(*p),
                    );
                    ui.button(
                        Rect {
                            x: r.x + r.width as i32 - 76,
                            width: 76,
                            ..r
                        },
                        "关闭",
                        Close(*p),
                    );
                }
            }
            Panel => {
                ui.button(
                    rect(16, if wide { 98 } else { 135 }, 328, 48),
                    "打开设置",
                    Open(Settings),
                );
                ui.button(
                    rect(16, if wide { 162 } else { 216 }, 328, 48),
                    "立即锁屏",
                    Open(Lock),
                );
                ui.button(
                    rect(
                        if wide { 250 } else { 248 },
                        if wide { 232 } else { 278 },
                        102,
                        48,
                    ),
                    "清空",
                    Clear,
                );
                for (i, n) in s.notifications.iter().enumerate() {
                    let (x, y) = if wide {
                        (412, 38 + i as i32 * 56)
                    } else {
                        (16, 336 + i as i32 * 66)
                    };
                    ui.button(rect(x, y, 244, 52), n.title(), Notify(i));
                    ui.button(rect(x + 248, y, 80, 52), "清除", Remove(i));
                }
            }
            Confirm | Conflict => {
                let conflict = s.page == Conflict;
                for (i, (name, cmd)) in [
                    (
                        if conflict {
                            "另存为新便签"
                        } else {
                            "保存"
                        },
                        Accept,
                    ),
                    (
                        if conflict {
                            "放弃草稿"
                        } else {
                            "放弃更改"
                        },
                        Discard,
                    ),
                    ("取消", Cancel),
                ]
                .iter()
                .enumerate()
                {
                    ui.button(
                        rect(
                            if wide { 420 } else { 24 },
                            if wide {
                                100 + i as i32 * 70
                            } else {
                                322 + i as i32 * 70
                            },
                            312,
                            48,
                        ),
                        *name,
                        *cmd,
                    )
                }
            }
            _ => ui.app_controls(s),
        }
        if s.buttons {
            for (i, (cmd, name)) in [(Back, "返回"), (Open(Home), "主页"), (Open(Tasks), "任务")]
                .iter()
                .enumerate()
            {
                ui.button(
                    rect(w * i as i32 / 3, h - 42, (w as u32 + 2) / 3, 42),
                    *name,
                    *cmd,
                );
            }
        }
        ui.button(rect(112, 0, 136, 32), "旋转屏幕", Rotate);
        ui
    }
}
