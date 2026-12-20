//! Mobile shell. A single touch has one owner from press to release.
//! Document I/O is asynchronous. Mica owns the live editing session.
use super::*;
use alloc::{string::String, vec::Vec};
use microsystem_user_rt as rt;
use mobile_store::{Event, Store};
mod app_session;
mod continuity;
mod editor;
mod jobs;
mod managed;
mod microui;
mod power;
mod resources;
use continuity::{Kind, Notification};
use microui::{Navigation, Screen};
mod touch;
mod view;

type Clients = [DynamicClient; gui::MAX_DYNAMIC_CLIENTS];
fn now() -> u64 {
    rt::clock_now().unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Recovery,
    Lock,
    Home,
    Panel,
    Notes,
    Editor,
    Files,
    Preview,
    Settings,
    Power,
    Tasks,
    Confirm,
    Conflict,
    Catalog,
    Details,
    Install,
    Rollback,
    Uninstall,
    RunApp,
    Picker,
    Consent,
    WriteBack,
}
use Page::*;

impl Page {
    fn name(self) -> &'static str {
        match self {
            Recovery => "recovery",
            Lock => "lock",
            Home => "home",
            Panel => "panel",
            Notes => "notes",
            Editor => "editor",
            Files => "files",
            Preview => "preview",
            Settings => "settings",
            Power => "power",
            Tasks => "tasks",
            Confirm => "confirm",
            Conflict => "conflict",
            Catalog => "catalog",
            Details => "details",
            Install => "install",
            Rollback => "rollback",
            Uninstall => "uninstall",
            RunApp => "app",
            Picker => "picker",
            Consent => "consent",
            WriteBack => "write-back",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Sync,
    InitialPreferences,
    Preferences,
    List,
    New,
    Edit,
    Preview,
    Save,
    Verify,
    LoadDraft,
    CheckDraft,
    Checkpoint,
    Clear,
    Discard,
    DiscardConflict,
    Copy,
    App(u16),
}

pub(super) struct Shell {
    page: Page,
    owner: Option<(u32, u32)>,
    resources: resources::Resources,
    power: power::PowerState,
    apps: managed::Platform,
    recent: Vec<Page>,
    previous: Page,
    panel_return: Page,
    notes: Navigation,
    files: Navigation,
    wide: bool,
    large: bool,
    mute_notes: bool,
    mute_files: bool,
    focus: Option<usize>,
    cancel_press: bool,
    shift_pressed: bool,
    notifications: Vec<Notification>,
    draft: Option<mobile_store::Draft>,
    pending_draft: Option<mobile_store::Draft>,
    draft_owned: bool,
    draft_failed: bool,
    draft_unreadable: bool,
    caret_visible: bool,
    switch: Option<(usize, u64)>,
    editor: editor::Editor,
    ids: Vec<u32>,
    list_top: usize,
    reader: editor::Editor,
    truncated: bool,
    keyboard: bool,
    ime: composition::Composition,
    shift: bool,
    numeric: bool,
    chinese: bool,
    buttons: bool,
    reduced_motion: bool,
    notice: &'static str,
    store: Store,
    op: Option<Operation>,
    saved_text: String,
    close_after_save: bool,
    redraw: bool,
    report: bool,
    minute: u64,
}

impl Shell {
    fn new(dictionary: &'static str) -> Self {
        let mut s = Self {
            page: Recovery,
            owner: mobile_store::session().ok(),
            resources: resources::Resources::default(),
            power: power::PowerState::default(),
            apps: managed::Platform::default(),
            previous: Home,
            panel_return: Home,
            notes: Navigation::new(Notes),
            files: Navigation::new(Files),
            wide: false,
            large: false,
            mute_notes: false,
            mute_files: false,
            focus: None,
            cancel_press: false,
            shift_pressed: false,
            notifications: Vec::new(),
            draft: None,
            pending_draft: None,
            draft_owned: false,
            draft_failed: false,
            draft_unreadable: false,
            caret_visible: false,
            switch: None,
            recent: Vec::new(),
            editor: editor::Editor::default(),
            ids: Vec::new(),
            reader: editor::Editor::reader(),
            truncated: false,
            list_top: 0,
            keyboard: false,
            ime: composition::Composition::new(dictionary),
            shift: false,
            numeric: false,
            chinese: true,
            buttons: false,
            reduced_motion: false,
            notice: "",
            store: Store::new(),
            op: None,
            saved_text: String::new(),
            close_after_save: false,
            redraw: true,
            report: true,
            minute: u64::MAX,
        };
        if s.owner.is_some() {
            s.page = Lock;
            let result = s.store.preferences();
            s.start(Operation::InitialPreferences, result);
        }
        s
    }

