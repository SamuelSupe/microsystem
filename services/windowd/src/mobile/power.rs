//! Virtual suspend coordinates the real storage barrier, input gate and
//! display. No board power rails or CPU sleep instructions are emulated.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Freeze,
    Reclaim,
    Transfer,
    Network,
    Repeat,
    Fault,
    Off,
    Suspend,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Drill {
    #[default]
    Normal,
    Interrupt,
    Restore,
    Expire,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Mode {
    #[default]
    Awake,
    Syncing,
    Preparing,
    Off,
    Sleeping,
}

#[derive(Default)]
pub(super) struct PowerState {
    mode: Mode,
    pub drill: Drill,
    pub message: &'static str,
    pub jobs: jobs::Jobs,
    pub work_ns: u64,
    pub blanked: bool,
    deadline: u64,
    pub last_input: u64,
    refresh: u64,
}

impl PowerState {
    pub fn preparing(&self) -> bool {
        matches!(self.mode, Mode::Preparing | Mode::Syncing)
    }
    pub fn dark(&self) -> bool {
        matches!(self.mode, Mode::Off | Mode::Sleeping)
    }
    pub fn screen(&self) -> Option<&'static str> {
        match self.mode {
            Mode::Sleeping => Some("suspended"),
            Mode::Off => Some("off"),
            _ => None,
        }
    }
    pub fn running(&self) -> bool {
        self.jobs.latest().is_some_and(|job| job.state.active())
    }
    pub fn poll_ns(&self, time: u64) -> u64 {
        if self.dark() {
            40_000_000
        } else if time.saturating_sub(self.last_input) > 2_000_000_000 {
            12_000_000
        } else {
            IDLE_POLL_NS
        }
    }
}

impl Shell {
    pub(super) fn energy_action(&mut self, action: Action) {
        use Action::*;
        self.power.message = "";
        let time = now();
        match action {
            Off => {
                self.go(Lock);
                self.resources.freeze_now();
                self.power.mode = Mode::Off;
                self.power.blanked = false;
                let _ = rt::debug_write(b"[power] display=off jobs=leased\n");
            }
            Suspend => {
                if !self.safe_draft() || self.draft_unreadable || self.store.busy() {
                    self.power.message = "有未保存内容，无法休眠";
                    let _ = rt::debug_write(b"[power] blocked=checkpoint\n");
                    return;
                }
                self.resources.freeze_now();
                self.power.mode = Mode::Preparing;
                self.power.deadline = time + 3_000_000_000;
                self.power.message = "正在准备，轻触可取消";
                let _ = rt::debug_write(b"[power] prepare input=gate transport=paused\n");
            }
            Freeze => {
                self.resources.freeze_now();
                self.power.message = "已请求冻结后台任务";
            }
            Reclaim => {
                self.resources.freeze_now();
                if self.power.drill == Drill::Expire {
                    self.resources.expire = true;
                    self.power.drill = Drill::Normal;
                } else {
                    self.resources.pressure = true;
                }
            }
            Transfer if self.power.running() => {
                if let Some(job) = self.power.jobs.latest()
                    && self.power.jobs.stop(job.id)
                {
                    self.power.message = "已停止，未完成数据已清除";
                    let _ = rt::debug_write(
                        alloc::format!("[jobs] stopped id={}\n", job.id).as_bytes(),
                    );
                }
            }
            Transfer => {
                if let Some(id) = self.power.jobs.start(time) {
                    self.power.work_ns = 0;
                    self.power.message = "任务租期 15 秒";
                    let _ = rt::debug_write(
                        alloc::format!("[jobs] started id={id} lease=15\n").as_bytes(),
                    );
                } else {
                    self.power.message = "队列繁忙，请稍后重试";
                }
            }
            Network => {
                let online = !self.power.jobs.online();
                self.power.jobs.set_online(online);
                self.power.message = if online {
                    "模拟网络已连接"
                } else {
                    "模拟网络已断开"
                };
                let _ = rt::debug_write(alloc::format!("[jobs] online={online}\n").as_bytes());
            }
            Repeat => {
                if let Some(job) = self.power.jobs.latest() {
                    let accepted = self.power.jobs.deliver(job.id, time);
                    self.power.message = if accepted {
                        "已接收"
                    } else {
                        "重复任务，未再次执行"
                    };
                    let _ = rt::debug_write(
                        alloc::format!("[jobs] repeated id={} accepted={accepted}\n", job.id)
                            .as_bytes(),
                    );
                } else {
                    self.power.message = "请先启动模拟同步";
                }
            }
            Fault => {
                self.power.drill = match self.power.drill {
                    Drill::Normal => Drill::Interrupt,
                    Drill::Interrupt => Drill::Restore,
                    Drill::Restore => Drill::Expire,
                    Drill::Expire => Drill::Normal,
                };
                self.power.message = match self.power.drill {
                    Drill::Normal => "故障演练已关闭",
                    Drill::Interrupt => "下次休眠将模拟挂起中断",
                    Drill::Restore => "下次唤醒将模拟设备恢复失败",
                    Drill::Expire => "点回收可模拟后台会话到期",
                };
            }
        }
    }

