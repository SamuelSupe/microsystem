//! Read-only file browser. All reads use windowd's existing MFS session.
//! The compositor never enumerates a directory while painting a frame.
use super::{FILESYSTEM_SHARED_VA, FontCache, paint::*};
use alloc::{format, string::String, vec::Vec};
use microsystem_abi::{Message, Status, boot_cap, filesystem::Operation, gui::Rect, protocol};

const PLACES: [(&str, &str); 5] = [
    ("Root", "/"),
    ("System", "/.system"),
    ("Examples", "/.system/examples"),
    ("Scripts", "/.system/examples/mica"),
    ("Fonts", "/.system/fonts"),
];
const ROW: i32 = 30;
const STATUS: i32 = 26;

struct Entry {
    path: String,
    kind: Option<(bool, u64)>,
}

pub struct Files {
    path: String,
    entries: Vec<Entry>,
    top: usize,
    selection: Option<usize>,
    error: Option<&'static str>,
    retries: u8,
    preview: Option<String>,
    preview_lines: usize,
}

fn request(operation: Operation, path: &str) -> Result<Message, Status> {
    if path.len() > 255 {
        return Err(Status::Invalid);
    }
    unsafe {
        core::ptr::copy_nonoverlapping(path.as_ptr(), FILESYSTEM_SHARED_VA as *mut u8, path.len());
    }
    microsystem_user_rt::fence();
    let mut request = Message::new(protocol::FILESYSTEM, operation as u16);
    request.words[0] = path.len() as u64;
    request.caps[0] = boot_cap::WINDOWD_FILESYSTEM_FRAME;
    let mut reply = Message::new(protocol::FILESYSTEM, 0);
    let deadline = microsystem_user_rt::clock_now()?.saturating_add(100_000_000);
    microsystem_user_rt::ipc_call(
        boot_cap::GUI_FILESYSTEM_ENDPOINT,
        &request,
        &mut reply,
        deadline,
    )?;
    microsystem_user_rt::fence();
    match reply.words[5] as i64 {
        0 if reply.protocol == protocol::FILESYSTEM => Ok(reply),
        n if n == Status::AccessDenied as i64 => Err(Status::AccessDenied),
        n if n == Status::NoSpace as i64 => Err(Status::NoSpace),
        n if n == Status::Busy as i64 => Err(Status::Busy),
        n if n == Status::NotFound as i64 => Err(Status::NotFound),
        _ => Err(Status::Io),
    }
}

fn notice(error: Status) -> &'static str {
    match error {
        Status::AccessDenied => "Permission denied",
        Status::NotFound => "Item no longer exists",
        Status::NoSpace => "Directory exceeds 4 KiB",
        Status::NotSupported => "Binary file",
        Status::Busy | Status::TimedOut => "Filesystem busy",
        _ => "Location unavailable",
    }
}

fn read_text(operation: Operation, path: &str) -> Result<String, Status> {
    let reply = request(operation, path)?;
    let length = reply.words[0] as usize;
    if length > 4096 {
        return Err(Status::Corrupt);
    }
    let bytes = unsafe { core::slice::from_raw_parts(FILESYSTEM_SHARED_VA as *const u8, length) };
    if operation == Operation::ReadRange && bytes.contains(&0) {
        return Err(Status::NotSupported);
    }
    let text = match core::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) if length == 4096 && e.error_len().is_none() => {
            core::str::from_utf8(&bytes[..e.valid_up_to()]).map_err(|_| Status::NotSupported)?
        }
        Err(_) => return Err(Status::NotSupported),
    };
    Ok(String::from(text))
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn item_count(count: u64) -> String {
    if count == 1 {
        String::from("1 item")
    } else {
        format!("{count} items")
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KiB", bytes.div_ceil(1024))
    } else {
        format!("{}.{} MiB", bytes >> 20, (bytes * 10 >> 20) % 10)
    }
}

struct Layout {
    sidebar: Rect,
    body: Rect,
    up: Rect,
    refresh: Rect,
    rows: usize,
}

impl Layout {
    fn new(r: Rect) -> Self {
        let side = if r.width >= 394 { 132 } else { 0 };
        let left = r.x + side as i32;
        let body = rect(
            left,
            r.y + 40,
            r.width - side,
            r.height.saturating_sub(40 + STATUS as u32),
        );
        Self {
            sidebar: Rect { width: side, ..r },
            body,
            up: rect(left + 8, r.y + 6, 28, 28),
            refresh: rect(r.x + r.width as i32 - 36, r.y + 6, 28, 28),
            rows: (body.height as usize / ROW as usize).max(1),
        }
    }
}

impl Files {
    pub fn new() -> Self {
        Self {
            path: String::from("/.system/examples/mica"),
            entries: Vec::new(),
            top: 0,
            selection: None,
            error: None,
            retries: 3,
            preview: None,
            preview_lines: 0,
        }
    }