    fn size(&self) -> (i32, i32) {
        if self.wide { (800, 360) } else { (360, 800) }
    }

    fn hide_keyboard(&mut self) {
        self.keyboard = false;
        self.ime.focus(0);
        self.shift = false;
        self.numeric = false;
    }
    fn type_here(&mut self) {
        if !self.keyboard {
            self.keyboard = true;
            self.ime.focus(1);
            self.ime.enabled = self.chinese;
        }
        self.editor.follow = true;
    }

    fn go(&mut self, page: Page) {
        if self.page.in_app() && !page.in_app() {
            self.apps.finish();
            if page == Panel {
                self.panel_return = Catalog;
            }
        }
        let leaving = matches!(self.page, Editor | Confirm)
            && !self.editor.closing
            && matches!(page, Home | Tasks | Panel | Lock);
        self.hide_keyboard();
        self.notice = "";
        self.focus = None;
        match self.page {
            Notes => self.notes.top = self.list_top,
            Files => self.files.top = self.list_top,
            _ => {}
        }
        match page {
            Notes => self.notes.detail = None,
            Editor => self.notes.detail = Some(Editor),
            Files => self.files.detail = None,
            Preview => self.files.detail = Some(Preview),
            _ => {}
        }
        self.page = page;
        if page == Power {
            self.resources.inspect = true;
        }
        if leaving {
            self.checkpoint();
        }

        let task = match page {
            Notes | Editor => Notes,
            Files | Preview => Files,
            Settings => Settings,
            _ => return,
        };
        self.recent.retain(|p| *p != task);
        self.recent.insert(0, task);
    }

    fn open_task(&mut self, page: Page) {
        if matches!(page, Notes | Files) && self.rebuild(page) {
            return;
        }
        match page {
            Notes if self.notes.current() == Editor && self.editor.id != 0 => self.go(Editor),
            Files if self.files.current() == Preview && self.reader.id != 0 => self.go(Preview),
            Notes | Files => {
                self.go(page);
                self.list_top = if page == Files {
                    self.files.top
                } else {
                    self.notes.top
                };
                self.ids.clear();
                let result = self.store.list();
                self.start(Operation::List, result);
            }
            Home | Lock | Tasks | Settings | Power => self.go(page),
            _ => {}
        }
    }

    fn start(&mut self, op: Operation, result: Result<(), Status>) {
        debug_assert!(self.op.is_none() || result.is_err());
        match result {
            Ok(()) => self.op = Some(op),
            Err(err) => self.error(op, err),
        }
    }

    fn error(&mut self, op: Operation, err: Status) {
        self.close_after_save = false;
        let message = match err {
            Status::Busy => "版本冲突，请重新打开",
            Status::AccessDenied => "没有访问权限",
            Status::NoSpace => "空间不足",
            Status::NotFound => "文件不存在",
            Status::Corrupt => "文件格式错误",
            Status::TimedOut | Status::Io => "结果待确认，请重试",
            _ => "操作失败，请重试",
        };
        if op == Operation::Sync {
            self.finish_sync(false);
        } else if let Operation::App(code) = op {
            self.app_error(code, err);
        } else if op == Operation::Checkpoint {
            self.pending_draft = None;
            self.draft_failed = true;
            self.notice = "草稿未写入，保留编辑中内容";
            self.editor.notice = self.notice;
            let _ = rt::debug_write(b"[mobile] draft failed\n");
        } else if op == Operation::LoadDraft {
            self.draft_unreadable = true;
            self.notice = "无法读取草稿";
        } else if matches!(op, Operation::Save | Operation::Verify) {
            self.editor.notice = message;
            self.editor.dirty = true;
            let _ = rt::debug_write(b"[mobile] save failed\n");
        } else {
            self.notice = message;
        }
    }

    fn open_editor(&mut self, id: u32, version: u64, text: String) {
        self.draft_owned = false;
        self.editor.open(id, version, text);
        self.go(Editor);
        if version == 0 {
            self.type_here();
        }
    }

