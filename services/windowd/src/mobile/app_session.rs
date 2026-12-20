//! The shell owns user consent. Only init-registered clients can answer SDK
//! requests, and every reply must match the current window and sequence.
use super::*;
use filesystem::mobile as fs;
use gui::mobile as sdk;

#[derive(Default)]
pub(super) struct Session {
    pub principal: Option<(u64, u64)>,
    launching: bool,
    closing: bool,
    requested: bool,
    sequence: u32,
    awaiting: Option<u32>,
    deadline: u64,
    reply: Option<(u32, String, String, bool)>,
}

impl Session {
    pub fn launch(&mut self) {
        self.launching = true;
        self.deadline = now() + 6_000_000_000;
        self.requested = false;
    }

    pub fn stop(&mut self) {
        self.closing = true;
        self.awaiting = None;
        self.reply = None;
        self.launching = false;
        self.requested = false;
        self.deadline = now() + 3_000_000_000;
    }

    pub fn waiting(&self) -> bool {
        self.closing || self.launching || self.awaiting.is_some() || self.reply.is_some()
    }
}

impl Shell {
    pub(crate) fn receive(
        &mut self,
        index: usize,
        client: &DynamicClient,
        request: &Message,
    ) -> Status {
        if client.application == gui::Application::Editor as u16 {
            return self.editor.receive(index, client, request);
        }
        if client.application == gui::Application::Reader as u16 {
            return self.reader.receive(index, client, request);
        }
        if self.apps.application() as u16 != client.application || !self.page.in_app() {
            return Status::AccessDenied;
        }
        let session = &mut self.apps.session;
        let Some(op) = session.awaiting else {
            return Status::Invalid;
        };
        let [window, n, view, seq, result, reserved] = request.words;
        if session.principal != Some((client.token, client.pid))
            || window == 0
            || window != client.layers[0].window as u64
            || seq != session.sequence as u64
            || n > sdk::APP_DATA_BYTES as u64
            || view > sdk::APP_VIEW_BYTES as u64
            || reserved != 0
        {
            return Status::Invalid;
        }
        if let Ok(usage) = rt::mobile_task(
            client.pid,
            client.token,
            microsystem_abi::mobile_task::Operation::Inspect,
        ) {
            let _=rt::debug_write(alloc::format!(
                "[resource] app=managed slot={} pid={} dispatches={} ticks={} wakeups={} anon={} shared={} gui={}\n",
                self.apps.slot, client.pid, usage.dispatches,usage.cpu_ticks,usage.wakeups,
                usage.anonymous_pages, usage.shared_pages,usage.gui_pages).as_bytes());
        }
        let mut bytes = alloc::vec![0u8; (n + view) as usize];
        rt::fence();
        unsafe {
            core::ptr::copy_nonoverlapping(editor::payload(index), bytes.as_mut_ptr(), bytes.len());
        }
        let tail = bytes.split_off(n as usize);
        let (Ok(data), Ok(view)) = (String::from_utf8(bytes), String::from_utf8(tail)) else {
            return Status::Invalid;
        };
        session.awaiting = None;
        session.reply = Some((op, data, view, result == sdk::OK));
        Status::Ok
    }

    fn app_client(&self, clients: &Clients) -> Option<usize> {
        let app = self.apps.application() as u16;
        clients.iter().position(|c| {
            c.active
                && c.application == app
                && c.layers[0].window != 0
                && self
                    .apps
                    .session
                    .principal
                    .is_none_or(|id| id == (c.token, c.pid))
        })
    }