    pub fn refresh(&mut self) {
        self.top = 0;
        self.selection = None;
        self.preview = None;
        self.entries.clear();
        self.retries = 3;
        self.load();
    }

    fn load(&mut self) {
        self.error = None;
        match read_text(Operation::List, &self.path) {
            Ok(list) => {
                self.retries = 0;
                for path in list.lines() {
                    if path.len() <= 255 && path.starts_with('/') {
                        self.entries.push(Entry {
                            path: String::from(path),
                            kind: None,
                        });
                    }
                }
            }
            Err(Status::Busy | Status::TimedOut) if self.retries > 1 => {
                self.retries -= 1;
            }
            Err(error) => {
                self.retries = 0;
                self.error = Some(notice(error));
            }
        }
    }

    pub fn populate(&mut self, content: Rect, sample: bool) -> bool {
        if self.retries > 0 && sample {
            self.load();
            return true;
        }
        if self.preview.is_some() {
            return self.scroll(content, 0);
        }
        let layout = Layout::new(content);
        self.top = self.top.min(self.entries.len().saturating_sub(layout.rows));
        let mut changed = false;
        for entry in self
            .entries
            .iter_mut()
            .skip(self.top)
            .take(layout.rows)
            .filter(|e| e.kind.is_none())
            .take(2)
        {
            entry.kind = Some(match request(Operation::Stat, &entry.path) {
                Ok(reply) => (reply.words[0] == 2, reply.words[1]),
                Err(_) => (false, u64::MAX),
            });
            changed = true;
        }
        changed
    }

    fn open(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let info = match request(Operation::Stat, &entry.path) {
            Ok(info) => info,
            Err(status) => {
                self.preview = None;
                self.error = Some(notice(status));
                return;
            }
        };
        if info.words[0] == 2 {
            self.path = entry.path.clone();
            self.refresh();
        } else {
            self.selection = Some(index);
            let preview = read_text(Operation::ReadRange, &entry.path)
                .unwrap_or_else(|err| String::from(notice(err)));
            self.preview_lines = preview.lines().count();
            self.preview = Some(preview);
            self.top = 0;
            self.error = None;
        }
    }

    fn up(&mut self) {
        if self.preview.take().is_some() {
            self.top = self.selection.unwrap_or(0);
        } else {
            let parent = self.path.rfind('/').unwrap_or(0).max(1);
            self.path.truncate(parent);
            self.refresh();
        }
    }

    pub fn hover(&self, r: Rect, p: (i32, i32)) -> Option<Rect> {
        let l = Layout::new(r);
        for button in [l.up, l.refresh] {
            if contains(button, p) {
                return Some(button);
            }
        }
        if contains(l.sidebar, p) && p.1 >= r.y + 32 {
            let index = (p.1 - r.y - 32) / 32;
            let y = r.y + 32 + index * 32;
            if (index as usize) < PLACES.len() && y + 29 <= r.y + r.height as i32 - STATUS {
                return Some(rect(r.x, y, l.sidebar.width, 32));
            }
        }
        if self.preview.is_none() && contains(l.body, p) {
            let index = (p.1 - l.body.y) / ROW;
            if (index as usize) < l.rows {
                return Some(rect(
                    l.body.x,
                    l.body.y + index * ROW,
                    l.body.width,
                    ROW as u32,
                ));
            }
        }
        None
    }

    pub fn click(&mut self, r: Rect, pointer: (i32, i32)) -> bool {
        let layout = Layout::new(r);
        if contains(layout.up, pointer) {
            self.up();
        } else if contains(layout.refresh, pointer) {
            if self.preview.is_some() {
                self.open(self.selection.unwrap_or(0));
            } else {
                self.refresh();
            }
        } else if contains(layout.sidebar, pointer) && pointer.1 >= r.y + 32 {
            let index = ((pointer.1 - r.y - 32) / 32) as usize;
            if r.y + 32 + index as i32 * 32 + 29 > r.y + r.height as i32 - STATUS {
                return false;
            }
            let Some((_, path)) = PLACES.get(index) else {
                return false;
            };
            self.path = String::from(*path);
            self.refresh();
        } else if contains(layout.body, pointer) && self.preview.is_none() {
            let index = self.top + ((pointer.1 - layout.body.y) / ROW) as usize;
            if index < self.top + layout.rows {
                self.open(index);
            }
        } else {
            return false;
        }
        true
    }

    pub fn scroll(&mut self, r: Rect, delta: i32) -> bool {
        let visible = Layout::new(r);
        let max = if self.preview.is_some() {
            self.preview_lines
                .saturating_sub((visible.body.height / 18).max(1) as usize)
        } else {
            self.entries.len().saturating_sub(visible.rows)
        };
        let new = self.top.saturating_add_signed(delta as isize).min(max);
        let changed = self.top != new;
        self.top = new;
        changed
    }