    fn save(&mut self) {
        if !self.ime.text().is_empty() {
            self.editor.notice = "请先确认拼音";
            return;
        }
        self.hide_keyboard();
        self.saved_text.clone_from(&self.editor.text);
        let result = self
            .store
            .save(self.editor.id, self.editor.version, &self.saved_text);
        self.start(Operation::Save, result);
    }

    fn saved(&mut self, version: u64, desktop: &Desktop, clients: &mut Clients) {
        self.editor.version = version;
        self.editor.dirty = self.saved_text != self.editor.text;
        // A suspended read-only preview follows the committed revision. Never
        // expose later uncommitted edits, or reset the reader's scroll position.
        if self.reader.id == self.editor.id && self.reader.evicted.is_none() {
            let snapshot = core::mem::take(&mut self.saved_text);
            self.open_preview(self.editor.id, version, &snapshot);
        }
        self.draft_failed = false;
        self.notify(Notes, Kind::Saved, self.editor.id);
        if self.draft_owned && !self.editor.dirty {
            self.remove_draft(Operation::Clear);
        }
        self.editor.notice = "";
        self.saved_text.clear();
        let _ = rt::debug_write(b"[mobile] saved\n");
        if self.close_after_save && !self.editor.dirty {
            self.close_notes(desktop, clients);
        }
        self.close_after_save = false;
    }

    fn close_notes(&mut self, desktop: &Desktop, clients: &mut Clients) {
        self.editor.close(desktop, clients);
        self.notes.pop();
        self.notes.top = 0;
        self.recent.retain(|p| *p != Notes);
        if self.page != Lock {
            self.go(Tasks);
        }
    }

