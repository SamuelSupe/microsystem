//! The system draws package metadata, permission prompts and the selected
//! document. App-provided strings stay inside a separate, bounded preview.
use super::*;
use managed::Action as A;
use microui::Command;

impl Shell {
    pub(in super::super) fn preview_lines(&self) -> (Vec<(usize, &str)>, usize) {
        let text = if self.page == WriteBack {
            &self.apps.outgoing
        } else {
            &self.apps.view
        };
        let field = microui::Field {
            rect: rect(0, 0, 320, 0),
            large: self.large,
        };
        let rows = match (self.wide, self.large) {
            (false, false) => 4,
            (false, true) => 3,
            (true, false) => 2,
            (true, true) => 1,
        };
        (field.lines(text), rows)
    }
}

impl Screen {
    pub(in super::super) fn app_controls(&mut self, s: &Shell) {
        let p = &s.apps;
        let mut action = |i: i32, name: &str, command: A| {
            let r = if s.wide {
                rect(424, 92 + i * 56, 352, 48)
            } else {
                rect(16, 390 + i * 68, 328, 54)
            };
            self.button(r, name, Command::Managed(command));
        };
        match s.page {
            Catalog => {
                for (i, name) in ["摘录", "校阅"].iter().enumerate() {
                    let r = if s.wide {
                        rect(16 + i as i32 * 390, 142, 372, 110)
                    } else {
                        rect(16, 164 + i as i32 * 124, 328, 106)
                    };
                    self.button(r, *name, Command::Managed(A::SelectApp(1 + i as u32)));
                }
            }
            Details if p.version == 0 => action(0, "查看安装包", A::Inspect),
            Details => {
                action(0, "打开应用", A::Open);
                if p.version == 1 {
                    action(1, "检查更新", A::Inspect);
                }
                if p.previous != 0 {
                    action(1, "回滚到上一版", A::Undo);
                }
                action(2, "卸载应用", A::Remove);
            }
            Install => {
                action(
                    0,
                    if p.version == 0 {
                        "同意并安装"
                    } else {
                        "同意并更新"
                    },
                    A::Approve,
                );
                action(1, "取消", A::Deny);
            }
            Rollback => {
                action(0, "恢复版本和数据", A::Restore);
                action(1, "取消", A::Deny);
            }
            Uninstall => {
                action(0, "卸载并删除私有数据", A::Delete);
                action(1, "取消", A::Deny);
            }
            RunApp if !p.waiting() && s.op.is_none() => {
                if p.grant == 0 {
                    action(0, "选择文档", A::Pick);
                } else {
                    if p.mode == 2 {
                        action(0, "预览写回内容", A::Export);
                    } else {
                        action(0, "读入便签", A::Read);
                    }
                    action(1, "撤销授权", A::Revoke);
                }
            }
            Picker => {
                for (i, id) in s.ids.iter().skip(s.list_top).take(8).enumerate() {
                    self.button(
                        self.row(i),
                        format!("便签  {id:03}"),
                        Command::Managed(A::File(*id)),
                    );
                }
            }
            Consent => {
                action(0, "仅读取一次", A::Allow(1));
                action(1, "前台读取 · 5 分钟", A::Allow(3));
                if p.rights & 2 != 0 && p.has_data {
                    action(2, "仅写入一次", A::Allow(2));
                }
                action(3, "拒绝", A::Deny);
            }
            WriteBack => {
                action(0, "确认替换正文", A::Publish);
                action(1, "取消", A::Deny);
            }
            _ => {}
        }
    }
}

