//! Policy and navigation live in the shell. A Mica program can only answer a
//! specific outstanding event. It never supplies a document number or handle.
use super::*;
use app_session::Session;
use filesystem::mobile::*;
use mobile_store::AppReply;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Browse,
    SelectApp(u32),
    Inspect,
    Approve,
    Undo,
    Restore,
    Remove,
    Delete,
    Open,
    Pick,
    File(u32),
    Allow(u64),
    Deny,
    Revoke,
    Read,
    Export,
    Publish,
}

impl Page {
    pub(super) fn in_app(self) -> bool {
        matches!(self, RunApp | Picker | Consent | WriteBack)
    }
}

#[derive(Default)]
pub(super) struct Platform {
    pub slot: u32,
    pub version: u64,
    pub schema: u64,
    pub rights: u64,
    pub previous: u64,
    pub package: Option<AppReply>,
    pub session: Session,
    pub file: u32,
    pub grant: u64,
    pub mode: u64,
    pub expires: u64,
    pub trial: bool,
    pub has_data: bool,
    pub view: String,
    pub outgoing: String,
    pub preview_top: usize,
    pending_write: Option<(u32, String)>,
    pub status: &'static str,
}

impl Platform {
    pub fn waiting(&self) -> bool {
        self.session.waiting()
    }

    pub fn name(&self) -> &'static str {
        if self.slot == 1 { "摘录" } else { "校阅" }
    }

    pub fn application(&self) -> gui::Application {
        if self.slot == 1 {
            gui::Application::Capture
        } else {
            gui::Application::Review
        }
    }

    pub fn finish(&mut self) {
        self.session.stop();
        self.grant = 0;
        self.mode = 0;
        self.file = 0;
        self.has_data = false;
        self.view.clear();
        self.preview_top = 0;
        self.outgoing.clear();
    }
}

impl Shell {
    pub(super) fn app_request(&mut self, code: u16, param: u64, aux: u64, text: &str) {
        let auth = self.apps.session.principal.unwrap_or_default();
        let result = self.store.app(code, self.apps.slot, auth, param, aux, text);
        self.start(Operation::App(code), result);
    }

    pub(super) fn app_action(&mut self, action: Action, clients: &mut Clients) {
        use Action::*;
        self.apps.status = "";
        match action {
            Browse => self.go(Catalog),
            SelectApp(slot) => {
                self.apps = Platform {
                    slot,
                    ..Platform::default()
                };
                self.app_request(APP_INFO, 0, 0, "");
            }
            Inspect => self.app_request(
                APP_INSPECT,
                if self.apps.version == 0 { 1 } else { 2 },
                0,
                "",
            ),
            Approve => {
                if let Some(package) = &self.apps.package {
                    self.app_request(
                        APP_STAGE,
                        if self.apps.version == 0 { 1 } else { 2 },
                        package.rights,
                        "",
                    );
                }
            }
            Undo => self.go(Rollback),
            Restore => self.app_request(APP_ROLLBACK, 0, 0, ""),
            Remove => self.go(Uninstall),
            Delete => self.app_request(APP_UNINSTALL, 0, 0, ""),
            Open => self.launch_app(false),
            Pick => {
                self.list_top = 0;
                self.ids.clear();
                self.go(Picker);
                let result = self.store.list();
                self.start(Operation::List, result);
            }
            File(id) => {
                self.apps.file = id;
                self.go(Consent);
            }
            Allow(mode) => {
                if mode == 2 && self.has_unsaved_note() {
                    self.apps.status = "请先处理这篇便签的草稿";
                    return;
                }
                self.apps.mode = mode;
                self.app_request(APP_GRANT, self.apps.file as u64, mode, "");
            }
            Deny if matches!(self.page, Install | Rollback | Uninstall) => self.go(Details),
            Deny if self.page == WriteBack => self.app_request(APP_REVOKE, 0, 0, ""),
            Deny => {
                self.apps.status = "未授予文档权限";
                self.go(RunApp);
            }
            Revoke => self.app_request(APP_REVOKE, 0, 0, ""),
            Read => self.app_request(APP_READ, self.apps.grant, 0, ""),
            Export => self.send_app_event(clients, gui::mobile::APP_EXPORT, ""),
            Publish => {
                let data = core::mem::take(&mut self.apps.outgoing);
                self.apps.pending_write = Some((self.apps.file, data.clone()));
                self.app_request(APP_WRITE, self.apps.grant, data.len() as u64, &data);
            }
        }
    }

    fn has_unsaved_note(&self) -> bool {
        (self.editor.id == self.apps.file && self.editor.dirty)
            || self.draft.as_ref().is_some_and(|d| d.id == self.apps.file)
            || self.draft_unreadable
    }

    pub(super) fn launch_app(&mut self, trial: bool) {
        self.apps.trial = trial;
        self.apps.session.launch();
        self.apps.status = if trial {
            "正在试运行"
        } else {
            "正在打开"
        };
        self.go(RunApp);
    }