    pub fn key(&mut self, r: Rect, code: u16) -> bool {
        match code {
            14 | 1 => self.up(),
            63 => {
                if let Some(i) = self.selection.filter(|_| self.preview.is_some()) {
                    self.open(i);
                } else {
                    self.refresh();
                }
            }
            28 => {
                if let Some(i) = self.selection
                    && self.preview.is_none()
                {
                    self.open(i);
                }
            }
            103 | 108 => {
                let step = if code == 103 { -1 } else { 1 };
                if self.preview.is_some() {
                    return self.scroll(r, step);
                }
                if self.entries.is_empty() {
                    return false;
                }
                let index = self
                    .selection
                    .map_or(self.top, |i| i.saturating_add_signed(step as isize))
                    .min(self.entries.len() - 1);
                self.selection = Some(index);
                self.top = self
                    .top
                    .min(index)
                    .max((index + 1).saturating_sub(Layout::new(r).rows));
            }
            _ => return false,
        }
        true
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect, font: &mut FontCache, pointer: (i32, i32)) {
        let Layout {
            sidebar,
            body,
            up,
            refresh,
            rows,
        } = Layout::new(r);
        let dark = 0x192b45;
        let muted = 0x536783;
        let blue = 0x295bd5;
        let right = body.x + body.width as i32;
        let status = r.y + r.height as i32 - STATUS;
        if sidebar.width > 0 {
            c.round(sidebar, 8, 0xedf2fa);
            c.fill(
                Rect {
                    height: 12,
                    ..sidebar
                },
                0xedf2fa,
            );
            c.fill(rect(body.x - 1, r.y, 1, r.height), 0xdce4f1);
            c.text(CAPTION, sidebar.x + 16, r.y + 10, "PLACES", muted);
            for (i, (label, path)) in PLACES.iter().enumerate() {
                let y = r.y + 32 + i as i32 * 32;
                if y + 29 > status {
                    break;
                }
                let row = rect(sidebar.x + 7, y, sidebar.width - 14, 29);
                let selected = *path == self.path;
                if selected || contains(rect(sidebar.x, y, sidebar.width, 32), pointer) {
                    c.round(row, 7, if selected { 0xd4e3ff } else { 0xe0e9f7 });
                }
                place_icon(c, i, row.x + 10, y + 7, if selected { blue } else { muted });
                c.text(
                    if selected { LABEL } else { BODY },
                    row.x + 34,
                    y + 5,
                    label,
                    if selected { blue } else { dark },
                );
            }
            if r.height >= 224 {
                c.text(CAPTION, sidebar.x + 16, status + 3, "MFS1", muted);
            }
        }
        for b in [up, refresh] {
            if contains(b, pointer) {
                c.round(b, 7, 0xe8eef8);
            }
        }
        c.line((up.x + 16, up.y + 8), (up.x + 10, up.y + 14), muted, 2);
        c.line((up.x + 10, up.y + 14), (up.x + 16, up.y + 20), muted, 2);
        let (x, y) = (refresh.x + 7, refresh.y + 7);
        c.round(rect(x, y, 14, 14), 7, muted);
        c.round(rect(x + 2, y + 2, 10, 10), 5, 0xffffff);
        c.fill(rect(x + 9, y + 3, 6, 5), 0xffffff);
        c.line((x + 13, y), (x + 13, y + 5), muted, 2);
        c.line((x + 8, y + 5), (x + 13, y + 5), muted, 2);
        let heading = self
            .selection
            .filter(|_| self.preview.is_some())
            .and_then(|i| self.entries.get(i))
            .map_or(self.path.as_str(), |e| e.path.as_str());
        let area = rect(
            up.x + 34,
            r.y + 10,
            (refresh.x - up.x - 38).max(0) as u32,
            20,
        );
        c.clipped(area, |c| {
            let heading = LABEL.fit(heading, area.width as i32);
            c.unicode(font, LABEL, area.x, area.y, &heading, dark);
        });
        c.fill(rect(body.x, body.y - 1, body.width, 1), 0xe5eaf2);
        c.fill(rect(body.x, status, body.width, 1), 0xe5eaf2);
        let line = if let Some(text) = &self.preview {
            c.clipped(body, |c| {
                for (i, s) in text
                    .lines()
                    .skip(self.top)
                    .take((body.height / 18).max(1) as usize)
                    .enumerate()
                {
                    c.unicode(font, MONO, body.x + 14, body.y + 3 + i as i32 * 18, s, dark);
                }
            });
            let bytes = self
                .selection
                .and_then(|i| self.entries.get(i))
                .and_then(|e| e.kind)
                .map(|e| e.1);
            if bytes.is_some_and(|n| n > 4096 && n != u64::MAX) {
                String::from("Preview  /  first 4 KiB")
            } else {
                String::from("Read-only preview")
            }
        } else {
            c.clipped(body, |c| {
                if self.entries.is_empty() {
                    let label = if self.retries > 0 {
                        "Loading..."
                    } else {
                        self.error.unwrap_or("Empty folder")
                    };
                    c.centered(
                        BODY,
                        body.x + body.width as i32 / 2,
                        body.y + (body.height as i32 - 18) / 2,
                        label,
                        muted,
                    );
                }
                for (i, entry) in self.entries.iter().enumerate().skip(self.top).take(rows) {
                    let y = body.y + (i - self.top) as i32 * ROW;
                    let row = rect(body.x + 7, y + 2, body.width - 14, 28);
                    if !intersect(c, row) {
                        continue;
                    }
                    if self.selection == Some(i)
                        || contains(rect(body.x, y, body.width, ROW as u32), pointer)
                    {
                        c.round(row, 6, 0xe9f1ff);
                    }
                    let (directory, count) = entry.kind.unwrap_or((false, u64::MAX));
                    let ext = name(&entry.path).rsplit('.').next().unwrap_or("");
                    file_icon(c, row.x + 8, y + 8, directory, ext);
                    let label = rect(
                        row.x + 34,
                        y + 6,
                        row.width
                            .saturating_sub(if row.width > 210 { 136 } else { 40 }),
                        20,
                    );
                    c.clipped(label, |c| {
                        c.unicode(font, BODY, label.x, label.y, name(&entry.path), dark)
                    });
                    if row.width > 210 && count != u64::MAX {
                        let detail = if directory {
                            item_count(count)
                        } else {
                            size(count)
                        };
                        c.text(
                            CAPTION,
                            right - 20 - CAPTION.width(&detail),
                            y + 8,
                            &detail,
                            muted,
                        );
                    }
                }
                if self.entries.len() > rows {
                    let h = (body.height as usize * rows / self.entries.len())
                        .max(10)
                        .min(body.height as usize);
                    let off = (body.height as usize - h) * self.top / (self.entries.len() - rows);
                    c.round(
                        rect(right - 6, body.y + off as i32, 3, h as u32),
                        1,
                        0xc3cee0,
                    );
                }
            });
            if self.retries > 0 || self.entries.is_empty() && self.error.is_some() {
                String::new()
            } else {
                self.error
                    .map_or_else(|| item_count(self.entries.len() as u64), String::from)
            }
        };
        c.text(CAPTION, body.x + 16, status + 5, &line, muted);
        if body.width > 280 {
            c.text(CAPTION, right - 77, status + 5, "F5  Refresh", muted);
        }
    }
}

