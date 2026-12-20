use super::*;
use gui::mobile as edit;
use microui::{Command, Field};

#[derive(Default)]
pub(super) struct Pointer {
    pos: (i32, i32),
    press: Option<Action>,
}

pub(super) struct Action {
    start: (i32, i32),
    end: (i32, i32),
    time: u64,
    moved: bool,
}

impl Pointer {
    pub fn cancel(&mut self) {
        self.press = None;
    }

    pub fn input(&mut self, event: gui::InputEvent, size: (i32, i32)) -> Option<Action> {
        let v = event.value.clamp(0, 32767);
        match (event.event_type, event.code, event.value) {
            (3, 0, _) => self.pos.0 = (v * (size.0 - 1) + 16383) / 32767,
            (3, 1, _) => self.pos.1 = (v * (size.1 - 1) + 16383) / 32767,
            (1, 0x110, 1) => {
                self.press = Some(Action {
                    start: self.pos,
                    end: self.pos,
                    time: now(),
                    moved: false,
                })
            }
            (1, 0x110, 0) => return self.press.take(),
            (0, 3, _) => self.press = None,
            _ => {}
        }
        if let Some(action) = &mut self.press {
            action.end = self.pos;
            action.moved |=
                action.start.0.abs_diff(self.pos.0) > 8 || action.start.1.abs_diff(self.pos.1) > 8;
        }
        None
    }
}

pub(super) const ROWS: [(&str, &str, i32); 3] = [
    ("qwertyuiop", "1234567890", 18),
    ("asdfghjkl", "-/:;()@&?", 36),
    ("zxcvbnm", ",.!'#+%", 72),
];

impl Shell {
    fn keyboard_key(&mut self, x: i32, y: i32, clients: &mut Clients) {
        let mut key = 0;
        let mut letter = None;
        let mut insert = None;
        let mut buf = [0u8; 4];
        match y {
            448..512 if !self.ime.text().is_empty() => key = 2 + (x / 90) as u16,
            448..512 => {
                match x {
                    0..90 => self.editor.command(clients, edit::LEFT, 0, ""),
                    90..180 => self.editor.command(clients, edit::RIGHT, 0, ""),
                    180..270 => self.editor.command(clients, edit::INSERT, 0, "。"),
                    _ => self.hide_keyboard(),
                }
                return;
            }
            512..680 => {
                let row = ((y - 512) / 56) as usize;
                if row == 2 && x < 54 {
                    // An uppercase literal must not jump ahead of preedit text.
                    self.ime.key(1, true, false, false, false, None);
                    self.shift = !self.shift;
                    return;
                }
                if row == 2 && x >= 306 {
                    key = 14;
                } else {
                    let (letters, numbers, center) = ROWS[row];
                    let idx = (x + 18 - center).div_euclid(36) as usize;
                    let Some(c) = (if self.numeric { numbers } else { letters })
                        .as_bytes()
                        .get(idx)
                        .copied()
                    else {
                        return;
                    };
                    if self.ime.enabled && !self.numeric && !self.shift {
                        letter = Some(c);
                    } else {
                        let ch = if self.shift {
                            c.to_ascii_uppercase()
                        } else {
                            c
                        };
                        self.shift = false;
                        insert = Some(&*(ch as char).encode_utf8(&mut buf));
                    }
                }
            }
            680..744 => match x {
                0..54 => {
                    self.ime.key(57, true, true, false, false, None);
                    self.numeric = false;
                    self.shift = false;
                    return;
                }
                54..108 => {
                    self.numeric = !self.numeric;
                    self.shift = false;
                    self.ime.key(1, true, false, false, false, None);
                    return;
                }
                108..242 => key = 57,
                242..280 => {
                    self.hide_keyboard();
                    return;
                }
                _ => key = 28,
            },
            _ => return,
        }
        if let Some(text) = insert {
            self.editor.command(clients, edit::INSERT, 0, text);
            return;
        }
        match self.ime.key(key, true, false, false, false, letter) {
            composition::Input::Consumed => {}
            composition::Input::Commit { text, length } => self.editor.command(
                clients,
                edit::INSERT,
                0,
                core::str::from_utf8(&text[..length]).unwrap_or(""),
            ),
            composition::Input::Pass => match key {
                14 => self.editor.command(clients, edit::BACKSPACE, 0, ""),
                57 => self.editor.command(clients, edit::INSERT, 0, " "),
                28 => self.editor.command(clients, edit::INSERT, 0, "\n"),
                _ => {}
            },
        }
    }

