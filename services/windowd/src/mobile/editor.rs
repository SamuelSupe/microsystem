//! Notes and Files each have an independent Mica session and a private text snapshot. The storage broker
//! never takes a path or a document ID from the shared command buffer.
use super::*;
use gui::mobile as edit;
use microsystem_abi::filesystem::mobile::{MAX_BYTES, MAX_LINES};

#[derive(Clone, Copy)]
pub(super) struct Position {
    pub version: u64,
    pub cursor: usize,
    pub scroll: usize,
    pub drafted: bool,
}

#[derive(Default)]
pub(crate) struct Editor {
    pub(super) evicted: Option<Position>,
    pub reader: bool,
    pub anchor: usize,
    pub extending: bool,
    pub restore: Option<usize>,
    pub expires: u64,
    pub warned: bool,
    pub id: u32,
    pub version: u64,
    pub text: String,
    pub cursor: usize,
    pub dirty: bool,
    pub notice: &'static str,
    pub scroll: usize,
    pub follow: bool,
    pub closing: bool,
    pub launched: bool,
    pub refresh: bool,
    sequence: u32,
    awaiting: Option<u32>,
    deadline: u64,
    pub(super) load: bool,
}

impl Editor {
    pub(super) fn application(&self) -> gui::Application {
        if self.reader {
            gui::Application::Reader
        } else {
            gui::Application::Editor
        }
    }

    fn reset(&mut self) {
        *self = Self {
            reader: self.reader,
            ..Self::default()
        };
    }

    pub(super) fn evict(&mut self) {
        *self = Self {
            reader: self.reader,
            id: self.id,
            version: self.version,
            evicted: Some(Position {
                version: self.version,
                cursor: self.cursor,
                scroll: self.scroll,
                drafted: self.dirty,
            }),
            ..Self::default()
        };
    }

    pub fn reader() -> Self {
        Self {
            reader: true,
            ..Self::default()
        }
    }

    pub fn open(&mut self, id: u32, version: u64, text: String) {
        let position = self.evicted.filter(|p| {
            self.id == id && p.version == version && !p.drafted && text.is_char_boundary(p.cursor)
        });
        *self = Self {
            restore: position.map(|p| p.cursor),
            scroll: position.map_or(0, |p| p.scroll),
            id,
            version,
            text,
            reader: self.reader,
            expires: self.expires,
            warned: self.warned,
            sequence: self.sequence,
            load: true,
            launched: self.launched,
            deadline: now() + 5_000_000_000,
            ..Self::default()
        };
    }

    pub fn waiting(&self) -> bool {
        self.awaiting.is_some() || self.load || self.closing || self.restore.is_some()
    }

    pub fn dispatch(&mut self, desktop: &mut Desktop, clients: &mut Clients) {
        let app = self.application();
        let client = clients
            .iter()
            .position(|c| c.active && c.application == app as u16);
        let window = client
            .map(|i| clients[i].layers[0].window)
            .filter(|w| *w != 0);
        if self.closing {
            if client.is_none() {
                self.reset();
                self.refresh = true;
            }
            return;
        }
        if self.waiting() && now() >= self.deadline || (self.launched && client.is_none()) {
            if let Some(w) = window {
                request_close(w, desktop, clients);
            }
            self.load = false;
            self.restore = None;
            self.awaiting = None;
            self.launched = false;
            self.notice = "会话中断，点正文重连";
            self.refresh = true;
            return;
        }
        if !self.load
            && self.awaiting.is_none()
            && let Some(pos) = self.restore.take()
        {
            self.command(clients, edit::SEEK, pos as u32, "");
            return;
        }
        if !self.load {
            return;
        }
        if let Some(index) = client {
            if window.is_some() {
                if !self.launched {
                    self.expires = now().saturating_add(86_400_000_000_000);
                    self.warned = false;
                    let _ = rt::debug_write(if self.reader {
                        b"[mobile] session=files\n"
                    } else {
                        b"[mobile] session=notes\n"
                    });
                }
                self.launched = true;
                self.send(index, clients, edit::LOAD, 0, "");
            }
        } else if !activate_application(app, desktop, clients) {
            self.load = false;
            self.restore = None;
            self.notice = "启动失败，点正文重试";
            self.refresh = true;
        }
    }