    pub(super) fn send_app_event(&mut self, clients: &mut Clients, op: u32, data: &str) {
        let Some(index) = self.app_client(clients) else {
            self.app_error(fs::APP_START, Status::NotFound);
            return;
        };
        let s = &mut self.apps.session;
        if s.principal.is_none() || s.waiting() || data.len() > sdk::APP_DATA_BYTES {
            self.app_error(fs::APP_START, Status::Invalid);
            return;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), editor::payload(index), data.len());
        }
        rt::fence();
        s.sequence = s.sequence.wrapping_add(1).max(1);
        let event = gui::Event {
            kind: gui::EventKind::MobileEdit as u16,
            window: clients[index].layers[0].window,
            words: [op, data.len() as u32, s.sequence, 0, 0, 0],
            flags: 0,
        };
        if let Err(err) = write_event(index, clients, event) {
            self.app_error(fs::APP_START, err);
            return;
        }
        s.awaiting = Some(op);
        s.deadline = now() + 5_000_000_000;
    }

    fn app_response(&mut self, op: u32, data: String, view: String, success: bool) {
        let _ = rt::debug_write(
            alloc::format!(
                "[managed] sdk={op} slot={} bytes={} ok={success}\n",
                self.apps.slot,
                data.len()
            )
            .as_bytes(),
        );
        self.redraw = true;
        if !success {
            if op == sdk::APP_START {
                self.app_error(fs::APP_START, Status::Invalid);
            } else {
                self.apps.status = "应用未接受这份数据";
            }
            return;
        }
        self.apps.preview_top = 0;
        if op == sdk::APP_EXPORT {
            if data.is_empty() || self.apps.grant == 0 || self.apps.mode != 2 {
                self.apps.status = "请先导入，再授权写回";
            } else {
                self.apps.outgoing = data;
                self.go(WriteBack);
            }
            return;
        }
        self.apps.view = view;
        self.apps.has_data = !data.is_empty();
        if op == sdk::APP_IMPORT {
            self.app_request(fs::APP_PRIVATE, data.len() as u64, 0, &data);
        } else if self.apps.trial {
            self.app_request(fs::APP_CONFIRM, data.len() as u64, 0, &data);
        } else {
            self.apps.status = "已打开";
        }
    }

    pub(super) fn service_apps(&mut self, desktop: &mut Desktop, clients: &mut Clients) {
        // A late registration cannot inherit a cancelled trial or the next launch.
        for i in 0..clients.len() {
            let c = &clients[i];
            if c.active
                && c.layers[0].window != 0
                && gui::Application::from_u64(c.application as u64)
                    .and_then(|app| app.managed_slot())
                    .is_some()
                && (!self.page.in_app() || self.app_client(clients) != Some(i))
                && !self.apps.session.closing
            {
                request_close(c.layers[0].window, desktop, clients);
            }
        }
        if self.op.is_some() || self.store.busy() {
            return;
        }
        if self.apps.session.closing {
            if self.apps.trial {
                self.apps.trial = false;
                self.app_request(fs::APP_ABORT, 0, 0, "");
                return;
            }
            if let Some(index) = self.app_client(clients) {
                if !self.apps.session.requested {
                    self.apps.session.requested = true;
                    request_close(clients[index].layers[0].window, desktop, clients);
                }
                if now() < self.apps.session.deadline {
                    return;
                }
            }
            self.apps.session = Session::default();
            self.redraw = true;
            return;
        }
        if !self.page.in_app() {
            return;
        }
        let time = now();
        if self.apps.grant != 0 && time >= self.apps.expires {
            self.apps.grant = 0;
            self.apps.status = "授权已到期";
            self.apps.outgoing.clear();
            self.focus = None;
            self.cancel_press = true;
            self.go(RunApp);
            self.redraw = true;
        }
        if self.apps.session.launching {
            if time >= self.apps.session.deadline {
                self.app_error(fs::APP_START, Status::TimedOut);
                self.redraw = true;
                return;
            }
            if !self.apps.session.requested {
                if !activate_application(self.apps.application(), desktop, clients) {
                    self.app_error(fs::APP_START, Status::Busy);
                    self.redraw = true;
                    return;
                }
                self.apps.session.requested = true;
            }
            if let Some(i) = self.app_client(clients) {
                self.apps.session.launching = false;
                self.apps.session.principal = Some((clients[i].token, clients[i].pid));
                self.app_request(fs::APP_START, 0, 0, "");
            }
            return;
        }
        if self.app_client(clients).is_none()
            || self.apps.session.awaiting.is_some() && time >= self.apps.session.deadline
        {
            self.app_error(fs::APP_START, Status::TimedOut);
            self.redraw = true;
            self.report = true;
            return;
        }
        if let Some((op, data, view, ok)) = self.apps.session.reply.take() {
            self.app_response(op, data, view, ok);
        }
    }
}
