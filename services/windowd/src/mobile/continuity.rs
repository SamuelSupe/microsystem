//! Persistent draft and short-lived local notifications. Only a committed
//! document or draft generates a navigation target. No text goes in the queue.
use super::*;
use alloc::format;
use mobile_store::Draft;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Saved,
    Viewed,
    Draft,
    Expiring,
    Delivered,
}
#[derive(Clone, Copy)]
pub(super) struct Notification {
    owner: (u32, u32),
    pub app: Page,
    pub kind: Kind,
    id: u32,
}
impl Notification {
    pub fn title(&self) -> String {
        match self.kind {
            Kind::Delivered => format!("模拟同步 {} 已送达", self.id),
            Kind::Saved => format!("便签 {:03} 已保存", self.id),
            Kind::Viewed => format!("文件 {:03} 已预览", self.id),
            Kind::Draft => "便签草稿可继续编辑".into(),
            Kind::Expiring => if self.app == Files {
                "文件会话即将到期"
            } else {
                "便签会话即将到期"
            }
            .into(),
        }
    }
}
impl Shell {
    pub(super) fn notify(&mut self, app: Page, kind: Kind, id: u32) {
        if (app == Notes && self.mute_notes) || (app == Files && self.mute_files) {
            return;
        }
        let Ok(owner) = mobile_store::session() else {
            return;
        };
        self.notifications
            .retain(|n| n.owner == owner && (n.app != app || n.id != id));
        self.notifications.insert(
            0,
            Notification {
                owner,
                app,
                kind,
                id,
            },
        );
        self.notifications.truncate(5);
        if self.page == Panel {
            // A timer can reorder rows between pointer down and release, or
            // while Tab focus still refers to a previous notification.
            self.focus = None;
            self.cancel_press = true;
        }
    }
    pub fn warn_expiring(&mut self, time: u64) {
        for app in [Notes, Files] {
            let d = if app == Notes {
                &mut self.editor
            } else {
                &mut self.reader
            };
            if d.launched && !d.warned && time.saturating_add(300_000_000_000) >= d.expires {
                d.warned = true;
                let id = d.id;
                self.notify(app, Kind::Expiring, id);
                self.redraw = true;
            }
        }
    }
    pub fn follow_notification(&mut self, index: usize) {
        let Some(n) = self.notifications.get(index).copied() else {
            return;
        };
        if mobile_store::session() != Ok(n.owner) {
            self.notifications.clear();
            self.notice = "会话已更改";
            return;
        }
        if n.kind == Kind::Delivered {
            self.go(Power);
            return;
        }
        if n.kind == Kind::Draft {
            if self.editor.dirty && (!self.draft_owned || self.editor.id != n.id) {
                self.notice = "请先处理未保存的便签";
                return;
            }
            self.resume_draft();
            return;
        }
        if n.app == Notes && self.editor.dirty {
            if self.editor.id == n.id {
                self.go(Editor);
                self.type_here();
            } else {
                self.notice = "请先处理未保存的便签";
            }
            return;
        }
        // Re-open by ID through the ordinary MFS read path. A cached filename
        // or an old notification is never sufficient authorization.
        self.go(n.app);
        self.open_id(n.id);
    }
    pub fn open_id(&mut self, id: u32) {
        let result = self.store.read(id);
        self.start(
            if self.page == Notes {
                Operation::Edit
            } else {
                Operation::Preview
            },
            result,
        );
    }
    pub fn checkpoint(&mut self) {
        if !self.editor.dirty || self.op.is_some() {
            return;
        }
        if (self.draft.is_some() && !self.draft_owned) || self.draft_unreadable {
            self.draft_failed = true;
            self.notice = "已有草稿，请先保存正文";
            return;
        }
        let draft = Draft {
            id: self.editor.id,
            version: self.editor.version,
            text: self.editor.text.clone(),
            cursor: self.editor.cursor,
            scroll: self.editor.scroll,
        };
        if self.draft.as_ref() == Some(&draft) {
            self.notify(Notes, Kind::Draft, draft.id);
            return;
        }
        let result = self.store.save_draft(&draft);
        self.pending_draft = Some(draft);
        self.start(Operation::Checkpoint, result);
    }
    pub fn resume_draft(&mut self) {
        if self.editor.dirty {
            if self.draft_owned || self.draft_failed {
                self.go(Editor);
                self.type_here();
            } else {
                self.notice = "请先保存正在编辑的便签";
            }
            return;
        }
        let Some(d) = &self.draft else {
            self.notice = "草稿不可用";
            return;
        };
        let result = self.store.read(d.id);
        self.start(Operation::CheckDraft, result);
    }
    pub fn checked_draft(&mut self, current: Option<(u64, &str)>) {
        if !matches!(self.page, Home | Panel | Notes) {
            return;
        }
        let Some(d) = &self.draft else { return };
        let version = current.map_or(0, |(v, _)| v);
        if version == d.version {
            self.restore_draft(d.id, d.version);
        } else if current
            .is_some_and(|(v, text)| d.version.checked_add(1) == Some(v) && text == d.text)
        {
            // A crash after publishing the note but before clearing its draft.
            let (id, text) = (d.id, d.text.clone());
            self.open_editor(id, version, text);
            self.remove_draft(Operation::Clear);
        } else {
            self.go(Conflict);
        }
    }
    pub fn restore_draft(&mut self, id: u32, version: u64) {
        let Some(d) = &self.draft else { return };
        let (cursor, scroll, text) = (d.cursor, d.scroll, d.text.clone());
        self.open_editor(id, version, text);
        self.editor.restore = Some(cursor);
        self.editor.scroll = scroll;
        self.editor.dirty = true;
        self.draft_owned = true;
        self.type_here();
        let _ = rt::debug_write(b"[mobile] draft restored\n");
    }
    pub(super) fn remove_draft(&mut self, op: Operation) {
        let result = self.store.clear_draft();
        self.start(op, result);
    }
    pub fn open_preview(&mut self, id: u32, version: u64, text: &str) {
        let mut n = text.len().min(4096);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        self.truncated = n < text.len();
        let top = if id == self.reader.id {
            self.reader.scroll
        } else {
            0
        };
        self.reader.open(id, version, text[..n].into());
        self.reader.scroll = top;
    }
}