    pub(super) fn cancel_suspend(&mut self) {
        self.power.mode = Mode::Awake;
        self.power.message = "休眠已取消";
        self.redraw = true;
        self.report = true;
        let _ = rt::debug_write(b"[power] suspend=cancelled devices=active\n");
    }

    pub(super) fn finish_sync(&mut self, ok: bool) {
        // The user may have cancelled while the storage barrier was in flight.
        if self.power.mode != Mode::Syncing {
            return;
        }
        self.report = true;
        if !ok || self.power.drill == Drill::Interrupt {
            self.cancel_suspend();
            self.power.drill = Drill::Normal;
            self.power.message = if ok {
                "模拟挂起中断，已恢复"
            } else {
                "存储同步失败，已取消休眠"
            };
            let _ = rt::debug_write(if ok {
                b"[power] suspend=interrupted transport=restored\n"
            } else {
                b"[power] suspend=failed device=storage\n"
            });
            return;
        }
        self.go(Lock);
        self.power.mode = Mode::Sleeping;
        self.power.blanked = false;
        let _ = rt::debug_write(b"[power] suspended sync=ok devices=transport,storage,display\n");
    }

    pub(super) fn wake_screen(&mut self, source: &str) {
        let start = now();
        let failed = self.power.mode == Mode::Sleeping && self.power.drill == Drill::Restore;
        if failed {
            // Fail the virtual transport closed. Pending deliveries use the
            // same retry policy as an explicit network disconnect.
            self.power.jobs.set_online(false);
            self.power.drill = Drill::Normal;
            self.power.message = "恢复失败，模拟网络已离线";
            let _ = rt::debug_write(b"[power] resume failed=transport fallback=offline\n");
        }
        self.power.mode = Mode::Awake;
        self.power.blanked = false;
        self.shift_pressed = false;
        self.cancel_press = true;
        self.go(Lock);
        self.redraw = true;
        self.report = true;
        let _=rt::debug_write(alloc::format!(
            "[power] wake={source} devices=display,storage,transport locked=true degraded={failed} prepare_ns={} revision={}\n",
            now().saturating_sub(start),self.editor.version).as_bytes());
    }

    pub(super) fn power_tick(&mut self, time: u64) {
        if self.power.preparing() {
            if time >= self.power.deadline {
                self.cancel_suspend();
                self.power.message = "设备忙，休眠已取消";
                let _ = rt::debug_write(b"[power] blocked=deadline\n");
            } else if self.power.mode == Mode::Preparing
                && self.resources.quiet()
                && !self.apps.waiting()
                && self.op.is_none()
                && !self.store.busy()
            {
                self.power.mode = Mode::Syncing;
                let result = self.store.suspend_sync();
                self.start(Operation::Sync, result);
            }
            return;
        }
        if self.power.mode == Mode::Sleeping || self.owner.is_none() {
            return;
        }
        if self.power.jobs.next_wake().is_some_and(|due| due <= time) {
            let start = now();
            if let Some(event) = self.power.jobs.tick(time) {
                let id = event.id();
                self.power.work_ns += now().saturating_sub(start);
                let received = self.power.jobs.received(id).map_or(0, |b| b.len());
                let _ = rt::debug_write(
                    alloc::format!(
                        "[jobs] event={event:?} received={received} work_ns={}\n",
                        self.power.work_ns
                    )
                    .as_bytes(),
                );
                if self.page == Power && !self.power.running() {
                    // A held "stop" must not start the next transfer on release.
                    self.cancel_press = true;
                    self.focus = None;
                }
                if matches!(event, jobs::Event::Completed(_)) {
                    self.notify(Power, Kind::Delivered, id);
                    self.power.message = "模拟日志已送达";
                }
                if matches!(event, jobs::Event::Failed(_) | jobs::Event::Expired(_)) {
                    self.power.message = "任务已结束，未提交数据";
                }
                self.redraw |= matches!(self.page, Power | Panel | Home);
                self.power.refresh = time + 1_000_000_000;
            }
        }
        if self.page == Power && self.power.running() && time >= self.power.refresh {
            self.redraw = true;
            self.power.refresh = time + 1_000_000_000;
        }
    }
}