    pub fn reconnect(&mut self) {
        self.restore = Some(self.cursor);
        self.load = true;
        self.deadline = now() + 5_000_000_000;
    }

    pub fn close(&mut self, desktop: &Desktop, clients: &mut Clients) {
        if let Some(c) = clients
            .iter()
            .find(|c| c.active && c.application == self.application() as u16)
            && request_close(c.layers[0].window, desktop, clients)
        {
            self.closing = true;
        } else {
            self.reset();
        }
    }

    pub fn command(&mut self, clients: &mut Clients, op: u32, param: u32, text: &str) {
        if self.waiting() {
            return;
        }
        if let Some(i) = clients.iter().position(|c| {
            c.active && c.application == self.application() as u16 && c.layers[0].window != 0
        }) {
            self.send(i, clients, op, param, text);
        } else {
            self.notice = "会话中断，点正文重连";
        }
    }

    fn send(&mut self, index: usize, clients: &mut Clients, op: u32, mut param: u32, text: &str) {
        let window = clients[index].layers[0].window;
        if matches!(op, edit::INSERT | edit::LOAD) {
            let data = if op == edit::LOAD {
                self.text.as_bytes()
            } else {
                text.as_bytes()
            };
            if data.len() > MAX_BYTES {
                return;
            }
            param = data.len() as u32;
            unsafe {
                core::ptr::copy_nonoverlapping(data.as_ptr(), payload(index), data.len());
            }
            rt::fence();
        }
        self.sequence = self.sequence.wrapping_add(1).max(1);
        let event = gui::Event {
            kind: gui::EventKind::MobileEdit as u16,
            window,
            words: [
                op,
                param,
                self.sequence,
                self.anchor.min(self.cursor) as u32,
                self.anchor.max(self.cursor) as u32,
                0,
            ],
            flags: 0,
        };
        if write_event(index, clients, event).is_ok() {
            self.load = false;
            self.awaiting = Some(op);
            self.deadline = now() + 3_000_000_000;
        } else {
            self.notice = "应用正忙，请重试";
        }
    }

    pub(crate) fn receive(
        &mut self,
        index: usize,
        client: &DynamicClient,
        request: &Message,
    ) -> Status {
        let [window, len, cursor, sequence, result, _] = request.words;
        let Some(op) = self.awaiting else {
            return Status::Invalid;
        };
        if client.application != self.application() as u16
            || window == 0
            || window != client.layers[0].window as u64
            || sequence != self.sequence as u64
            || len > MAX_BYTES as u64
            || cursor > len
        {
            return Status::Invalid;
        }
        // Validate an owned snapshot. Never keep a reference into client memory.
        let mut bytes = alloc::vec![0; len as usize];
        rt::fence();
        unsafe {
            core::ptr::copy_nonoverlapping(payload(index), bytes.as_mut_ptr(), bytes.len());
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return Status::Invalid;
        };
        if !text.is_char_boundary(cursor as usize)
            || text.split('\n').count() > MAX_LINES
            || (self.reader || op == edit::LOAD || result != edit::OK) && text != self.text
        {
            return Status::Invalid;
        }
        self.awaiting = None;
        self.notice = match result {
            edit::OK => "",
            edit::TOO_LONG => "已达 16 KiB 上限",
            edit::TOO_MANY_LINES => "已达 32 行上限",
            _ => "无法完成编辑",
        };
        self.dirty |= self.text != text;
        self.text = text;
        self.cursor = self.restore.unwrap_or(cursor as usize);
        if result == edit::OK && !self.extending {
            self.anchor = self.cursor;
        }
        self.extending = false;
        self.follow = !(self.reader && op == edit::LOAD);
        self.refresh = true;
        Status::Ok
    }
}

pub(super) fn payload(index: usize) -> *mut u8 {
    (dynamic_command_va(index) as usize + gui::COMMAND_HEADER_BYTES) as *mut u8
}