    fn back(&mut self) {
        if !self.ime.text().is_empty() {
            self.ime.key(1, true, false, false, false, None);
            return;
        }
        if self.keyboard {
            self.hide_keyboard();
            return;
        }
        match self.page {
            RunApp | Install | Uninstall | Rollback => self.go(Details),
            Details => self.go(Catalog),
            Consent => self.go(Picker),
            Picker | WriteBack => self.go(RunApp),
            Preview | Editor => {
                if self.page == Editor && self.editor.dirty {
                    self.previous = Editor;
                    self.go(Confirm);
                } else {
                    let root = if self.page == Preview {
                        self.files.pop()
                    } else {
                        self.notes.pop()
                    };
                    self.open_task(root);
                }
            }
            Confirm => self.go(self.previous),
            Panel => self.go(self.panel_return),
            _ => self.go(Home),
        }
    }

    fn rotate(&mut self) {
        self.wide = !self.wide;
        self.focus = None;
        self.switch = None;
        self.editor.follow = true;
        self.reader.follow = true;
    }

    fn scroll(&mut self, dy: i32) {
        match self.page {
            Notes | Files | Picker => {
                self.list_top = self
                    .list_top
                    .saturating_add_signed(-dy as isize / 56)
                    .min(self.ids.len().saturating_sub(8))
            }
            RunApp | WriteBack => {
                let (lines, rows) = self.preview_lines();
                self.apps.preview_top = self
                    .apps
                    .preview_top
                    .saturating_add_signed((-dy / 24) as isize)
                    .min(lines.len().saturating_sub(rows));
            }
            Editor | Preview => {
                let amount = (-dy / Field::new(self).height()) as isize;
                let doc = if self.page == Editor {
                    &mut self.editor
                } else {
                    &mut self.reader
                };
                doc.follow = false;
                doc.scroll = doc.scroll.saturating_add_signed(amount);
            }
            _ => {}
        }
    }

    fn activate(
        &mut self,
        c: Command,
        pt: Option<(i32, i32)>,
        desktop: &mut Desktop,
        clients: &mut Clients,
    ) {
        use Command::*;
        self.focus = None;
        self.notice = "";
        match c {
            Command::Energy(action) => self.energy_action(action),
            Managed(action) => self.app_action(action, clients),
            Rotate => self.rotate(),
            Unlock => self.go(Home),
            Back => self.back(),
            Open(p) => self.open_task(p),
            New => {
                if self.editor.dirty {
                    self.go(Editor);
                    self.editor.notice = "请先保存这篇便签";
                    return;
                }
                self.go(Home);
                let r = self.store.list();
                self.start(Operation::New, r);
            }
            Select(id) => self.open_id(id),
            Resume => self.resume_draft(),
            Notify(i) => self.follow_notification(i),
            Remove(i) => {
                self.notifications.remove(i);
            }
            Clear => self.notifications.clear(),
            Document => {
                let field = Field::new(self);
                let editing = self.page == Editor;
                let doc = if editing {
                    &mut self.editor
                } else {
                    &mut self.reader
                };
                if !doc.launched {
                    doc.reconnect();
                } else if let Some((x, y)) = pt
                    && (self.keyboard || !editing)
                {
                    let pos = field.hit(doc, x, y);
                    doc.command(clients, edit::SEEK, pos as u32, "");
                }
                if editing {
                    self.type_here();
                }
            }
            Save => self.save(),
            Toggle(i) => {
                let r = self.store.set_preferences(
                    self.chinese ^ (i == 0),
                    self.reduced_motion ^ (i == 2),
                    self.buttons ^ (i == 1),
                    self.large ^ (i == 3),
                    self.mute_notes ^ (i == 4),
                    self.mute_files ^ (i == 5),
                );
                self.start(Operation::Preferences, r);
            }
            Close(Notes) => {
                if self.editor.dirty {
                    self.previous = Tasks;
                    self.go(Confirm);
                } else {
                    self.close_notes(desktop, clients);
                }
            }
            Close(p) => {
                self.recent.retain(|t| *t != p);
                if p == Files {
                    self.reader.close(desktop, clients);
                    self.files = Navigation::new(Files);
                }
            }
            Accept if self.page == Conflict => {
                let r = self.store.list();
                self.start(Operation::Copy, r);
            }
            Discard if self.page == Conflict => self.remove_draft(Operation::DiscardConflict),
            Cancel if self.page == Conflict => self.go(Home),
            Accept => {
                self.go(Editor);
                self.close_after_save = self.previous == Tasks;
                self.save();
            }
            Discard => {
                if self.draft_owned {
                    self.remove_draft(Operation::Discard)
                } else {
                    self.draft_failed = false;
                    self.close_notes(desktop, clients)
                }
            }
            Cancel => self.go(self.previous),
        }
    }

