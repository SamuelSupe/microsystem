//! Windowd decides *when* a task can sleep. Only the kernel can stop its
//! execution. Keep the PID and registration token together across slot reuse.
use super::*;
use microsystem_abi::mobile_task::{InfoV1, Operation as Control};

const GRACE: u64 = 1_000_000_000;
const PRESSURE_PAGES: u32 = 512;

#[derive(Default)]
pub(super) struct Resources {
    pub tasks: [Task; 2],
    pub pressure: bool,
    pub expire: bool,
    pub force: bool,
    pub inspect: bool,
    next_check: u64,
    deadline: u64,
}

#[derive(Default)]
pub(super) struct Task {
    principal: (u64, u64),
    pub info: Option<InfoV1>,
    last_used: u64,
    last_probe: u64,
    pub evicted: bool,
    retiring: bool,
}

impl Task {
    pub fn frozen(&self) -> bool {
        self.info.is_some_and(|i| i.frozen != 0)
    }
    fn sample(&mut self, op: Control, name: &str, report: bool) -> bool {
        let (pid, token) = self.principal;
        let Ok(info) = rt::mobile_task(pid, token, op) else {
            return false;
        };
        if report {
            let _= rt::debug_write(alloc::format!(
                "[resource] app={name} op={op:?} pid={pid} frozen={} dispatches={} ticks={} wakeups={} anon={} shared={} gui={} free={} blockers={}\n",
                info.frozen,info.dispatches,info.cpu_ticks,info.wakeups,info.anonymous_pages,
                info.shared_pages,info.gui_pages,info.free_pages,info.blockers
            ).as_bytes());
        }
        self.info = Some(info);
        true
    }
}

impl Resources {
    pub fn retiring(&self) -> bool {
        self.tasks.iter().any(|t| t.retiring)
    }

    pub fn quiet(&self) -> bool {
        self.tasks
            .iter()
            .all(|t| t.principal.0 == 0 || t.frozen() && !t.retiring)
    }

    pub fn freeze_now(&mut self) {
        self.force = true;
        self.inspect = true;
        self.deadline = now() + 2_000_000_000;
    }
}

impl Shell {
    pub(super) fn safe_draft(&self) -> bool {
        let doc = &self.editor;
        !doc.dirty
            || (!self.draft_failed
                && self.draft_owned
                && self.draft.as_ref().is_some_and(|d| {
                    d.id == doc.id
                        && d.version == doc.version
                        && d.text == doc.text
                        && d.cursor == doc.cursor
                        && d.scroll == doc.scroll
                }))
    }

    // Run before posting any new events, including deferred updates to a
    // background preview and a close requested from the recent task list.
    pub(super) fn manage_tasks(&mut self, clients: &Clients, time: u64) {
        let check = time >= self.resources.next_check || self.resources.inspect;
        if check {
            self.resources.next_check = time + 1_000_000_000;
        }
        let mut oldest = None;
        let mut age = u64::MAX;
        let mut low = false;
        let mut expired = false;
        let safe = self.safe_draft();
        let resources = &mut self.resources;
        for (idx, doc) in [&self.editor, &self.reader].into_iter().enumerate() {
            let task = &mut resources.tasks[idx];
            let name = if idx == 0 { "notes" } else { "files" };
            let Some(client) = clients
                .iter()
                .find(|c| c.active && c.application == doc.application() as u16)
            else {
                if task.principal.0 != 0 {
                    *task = Task {
                        evicted: doc.evicted.is_some(),
                        ..Task::default()
                    };
                    self.redraw = true;
                }
                continue;
            };
            let principal = (client.pid, client.token);
            if task.principal != principal {
                *task = Task {
                    principal,
                    last_used: time,
                    ..Task::default()
                };
            }
            if task.retiring {
                continue;
            }
            let visible = if idx == 0 {
                matches!(self.page, Editor | Confirm)
            } else {
                self.page == Preview
            };
            let needed = visible || doc.waiting() || !doc.launched;
            if needed {
                task.last_used = time;
                if task.frozen()
                    && self
                        .owner
                        .is_some_and(|owner| mobile_store::session() == Ok(owner))
                {
                    task.sample(Control::Thaw, name, true);
                }
            } else if !task.frozen()
                && (resources.force || time.saturating_sub(task.last_used) >= GRACE)
                && self.op.is_none()
                && !self.store.busy()
                && client.pending_event_count == 0
                && time.saturating_sub(task.last_probe) >= 10_000_000
            {
                task.last_probe = time;
                if task.sample(Control::Freeze, name, true) {
                    self.redraw |= matches!(self.page, Power | Tasks);
                }
            }
            if check {
                if task.sample(Control::Inspect, name, resources.inspect) {
                    low |= task.info.is_some_and(|i| i.free_pages < PRESSURE_PAGES);
                }
            }
            if !needed && task.frozen() && (idx == 1 || safe) {
                let due = doc.expires != 0 && time >= doc.expires;
                if (due && !expired) || (due == expired && task.last_used < age) {
                    expired = due;
                    age = task.last_used;
                    oldest = Some(idx);
                }
            }
        }
        resources.inspect = false;
        if resources.force && (resources.quiet() || time >= resources.deadline) {
            resources.force = false;
            if !resources.quiet() {
                let _ = rt::debug_write(b"[resource] freeze deferred: outstanding work\n");
                self.power.message = "应用仍在处理请求";
            }
        }
        if !(resources.pressure || resources.expire || expired || low)
            || resources.force
            || self.op.is_some()
            || self.store.busy()
        {
            return;
        }
        let reason = if resources.expire || expired {
            "expiry"
        } else if low {
            "low-memory"
        } else {
            "pressure"
        };
        resources.pressure = false;
        resources.expire = false;
        // Drop allocations without recovery state first. Never evict a live
        // draft just because a checkpoint was requested.
        self.saved_text = String::new();
        if !matches!(self.page, Notes | Files | Picker) {
            self.ids = Vec::new();
        }
        let Some(idx) = oldest else {
            self.power.message = if safe {
                "没有可回收的后台任务"
            } else {
                "草稿未保存，已保留任务"
            };
            let _ = rt::debug_write(b"[resource] reclaim skipped: no safe candidate\n");
            return;
        };
        let task = &mut resources.tasks[idx];
        let doc = if idx == 0 {
            &mut self.editor
        } else {
            &mut self.reader
        };
        let name = if idx == 0 { "notes" } else { "files" };
        if !task.sample(Control::Reclaim, name, true) {
            self.power.message = "回收失败，请重试";
            return;
        }
        task.retiring = true;
        task.evicted = true;
        task.info = None;
        let _ = rt::debug_write(
            alloc::format!(
                "[resource] reclaimed app={name} reason={reason} id={} revision={} draft={}\n",
                doc.id,
                doc.version,
                doc.dirty
            )
            .as_bytes(),
        );
        doc.evict();
        self.power.message = if idx == 0 {
            "便签已回收，可重新打开"
        } else {
            "文件已回收，可重新打开"
        };
        self.redraw = true;
    }

    pub(super) fn rebuild(&mut self, app: Page) -> bool {
        let doc = if app == Notes {
            &self.editor
        } else {
            &self.reader
        };
        let Some(pos) = doc.evicted else { return false };
        let id = doc.id;
        self.go(app);
        if pos.drafted {
            if self.draft.as_ref().is_some_and(|d| d.id == id) {
                self.resume_draft();
            } else {
                self.notice = "草稿已变更，请重新选择";
            }
        } else if pos.version == 0 {
            self.open_editor(id, 0, String::new());
        } else {
            self.open_id(id);
        }
        true
    }
}