    pub(super) fn app_error(&mut self, code: u16, err: Status) {
        let _ = rt::debug_write(
            alloc::format!("[managed] failed op={code} status={}\n", err as i32).as_bytes(),
        );
        self.apps.pending_write = None;
        if !matches!(
            self.page,
            Catalog | Details | Install | Rollback | Uninstall
        ) && !self.page.in_app()
        {
            return;
        }
        if matches!(
            code,
            APP_START | APP_CONFIRM | APP_PRIVATE | APP_STAGE | APP_ROLLBACK
        ) {
            self.go(Details);
        } else if matches!(code, APP_READ | APP_WRITE | APP_GRANT | APP_REVOKE) {
            self.apps.grant = 0;
            self.apps.mode = 0;
            self.apps.outgoing.clear();
            self.go(RunApp);
        }
        self.apps.status = match err {
            Status::Busy if code == APP_WRITE => "正文已更新，请重新选择",
            Status::AccessDenied | Status::Corrupt if code == APP_INSPECT || code == APP_STAGE => {
                "签名或来源验证失败"
            }
            Status::NoSpace if matches!(code, APP_READ | APP_GRANT) => "文档超过 4 KiB",
            Status::AccessDenied if code == APP_READ || code == APP_WRITE => {
                "授权已失效，请重新选择"
            }
            Status::NotFound => "未找到应用包或文档",
            Status::NotSupported => "应用包与设备不兼容",
            Status::NoSpace => "存储空间或配额不足",
            Status::Busy => "当前版本不可用，请重试",
            Status::TimedOut | Status::Io => "结果待核对，请重新打开",
            _ => "操作未完成，请重试",
        };
        if matches!(code, APP_CONFIRM | APP_START) {
            self.apps.status = "启动未确认，请检查版本";
        }
    }

    pub(super) fn app_reply(&mut self, code: u16, reply: AppReply, clients: &mut Clients) {
        let _ = rt::debug_write(
            alloc::format!(
                "[managed] slot={} op={code} version={} rights={} schema={}\n",
                self.apps.slot,
                reply.version,
                reply.rights,
                reply.schema
            )
            .as_bytes(),
        );
        let visible = self.page.in_app();
        // A late response cannot bring back an app after a lock or Home.
        match code {
            APP_INFO if self.page == Catalog => {
                self.apps.version = reply.version;
                self.apps.rights = reply.rights;
                self.apps.schema = reply.schema;
                self.apps.previous = reply.extra;
                self.go(Details);
            }
            APP_INSPECT if self.page == Details => {
                self.apps.package = Some(reply);
                self.go(Install);
            }
            APP_STAGE | APP_ROLLBACK => {
                if matches!(self.page, Install | Rollback) {
                    self.launch_app(true);
                } else {
                    self.app_request(APP_ABORT, 0, 0, "");
                }
            }
            APP_UNINSTALL if self.page == Uninstall => {
                self.apps.version = 0;
                self.apps.previous = 0;
                self.apps.rights = 0;
                self.apps.schema = 0;
                self.apps.package = None;
                self.apps.status = "已卸载，用户文档已保留";
                self.go(Details);
            }
            APP_START if visible => {
                if self.apps.trial != (reply.extra == 1)
                    || (!self.apps.trial && self.apps.version != reply.version)
                {
                    self.app_error(code, Status::Corrupt);
                    return;
                }
                self.send_app_event(clients, gui::mobile::APP_START, &reply.text);
            }
            APP_CONFIRM => {
                self.apps.trial = false;
                self.apps.version = reply.version;
                self.apps.rights = reply.rights;
                self.apps.schema = reply.schema;
                self.apps.previous = reply.extra;
                self.apps.package = None;
                self.apps.status = "版本与数据已确认";
            }
            APP_PRIVATE if visible => self.apps.status = "已保存到应用私有空间",
            APP_GRANT if visible && reply.extra != 0 => {
                self.apps.grant = reply.extra;
                self.apps.expires = now().saturating_add(300_000_000_000);
                self.apps.status = "已授权，仅限此文档";
                self.go(RunApp);
            }
            APP_REVOKE if visible => {
                self.apps.grant = 0;
                self.apps.mode = 0;
                self.apps.outgoing.clear();
                self.apps.status = "已撤销文档访问";
                self.go(RunApp);
            }
            APP_READ if visible => {
                if self.apps.mode == 1 {
                    self.apps.grant = 0;
                }
                self.send_app_event(clients, gui::mobile::APP_IMPORT, &reply.text);
            }
            APP_WRITE => {
                let Some((id, text)) = self.apps.pending_write.take() else {
                    return;
                };
                // Keep the two bundled sessions coherent with the committed revision.
                if self.editor.id == id && !self.editor.dirty && self.editor.launched {
                    self.editor.open(id, reply.extra, text.clone());
                }
                if self.reader.id == id && self.reader.launched {
                    self.open_preview(id, reply.extra, &text);
                }
                self.apps.grant = 0;
                self.apps.status = "已写回，一次授权已结束";
                if visible {
                    self.go(RunApp);
                }
            }
            _ => {}
        }
    }
}