fn intersect(c: &Canvas, r: Rect) -> bool {
    microsystem_gui::damage::intersect_rect(c.clip, r).is_some()
}

fn place_icon(c: &mut Canvas, index: usize, x: i32, y: i32, color: u32) {
    match index {
        0 => {
            c.round(rect(x, y + 1, 16, 13), 3, color);
            c.fill(rect(x + 2, y + 9, 12, 1), 0xedf2fa);
            c.fill(rect(x + 11, y + 11, 2, 1), 0xedf2fa);
        }
        1 => {
            for dy in [0, 8] {
                for dx in [0, 8] {
                    c.round(rect(x + dx, y + dy + 1, 7, 7), 2, color);
                }
            }
        }
        2 => {
            c.round(rect(x, y + 3, 16, 11), 2, color);
            c.round(rect(x, y + 1, 7, 5), 2, color);
        }
        3 => {
            c.line((x + 5, y + 3), (x + 1, y + 8), color, 2);
            c.line((x + 1, y + 8), (x + 5, y + 13), color, 2);
            c.line((x + 10, y + 3), (x + 14, y + 8), color, 2);
            c.line((x + 14, y + 8), (x + 10, y + 13), color, 2);
        }
        _ => c.text(LABEL, x, y - 2, "Aa", color),
    }
}

fn file_icon(c: &mut Canvas, x: i32, y: i32, dir: bool, ext: &str) {
    if dir {
        c.round(rect(x, y, 9, 6), 2, 0x397fe4);
        c.round(rect(x, y + 2, 19, 13), 3, 0x397fe4);
        c.gradient(rect(x, y + 4, 19, 11), 2, 0x78caff, 0x4194f7);
    } else {
        let color = match ext {
            "mica" => 0x7654db,
            "elf" => 0x16947f,
            _ => 0x6683b3,
        };
        c.round(rect(x + 2, y - 1, 14, 17), 2, color);
        for w in [7, 8, 5].into_iter().enumerate() {
            c.fill(rect(x + 5, y + 4 + w.0 as i32 * 3, w.1, 1), 0xffffff);
        }
    }
}