    pub(super) fn touch(&mut self, a: Action, desktop: &mut Desktop, clients: &mut Clients) {
        let (x, y) = a.start;
        let (dx, dy) = (a.end.0 - x, a.end.1 - y);
        if self.page == Recovery {
            return;
        }
        if self.power.dark() {
            self.wake_screen("touch");
            return;
        }
        if self.power.preparing() {
            self.cancel_suspend();
            return;
        }
        self.focus = None;
        if self.page == Lock {
            if dy < -64 || (!a.moved && Screen::build(self).hit(x, y) == Some(Command::Unlock)) {
                self.go(Home);
            }
            return;
        }
        if y < 32 && dy > 64 {
            if self.page != Panel {
                self.panel_return = self.page;
            }
            self.go(Panel);
            return;
        }
        if y >= self.size().1 - 32 && dy < -50 {
            self.go(if now().saturating_sub(a.time) >= 350_000_000 {
                Tasks
            } else {
                Home
            });
            return;
        }
        if self.op.is_some() || self.apps.waiting() {
            return;
        }
        if x < 20 && dx > 56 && dx > dy.abs() {
            self.back();
            return;
        }
        if self.keyboard {
            let (kx, ky) = if self.wide {
                (x - 420, y + 420)
            } else {
                (x, y)
            };
            if (0..360).contains(&kx) && (440..746).contains(&ky) {
                if !a.moved {
                    self.keyboard_key(kx, ky, clients);
                }
                return;
            }
        }
        if a.moved {
            self.scroll(dy);
            return;
        }
        if let Some(c) = Screen::build(self).hit(x, y) {
            self.activate(c, Some((x, y)), desktop, clients);
        }
    }

    pub fn key(
        &mut self,
        code: u16,
        value: i32,
        desktop: &mut Desktop,
        clients: &mut Clients,
    ) -> bool {
        if matches!(code, 42 | 54) {
            self.shift_pressed = value != 0;
            return false;
        }
        if value != 1 || self.page == Recovery {
            return false;
        }
        if self.power.dark() {
            if matches!(code, 28 | 116) {
                // Consume the wake press. Unlock requires a new event.
                self.wake_screen("key");
            }
            return true;
        }
        if self.power.preparing() {
            self.cancel_suspend();
            return true;
        }
        if self.op.is_some() || self.apps.waiting() {
            return true;
        }
        if code == 116 {
            self.energy_action(power::Action::Off);
            return true;
        }
        if code == 64 && self.page != Lock {
            self.rotate();
            return true;
        }
        let screen = Screen::build(self);
        if code == 15 {
            let n = screen.controls.len();
            if n != 0 {
                let next = if self.shift_pressed {
                    (self.focus.unwrap_or(0) + n - 1) % n
                } else {
                    self.focus.map_or(0, |i| (i + 1) % n)
                };
                self.focus = Some(next);
                let _ = rt::debug_write(
                    alloc::format!("[mobile] focus={}\n", screen.controls[next].name).as_bytes(),
                );
            }
        } else if code == 28
            && let Some(control) = self.focus.and_then(|i| screen.controls.get(i))
        {
            self.activate(control.command, None, desktop, clients);
        } else if self.page == Lock {
            if code == 28 {
                self.go(Home);
            }
        } else if code == 1 {
            self.back();
        } else if matches!(code, 103 | 108 | 104 | 109) {
            self.focus = None;
            let step = if matches!(code, 104 | 109) { 240 } else { 64 };
            self.scroll(if matches!(code, 103 | 104) {
                step
            } else {
                -step
            });
        } else if matches!(self.page, Editor | Preview) && matches!(code, 105 | 106 | 102 | 107) {
            self.focus = None;
            let d = if self.page == Editor {
                &mut self.editor
            } else {
                &mut self.reader
            };
            d.extending = self.shift_pressed;
            let op = match code {
                105 => edit::LEFT,
                106 => edit::RIGHT,
                _ => edit::SEEK,
            };
            d.command(
                clients,
                op,
                if code == 107 { d.text.len() as u32 } else { 0 },
                "",
            );
        } else if self.page == Editor && self.focus.is_none() {
            match code {
                14 => self.editor.command(clients, edit::BACKSPACE, 0, ""),
                28 => self.editor.command(clients, edit::INSERT, 0, "\n"),
                _ => {
                    if let Some(b) = keycode_to_ascii(code, self.shift_pressed)
                        && (32..=126).contains(&b)
                    {
                        self.editor.command(
                            clients,
                            edit::INSERT,
                            0,
                            (b as char).encode_utf8(&mut [0; 4]),
                        )
                    }
                }
            }
        }
        true
    }
}