impl View<'_> {
    fn app_icon(&mut self, x: i32, y: i32, slot: u32) {
        let accent = if slot == 1 { 0xf9cf7f } else { 0xa1d9d1 };
        self.c.round(rect(x, y, 54, 54), 16, accent);
        if slot == 1 {
            for dx in [13, 29] {
                self.c.round(rect(x + dx, y + 16, 12, 14), 4, INK);
                for i in 0..9 {
                    self.c.fill(rect(x + dx + 7 - i / 2, y + 28 + i, 5, 1), INK);
                }
            }
        } else {
            for i in 0..10 {
                self.c.round(rect(x + 11 + i, y + 24 + i, 5, 5), 2, INK);
            }
            for i in 0..20 {
                self.c.round(rect(x + 20 + i, y + 33 - i, 5, 5), 2, INK);
            }
        }
    }

    pub(super) fn app_control(&mut self, s: &Shell, r: gui::Rect, name: &str, action: A) {
        let (x, y) = (r.x + r.width as i32 / 2, r.y + r.height as i32 / 2);
        match action {
            A::Browse => {
                self.c.round_alpha(r, 18, 0x142d46, 225);
                for i in 0..4 {
                    self.c.round(
                        rect(r.x + 24 + i % 2 * 13, y - 11 + i / 2 * 13, 10, 10),
                        3,
                        0x9ae2d6,
                    );
                }
                self.label(r.x + 66, y, name, WHITE);
                self.large = false;
                self.label(r.x + r.width as i32 - 88, y, "离线  >", 0xc1ece5);
            }
            A::SelectApp(slot) => {
                self.c.round(r, 18, WHITE);
                self.app_icon(r.x + 16, y - 27, slot);
                self.label(r.x + 88, y - 16, name, INK);
                self.large = false;
                self.label(
                    r.x + 88,
                    y + 16,
                    if slot == 1 {
                        "保留便签片段"
                    } else {
                        "字数统计与复核"
                    },
                    SUB,
                );
                self.center(r.x + r.width as i32 - 26, y, ">", TEAL);
            }
            _ => {
                let (bg, fg) = match action {
                    A::Delete | A::Remove | A::Revoke => (WHITE, 0xa23724),
                    A::Open
                    | A::Approve
                    | A::Pick
                    | A::Read
                    | A::Export
                    | A::Allow(1)
                    | A::Publish
                    | A::Restore => (TEAL, WHITE),
                    A::Inspect if s.apps.version == 0 => (TEAL, WHITE),
                    _ => (WHITE, INK),
                };
                self.c.round(r, 15, bg);
                if self.large && name.chars().count() * 27 > r.width as usize - 12 {
                    self.large = false;
                }
                self.center(x, y, name, fg);
            }
        }
    }

    fn app_preview(&mut self, s: &Shell, y: i32) {
        let (lines, rows) = s.preview_lines();
        let top = s.apps.preview_top.min(lines.len().saturating_sub(rows));
        self.large = s.large;
        let step = if self.large { 32 } else { 23 };
        for (i, (_, line)) in lines.iter().skip(top).take(rows).enumerate() {
            self.label(32, y + step * i as i32, line, INK);
        }
        self.large = false;
        if lines.len() > rows {
            self.c.text(
                CAPTION,
                265,
                y - 37,
                &format!("{}/{}", top + 1, lines.len()),
                SUB,
            );
        }
    }

    pub(super) fn app_page(&mut self, s: &Shell) {
        let p = &s.apps;
        let y = if s.wide { 100 } else { 118 };
        self.large = false;
        if s.page == Picker {
            if s.ids.is_empty() && s.op.is_none() {
                self.center(
                    s.size().0 / 2,
                    if s.wide { 170 } else { 300 },
                    "请先在便签中保存文档",
                    SUB,
                );
            }
            return;
        }
        if s.page == Catalog {
            self.label(22, y + 5, "离线应用库    /    Mica SDK 1", SUB);
            self.label(
                24,
                if s.wide { 280 } else { 454 },
                "安装前会核验签名并列出权限",
                TEAL,
            );
            if !p.status.is_empty() {
                self.label(24, if s.wide { 305 } else { 500 }, p.status, INK);
            }
            return;
        }
        self.c.round(
            rect(16, y - 10, 328, if s.wide { 183 } else { 222 }),
            18,
            WHITE,
        );
        self.app_icon(32, y + 6, p.slot);
        self.large = s.large;
        self.label(102, y + 20, p.name(), INK);
        self.large = false;
        let id = if p.slot == 1 {
            "org.microsystem.capture"
        } else {
            "org.microsystem.review"
        };
        self.c.text(CAPTION, 102, y + 39, id, SUB);
        let top = y + 86;
        match s.page {
            Details => {
                if p.version == 0 {
                    self.label(32, top, "尚未安装", INK);
                    self.label(32, top + 30, "来源  ·  企业离线包", SUB);
                } else {
                    self.label(
                        32,
                        top,
                        &format!("已安装  v{}    ·    数据格式 {}", p.version, p.schema),
                        TEAL,
                    );
                    self.label(32, top + 30, rights(p.rights), INK);
                    self.label(32, top + 60, "仅访问用户选择的单篇便签", SUB);
                }
            }
            Install => {
                if let Some(pkg) = &p.package {
                    self.label(
                        32,
                        top,
                        &format!("签名已验证    v{}  ·  SDK 1", pkg.version),
                        TEAL,
                    );
                    self.label(
                        32,
                        top + 30,
                        if pkg.rights & !p.rights & 2 != 0 {
                            "新增权限  ·  写入所选便签"
                        } else {
                            rights(pkg.rights)
                        },
                        INK,
                    );
                    self.label(32, top + 60, "仅访问单独授权的文档", SUB);
                    if !s.wide {
                        self.c.text(
                            CAPTION,
                            32,
                            top + 88,
                            &format!("SHA256   {:016x}", pkg.extra.swap_bytes()),
                            SUB,
                        );
                    }
                }
            }
            Rollback => {
                self.label(
                    32,
                    top,
                    &format!("恢复到 v{} 和当时的私有数据", p.previous),
                    INK,
                );
                self.label(32, top + 30, "更新后的应用记录会丢失", 0xa23724);
                self.label(32, top + 60, "已保存的便签保持原样", SUB);
            }
            Uninstall => {
                self.label(32, top, "移除应用并撤销授权", INK);
                self.label(32, top + 30, "私有记录和回滚版本将删除", 0xa23724);
                self.label(32, top + 60, "已保存的便签保持原样", SUB);
            }
            Consent => {
                self.label(32, top, &format!("申请访问便签 {:03}", p.file), TEAL);
                self.label(32, top + 30, "读入内容将保存到应用中", INK);
                self.label(32, top + 60, "离开或锁屏即失效，最长 5 分钟", SUB);
            }
            WriteBack => {
                self.label(
                    32,
                    top,
                    &format!("替换便签 {:03} 的全部正文", p.file),
                    0xa23724,
                );
                self.app_preview(s, top + 30);
            }
            RunApp => {
                let context = if p.grant != 0 {
                    format!(
                        "便签 {:03}   ·   {}",
                        p.file,
                        match p.mode {
                            1 => "读取一次",
                            2 => "写入一次",
                            _ => "前台读取",
                        }
                    )
                } else {
                    format!("v{}    ·    私有记录", p.version)
                };
                self.label(32, top, &context, TEAL);
                self.app_preview(s, top + 30);
            }
            _ => {}
        }
        let status = if s.op.is_some() || p.waiting() {
            "处理中…"
        } else {
            p.status
        };
        if !status.is_empty() {
            self.label(24, if s.wide { 286 } else { 359 }, status, SUB);
        }
    }
}

fn rights(bits: u64) -> &'static str {
    if bits & 2 == 0 {
        "权限  ·  读取所选便签"
    } else {
        "权限  ·  读写所选便签"
    }
}
