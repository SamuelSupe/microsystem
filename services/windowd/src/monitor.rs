use super::paint::*;
use alloc::format;
use microsystem_abi::{
    Message, boot_cap,
    gui::{MonitorSample, Operation, Rect},
    protocol,
};

const HISTORY: usize = 28;
const INK: u32 = 0x172a44;
const MUTED: u32 = 0x586b85;
const BLUE: u32 = 0x2464da;

#[derive(Default)]
pub struct Monitor {
    sample: Option<MonitorSample>,
    previous_ns: u64,
    rates: [u64; HISTORY],
    count: usize,
}

fn heap_gauge(sample: MonitorSample, width: u32) -> (u64, u32) {
    let used = sample.heap_used.min(sample.heap_total);
    (
        used.saturating_mul(100) / sample.heap_total,
        (used.saturating_mul(width as u64) / sample.heap_total) as u32,
    )
}

impl Monitor {
    pub fn update(&mut self, now: u64, panel: Rect) -> Option<Rect> {
        let request = Message::new(protocol::GUI, Operation::MonitorSample as u16);
        let mut reply = Message::new(0, 0);
        let result = microsystem_user_rt::ipc_call(
            boot_cap::GUI_MONITOR_EVENTS,
            &request,
            &mut reply,
            now.saturating_add(100_000_000),
        );
        let sample = if result.is_ok()
            && reply.protocol == protocol::GUI
            && reply.opcode == request.opcode
        {
            MonitorSample::decode(reply.words)
        } else {
            None
        };
        let elapsed = now.saturating_sub(self.previous_ns);
        // A late sample is not zero activity. Keep the last good reading
        // briefly and calculate the next rate over the full elapsed interval.
        if sample.is_none() && (self.sample.is_none() || elapsed < 3_000_000_000) {
            return None;
        }
        // Leave the rounded edges untouched if text fits inside the margins.
        let mut damage = panel;
        if panel.width >= 256 {
            damage.x += 14;
            damage.width -= 28;
        }
        // Compare the displayed gauge. Compact layouts also show thread
        // counts in the upper section, so those require a full update.
        if let (Some(old), Some(new)) = (self.sample, sample)
            && panel.height >= 222
            && old.free_frames == new.free_frames
            && old.cpu_count == new.cpu_count
            && heap_gauge(old, panel.width - 36) == heap_gauge(new, panel.width - 36)
        {
            damage.y += 118;
            damage.height -= 118;
        }
        if let (Some(old), Some(new)) = (self.sample, sample)
            && elapsed > 0
            && elapsed <= 3_000_000_000
            && new.ipc_calls >= old.ipc_calls
        {
            self.rates.rotate_left(1);
            self.rates[HISTORY - 1] =
                (new.ipc_calls - old.ipc_calls).saturating_mul(1_000_000_000) / elapsed;
            self.count = (self.count + 1).min(HISTORY);
        } else {
            self.count = 0;
        }
        self.previous_ns = now;
        self.sample = sample;
        Some(damage)
    }

    pub fn draw(&self, c: &mut Canvas, r: Rect) {
        let Some(sample) = self.sample else {
            c.centered(
                BODY,
                r.x + r.width as i32 / 2,
                r.y + 22,
                "Waiting for monitor",
                MUTED,
            );
            return;
        };
        let left = r.x + 18;
        let right = r.x + r.width as i32 - 18;
        let width = (right - left) as u32;
        let top = r.y + 14;
        let memory = sample.free_frames as u64 * 4;
        let mb = format!("{}.{:01} MiB", memory / 1024, (memory % 1024) * 10 / 1024);
        let threads = format!("{} ready    {} waiting", sample.runnable, sample.blocked);
        let (percentage, fill_width) = heap_gauge(sample, width);
        c.text(CAPTION, left, top, "Free memory", MUTED);
        c.text(NUMBER, left, top + 17, &mb, INK);
        if width > 205 {
            let label = format!("{} CPUs", sample.cpu_count);
            let chip = rect(right - 76, top + 5, 76, 26);
            c.round(chip, 13, 0xe0f5ed);
            c.round(rect(chip.x + 10, chip.y + 10, 7, 7), 4, 0x108460);
            c.text(CAPTION, chip.x + 23, chip.y + 5, &label, 0x10694e);
        }
        if r.height < 134 {
            c.text(CAPTION, left, top + 48, &threads, MUTED);
            return;
        }
        let heap = format!("{}%", percentage);
        c.text(LABEL, left, top + 56, "Kernel heap", INK);
        c.text(LABEL, right - LABEL.width(&heap), top + 56, &heap, BLUE);
        let bar = rect(left, top + 83, width, 7);
        c.round(bar, 4, 0xe3ebf7);
        c.round(
            Rect {
                width: fill_width,
                ..bar
            },
            4,
            BLUE,
        );
        if r.height < 222 {
            c.text(CAPTION, left, top + 102, &threads, MUTED);
            return;
        }
        let rate = if self.count == 0 {
            format!("{} total", sample.ipc_calls)
        } else {
            format!("{}/s", self.rates[HISTORY - 1])
        };
        let label = if width < 216 { "IPC" } else { "IPC calls" };
        c.text(LABEL, left, top + 114, label, INK);
        c.text(LABEL, right - LABEL.width(&rate), top + 114, &rate, BLUE);
        let chart = rect(left, top + 143, width, r.height.saturating_sub(250).max(24));
        self.chart(c, chart);
        let y = chart.y + chart.height as i32 + 14;
        c.fill(rect(left, y, width, 1), 0xe3e9f2);
        if width >= 210 && r.height >= 250 {
            for (y, label, value) in [
                (y + 11, "Threads", threads),
                (y + 37, "Interrupts", format!("{}", sample.irq_count)),
            ] {
                c.text(BODY, left, y, label, MUTED);
                c.text(LABEL, right - LABEL.width(&value), y, &value, INK);
            }
        } else {
            c.text(CAPTION, left, y + 7, &threads, MUTED);
        }
    }

    fn chart(&self, c: &mut Canvas, r: Rect) {
        if microsystem_gui::damage::intersect_rect(c.clip, r).is_none() {
            return;
        }
        c.round(r, 7, 0xf1f6ff);
        for i in 1..4 {
            c.fill(
                rect(r.x, r.y + (i * r.height / 4) as i32, r.width, 1),
                0xe0eafa,
            );
        }
        let data = &self.rates[HISTORY - self.count..];
        if data.is_empty() {
            c.centered(
                CAPTION,
                r.x + r.width as i32 / 2,
                r.y + (r.height as i32 - 16) / 2,
                "Sampling...",
                MUTED,
            );
            return;
        }
        let ceiling = data.iter().copied().max().unwrap_or(0).max(1);
        let base = r.y + r.height as i32 - 5;
        let point = |i: usize| {
            let x = r.x
                + 5
                + ((r.width as usize - 10) * (HISTORY - data.len() + i) / (HISTORY - 1)) as i32;
            let y = base - ((r.height - 12) as u64 * data[i] / ceiling) as i32;
            (x, y)
        };
        let mut a = point(0);
        for i in 1..data.len() {
            let b = point(i);
            for x in a.0..b.0 {
                let y = a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
                c.fill(rect(x, y, 1, (base - y + 2) as u32), 0xd2e4ff);
            }
            c.line(a, b, BLUE, 2);
            a = b;
        }
        c.round(rect(a.0 - 4, a.1 - 4, 8, 8), 4, 0xffffff);
        c.round(rect(a.0 - 3, a.1 - 3, 6, 6), 3, BLUE);
    }
}
