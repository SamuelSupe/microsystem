//! All simulation controls use the same layout for drawing and input.
use super::*;
use power::{Action as A, Drill};

impl Screen {
    pub(in super::super) fn power_controls(&mut self, s: &Shell) {
        let fault = match s.power.drill {
            Drill::Normal => "故障演练",
            Drill::Interrupt => "挂起中断",
            Drill::Restore => "恢复异常",
            Drill::Expire => "会话到期",
        };
        let actions = [
            ("冻结后台", A::Freeze),
            ("回收一项", A::Reclaim),
            (
                if s.power.running() {
                    "停止同步"
                } else {
                    "模拟同步"
                },
                A::Transfer,
            ),
            (
                if s.power.jobs.online() {
                    "断开网络"
                } else {
                    "重新连接"
                },
                A::Network,
            ),
            ("重复投递", A::Repeat),
            (fault, A::Fault),
            ("熄屏", A::Off),
            ("休眠", A::Suspend),
        ];
        for (i, (text, a)) in actions.into_iter().enumerate() {
            let x = if s.wide { 412 } else { 16 };
            let y = if s.wide {
                94 + (i / 2) as i32 * 56
            } else {
                395 + (i / 2) as i32 * 68
            };
            let w = if s.wide { 180 } else { 158 };
            self.button(
                rect(
                    x + (i % 2) as i32 * (w + 12),
                    y,
                    w as u32,
                    if s.wide { 48 } else { 56 },
                ),
                text,
                Command::Energy(a),
            );
        }
    }
}

impl View<'_> {
    pub(super) fn power_control(&mut self, s: &Shell, r: gui::Rect, name: &str, a: A) {
        let (bg, fg) = match a {
            A::Suspend => (TEAL, WHITE),
            A::Off => (INK, WHITE),
            A::Transfer if s.power.running() => (0xffe5d9, 0x9f3929),
            A::Transfer => (LIGHT, TEAL),
            A::Fault if s.power.drill != Drill::Normal => (0xffe5d9, 0x9f3929),
            _ => (WHITE, INK),
        };
        self.c.round(r, 14, bg);
        self.center(
            r.x + r.width as i32 / 2,
            r.y + r.height as i32 / 2,
            name,
            fg,
        );
    }

    pub(super) fn power_page(&mut self, s: &Shell) {
        let wide = s.wide;
        let w = if wide { 368 } else { 328 };
        let top = if wide { 92 } else { 108 };
        let mid = if wide { 186 } else { 228 };
        self.large = false;
        self.c
            .round(rect(16, top, w, if wide { 86 } else { 104 }), 17, WHITE);
        for (i, task) in s.resources.tasks.iter().enumerate() {
            let y = top
                + if wide {
                    24 + i as i32 * 38
                } else {
                    29 + i as i32 * 46
                };
            let name = if i == 0 { "便签" } else { "文件" };
            let color = if task.frozen() { TEAL } else { SUB };
            self.c.round(
                rect(32, y - 5, 10, 10),
                5,
                if task.info.is_some() { color } else { 0xcbd5dd },
            );
            self.label(52, y, name, INK);
            let state = match task.info {
                Some(_) if task.frozen() => "冻结",
                Some(_) => "后台",
                None if task.evicted => "已回收",
                None => "未运行",
            };
            self.label(105, y, state, color);
            if let Some(info) = task.info {
                self.label(
                    178,
                    y,
                    &format!(
                        "{} 页  ·  {} 次",
                        info.anonymous_pages + info.shared_pages,
                        info.dispatches
                    ),
                    SUB,
                );
            }
        }
        self.c
            .round(rect(16, mid, w, if wide { 94 } else { 117 }), 17, INK);
        let online = s.power.jobs.online();
        self.label(32, mid + 23, "模拟同步", WHITE);
        self.label(
            w as i32 - 66,
            mid + 23,
            if online { "已连接" } else { "已离线" },
            if online { 0x93e5cc } else { 0xffcd91 },
        );
        let (detail, n) = if let Some(job) = s.power.jobs.latest() {
            let remaining = job.expires.saturating_sub(now()).div_ceil(1_000_000_000);
            let mark = if job.state.active() {
                format!("余 {remaining}s")
            } else {
                format!("{} 步", job.steps)
            };
            (
                format!(
                    "#{}  {}   {} KiB   {mark}",
                    job.id,
                    job.state.label(),
                    job.bytes / 1024
                ),
                job.bytes,
            )
        } else {
            ("24 KiB   ·   15 秒任务租期".into(), 0)
        };
        self.label(32, mid + if wide { 50 } else { 59 }, &detail, WHITE);
        let bar = mid + if wide { 72 } else { 89 };
        self.c.round(rect(32, bar, w - 32, 7), 3, 0x44556a);
        if n > 0 {
            self.c.round(
                rect(32, bar, (w - 32) * n / jobs::TOTAL_BYTES, 7),
                3,
                0x70dcca,
            );
        }
        self.center(
            if wide { 200 } else { 180 },
            if wide { 299 } else { 368 },
            if s.power.message.is_empty() {
                "资源按页计，调度按次计"
            } else {
                s.power.message
            },
            SUB,
        );
        if !wide {
            self.center(180, 682, "网络和设备电源均为模拟状态", SUB);
            self.center(180, 712, "熄屏或休眠后，轻触回到锁屏", SUB);
        }
    }
}