    fn storage(&mut self, desktop: &Desktop, clients: &mut Clients) {
        let Some(result) = self.store.poll() else {
            return;
        };
        let Some(op) = self.op.take() else { return };
        self.redraw = true;
        // Never let a delayed read navigate out of a lock screen or another task.
        match result {
            Ok(Event::Synced) if op == Operation::Sync => self.finish_sync(true),
            Ok(Event::App(reply)) => {
                if let Operation::App(code) = op {
                    self.app_reply(code, reply, clients);
                }
            }
            Ok(Event::Preferences {
                chinese,
                reduced_motion,
                buttons,
                large_text,
                mute_notes,
                mute_files,
            }) => {
                let changed = [
                    self.chinese != chinese,
                    self.buttons != buttons,
                    self.reduced_motion != reduced_motion,
                    self.large != large_text,
                    self.mute_notes != mute_notes,
                    self.mute_files != mute_files,
                ];
                if !reduced_motion && self.page == Settings {
                    self.switch = changed.iter().position(|v| *v).map(|i| (i, now()));
                } else {
                    self.switch = None;
                }
                self.chinese = chinese;
                self.reduced_motion = reduced_motion;
                self.buttons = buttons;
                self.large = large_text;
                self.mute_notes = mute_notes;
                self.mute_files = mute_files;
                self.notifications
                    .retain(|n| !(n.app == Notes && mute_notes || n.app == Files && mute_files));
                if op == Operation::InitialPreferences {
                    let result = self.store.draft();
                    self.start(Operation::LoadDraft, result);
                }
            }
            Ok(Event::Draft(d)) => {
                self.draft = d;
                if let Some(d) = &self.draft {
                    self.notify(Notes, Kind::Draft, d.id);
                }
            }
            Ok(Event::DraftSaved) => {
                self.draft = self.pending_draft.take();
                self.draft_owned = true;
                self.draft_failed = false;
                self.notify(Notes, Kind::Draft, self.editor.id);
                let _ = rt::debug_write(b"[mobile] draft saved\n");
            }
            Ok(Event::DraftCleared) => {
                self.draft = None;
                self.draft_owned = false;
                self.draft_failed = false;
                self.notifications.retain(|n| n.kind != Kind::Draft);
                if op == Operation::Discard {
                    self.close_notes(desktop, clients);
                }
                if op == Operation::DiscardConflict && self.page == Conflict {
                    self.go(Home);
                }
            }
            Ok(Event::List(ids)) => {
                if (op == Operation::New && self.page == Home)
                    || (op == Operation::Copy && self.page == Conflict)
                {
                    if let Some(id) = (1..=filesystem::mobile::MAX_NOTES).find(|id| {
                        !ids.contains(id) && !self.draft.as_ref().is_some_and(|d| d.id == *id)
                    }) {
                        if op == Operation::Copy {
                            self.restore_draft(id, 0);
                        } else {
                            self.open_editor(id, 0, String::new());
                        }
                    } else {
                        self.error(op, Status::NoSpace);
                    }
                }
                self.list_top = self.list_top.min(ids.len().saturating_sub(8));
                self.ids = ids;
            }
            Ok(Event::Read { id, version, text }) => match op {
                Operation::CheckDraft => self.checked_draft(Some((version, &text))),
                Operation::Verify
                    if id == self.editor.id
                        && self.saved_text == text
                        && self.editor.version.checked_add(1) == Some(version) =>
                {
                    self.saved(version, desktop, clients)
                }
                Operation::Verify if version == self.editor.version => self.error(op, Status::Io),
                Operation::Verify => self.error(op, Status::Busy),
                Operation::Edit if self.page == Notes => {
                    self.open_editor(id, version, text);
                    let _ = rt::debug_write(b"[mobile] loaded\n");
                }
                Operation::Preview if self.page == Files => {
                    self.open_preview(id, version, &text);
                    self.notify(Files, Kind::Viewed, id);
                    self.go(Preview);
                    let _ = rt::debug_write(b"[mobile] loaded\n");
                }
                _ => {}
            },
            Ok(Event::Saved { id, version }) if id == self.editor.id => {
                self.saved(version, desktop, clients)
            }
            Ok(_) => self.error(op, Status::Corrupt),
            Err(_) if op == Operation::InitialPreferences => {
                let r = self.store.draft();
                self.start(Operation::LoadDraft, r);
            }
            Err(Status::NotFound) if op == Operation::CheckDraft => self.checked_draft(None),
            Err(Status::TimedOut | Status::Io) if op == Operation::Save && !self.store.busy() => {
                let result = self.store.read(self.editor.id);
                self.start(Operation::Verify, result);
            }
            Err(err) => self.error(op, err),
        }
    }
}

pub(super) fn run(
    region: CapHandle,
    framebuffer: &mut [u32],
    lists: &mut [u8],
    staging: &mut [u8],
) -> ! {
    let mut desktop = Desktop::new();
    let mut clients = [DynamicClient::EMPTY; gui::MAX_DYNAMIC_CLIENTS];
    let mut clipboard = Clipboard::new();
    let mut dirty = DirtyRegions::new();
    // Recovery must be drawable even if no account can open the font files.
    let mut font = FontCache::empty();
    let mut shell = Shell::new(composition::DEFAULT_DICTIONARY);
    let mut pointer = touch::Pointer::default();
    let mut online = false;
    let mut next_clock = 0;
    let mut displayed_wide = false;
    loop {
        let time = now();
        if time >= next_clock {
            next_clock = time + 500_000_000;
            shell.warn_expiring(time);
            match mobile_store::session() {
                Ok(_) if shell.page == Recovery => {
                    shell = Shell::new(composition::DEFAULT_DICTIONARY);
                    pointer = touch::Pointer::default();
                }
                Ok(owner) if Some(owner) == shell.owner => {}
                Err(Status::Busy) => {}
                _ if shell.page != Recovery => {
                    // Replace the visible content before discarding the session.
                    framebuffer.fill(0x17283a);
                    let _ = rt::gui_present(region);
                    rt::exit(15);
                }
                _ => {}
            }
            if shell.page != Recovery && !font.available {
                font = FontCache::load();
                if font.available {
                    shell.ime = composition::Composition::new(load_dictionary());
                    shell.redraw = true;
                }
            }
            let minute = rt::clock_realtime().unwrap_or(0) / 60;
            if minute != shell.minute {
                shell.minute = minute;
                shell.redraw = true;
            }
        }
        if service_dynamic_config(&mut clients, &mut desktop).is_err() {
            rt::exit(10);
        }
        for index in 0..clients.len() {
            if clients[index].active
                && service_dynamic_client(
                    index,
                    &mut clients,
                    &mut desktop,
                    lists,
                    staging,
                    &mut clipboard,
                    &mut dirty,
                    Some(&mut shell),
                )
                .is_err()
            {
                rt::exit(11);
            }
        }
        dirty.clear();
        shell.storage(&desktop, &mut clients);
        shell.service_apps(&mut desktop, &mut clients);
        shell.manage_tasks(&clients, time);
        shell.power_tick(time);
        shell.editor.dispatch(&mut desktop, &mut clients);
        shell.reader.dispatch(&mut desktop, &mut clients);
        if shell.reader.refresh || shell.editor.refresh {
            shell.reader.refresh = false;
            shell.editor.refresh = false;
            shell.redraw = true;
        }
        if core::mem::take(&mut shell.cancel_press) {
            pointer.cancel();
        }
        if !shell.editor.waiting() && !shell.reader.waiting() && !shell.resources.retiring() {
            for _ in 0..INPUT_BATCH_LIMIT {
                let mut event = gui::InputEvent::default();
                if rt::gui_input(&mut event).is_err() {
                    break;
                }
                let handled = if event.event_type == 1 && event.code < 0x100 {
                    shell.key(event.code, event.value, &mut desktop, &mut clients)
                } else if let Some(action) = pointer.input(event, shell.size()) {
                    shell.touch(action, &mut desktop, &mut clients);
                    true
                } else {
                    false
                };
                if handled {
                    shell.power.last_input = time;
                    shell.manage_tasks(&clients, time);
                    shell.editor.dispatch(&mut desktop, &mut clients);
                    shell.reader.dispatch(&mut desktop, &mut clients);
                    shell.redraw = true;
                    shell.report = true;
                    break;
                }
            }
        }
        if let Some((_, start)) = shell.switch {
            shell.redraw = true;
            if time.saturating_sub(start) >= 120_000_000 || shell.page != Settings {
                shell.switch = None;
            }
        }
        if shell.power.dark() {
            if !shell.power.blanked {
                framebuffer.fill(0);
                if rt::gui_present(region).is_err() {
                    rt::exit(7);
                }
                shell.power.blanked = true;
            }
            shell.redraw = false;
        } else if shell.redraw {
            // The mobile editor never submits desktop display lists. Its reserved
            // list arena doubles as the logical compositor surface.
            let (_, logical, _) = unsafe { lists.align_to_mut::<u32>() };
            shell.draw(logical, &mut font);
            let changes = view::composite(
                logical,
                framebuffer,
                shell.wide,
                !online || shell.wide != displayed_wide,
            );
            if !online || shell.wide != displayed_wide {
                pointer = touch::Pointer::default();
                if rt::gui_rotate(region, shell.wide).is_err() {
                    rt::exit(7);
                }
                displayed_wide = shell.wide;
                if online {
                    let _ = rt::debug_write(if shell.wide {
                        b"[mobile] rotation=landscape\n"
                    } else {
                        b"[mobile] rotation=portrait\n"
                    });
                }
            } else if let Some(area) = changes
                && rt::gui_present_rect(region, area).is_err()
            {
                rt::exit(7);
            }
            shell.redraw = false;
            if !online {
                let _ = rt::debug_write(b"[mobile] first frame\n");
                let _ = rt::service_online();
                online = true;
            }
        }
        if shell.report
            && !shell.editor.waiting()
            && !shell.reader.waiting()
            && !shell.apps.waiting()
            && !shell.power.preparing()
            && !shell.resources.force
            && !shell.resources.retiring()
            && shell.op.is_none()
            && shell.switch.is_none()
        {
            if shell.page == Editor {
                let _ = rt::debug_write(
                    alloc::format!(
                        "[mobile] viewport caret={} visible={} large={} keyboard={} anchor={}\n",
                        shell.editor.cursor,
                        shell.caret_visible,
                        shell.large,
                        shell.keyboard,
                        shell.editor.anchor
                    )
                    .as_bytes(),
                );
            }
            let _ = rt::debug_write(
                alloc::format!(
                    "[mobile] screen={}\n",
                    shell.power.screen().unwrap_or_else(|| shell.page.name())
                )
                .as_bytes(),
            );
            shell.report = false;
        }
        let delay = if shell.op.is_some()
            || shell.apps.waiting()
            || shell.editor.waiting()
            || shell.reader.waiting()
        {
            IDLE_POLL_NS
        } else {
            shell.power.poll_ns(time)
        };
        let _ = rt::ipc_wait_until(now().saturating_add(delay));
    }
}
