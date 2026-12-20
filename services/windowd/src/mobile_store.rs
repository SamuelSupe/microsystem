//! Nonblocking mobile document broker. The text being saved is a snapshot, so
//! later keystrokes cannot change the content of a partially submitted write.
use alloc::{string::String, vec::Vec};
use microsystem_abi::{Message, Status, boot_cap, filesystem::mobile::*, protocol};
use microsystem_user_rt as rt;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Draft {
    pub id: u32,
    pub version: u64,
    pub cursor: usize,
    pub scroll: usize,
    pub text: String,
}

pub struct AppReply {
    pub version: u64,
    pub rights: u64,
    pub schema: u64,
    pub extra: u64,
    pub text: String,
}

pub enum Event {
    Synced,
    App(AppReply),
    List(Vec<u32>),
    Read {
        id: u32,
        version: u64,
        text: String,
    },
    Saved {
        id: u32,
        version: u64,
    },
    Draft(Option<Draft>),
    DraftSaved,
    DraftCleared,
    Preferences {
        chinese: bool,
        reduced_motion: bool,
        buttons: bool,
        large_text: bool,
        mute_notes: bool,
        mute_files: bool,
    },
}

pub(super) fn session() -> Result<(u32, u32), Status> {
    let snapshot =
        unsafe { microsystem_identity::read_shared(microsystem_abi::identity::SNAPSHOT_VA) }?;
    let user = snapshot.mobile_user()?;
    Ok((user.uid, user.epoch))
}

pub struct Store {
    request: Option<Pending>,
    draining: bool,
}

struct Pending {
    message: Message,
    bytes: Vec<u8>,
    sent: bool,
    deadline: u64,
}

impl Store {
    pub const fn new() -> Self {
        Self {
            request: None,
            draining: false,
        }
    }

    pub fn busy(&self) -> bool {
        self.request.is_some() || self.draining
    }

    pub fn list(&mut self) -> Result<(), Status> {
        self.submit(LIST, 0, 0, 0, "")
    }

    pub fn read(&mut self, id: u32) -> Result<(), Status> {
        self.submit(READ, id, 0, 0, "")
    }

    pub fn save(&mut self, id: u32, base: u64, text: &str) -> Result<(), Status> {
        self.submit(SAVE, id, base, 0, text)
    }

    pub fn draft(&mut self) -> Result<(), Status> {
        self.submit(DRAFT, 0, 0, 0, "")
    }

    pub fn save_draft(&mut self, draft: &Draft) -> Result<(), Status> {
        if !draft.text.is_char_boundary(draft.cursor) || draft.scroll > u32::MAX as usize {
            return Err(Status::Invalid);
        }
        let position = draft.cursor as u64 | ((draft.scroll as u64) << 32);
        self.submit(SAVE_DRAFT, draft.id, draft.version, position, &draft.text)
    }

    /// Clear only after the latest edit has been durably saved or discarded.
    pub fn clear_draft(&mut self) -> Result<(), Status> {
        self.submit(CLEAR_DRAFT, 0, 0, 0, "")
    }

    pub fn suspend_sync(&mut self) -> Result<(), Status> {
        self.submit(SUSPEND_SYNC, 0, 0, 0, "")
    }

    pub fn preferences(&mut self) -> Result<(), Status> {
        self.submit(PREFERENCES, 0, 0, NEW_SHELL, "")
    }

    pub fn set_preferences(
        &mut self,
        chinese: bool,
        reduced_motion: bool,
        buttons: bool,
        large_text: bool,
        mute_notes: bool,
        mute_files: bool,
    ) -> Result<(), Status> {
        let bits = u32::from(chinese)
            | (u32::from(reduced_motion) << 1)
            | (u32::from(buttons) << 2)
            | (u32::from(large_text) << 3)
            | (u32::from(mute_notes) << 4)
            | (u32::from(mute_files) << 5);
        self.submit(SET_PREFERENCES, bits, 0, 0, "")
    }

    /// The caller gets the principal from init's registration, never from script data.
    pub fn app(
        &mut self,
        opcode: u16,
        slot: u32,
        principal: (u64, u64),
        param: u64,
        aux: u64,
        data: &str,
    ) -> Result<(), Status> {
        if self.busy() {
            return Err(Status::Busy);
        }
        if !(APP_INFO..=APP_INSPECT).contains(&opcode) || data.len() > PAGE {
            return Err(Status::Invalid);
        }
        let mut message = Message::new(protocol::FILESYSTEM, opcode);
        message.words = [
            u64::from(slot),
            principal.0,
            principal.1,
            param,
            u64::from(session()?.1),
            aux,
        ];
        self.request = Some(Pending {
            message,
            bytes: data.as_bytes().to_vec(),
            sent: false,
            deadline: rt::clock_now()?.saturating_add(25_000_000_000),
        });
        Ok(())
    }

    fn submit(
        &mut self,
        opcode: u16,
        id: u32,
        base: u64,
        position: u64,
        text: &str,
    ) -> Result<(), Status> {
        if self.busy() {
            return Err(Status::Busy);
        }
        if matches!(opcode, SAVE | READ | SAVE_DRAFT) && !(1..=MAX_NOTES).contains(&id) {
            return Err(if id == 0 {
                Status::Invalid
            } else {
                Status::NoSpace
            });
        }
        if text.len() > MAX_BYTES || text.split('\n').count() > MAX_LINES {
            return Err(Status::NoSpace);
        }
        let (_, epoch) = session()?;
        let mut message = Message::new(protocol::FILESYSTEM, opcode);
        message.words = [
            id as u64,
            base,
            0,
            text.len() as u64,
            epoch as u64,
            position,
        ];
        self.request = Some(Pending {
            message,
            bytes: text.as_bytes().to_vec(),
            sent: false,
            deadline: rt::clock_now()?.saturating_add(25_000_000_000),
        });
        Ok(())
    }

    /// One IPC operation per iteration. After timeout the old reply slot and
    /// shared page must drain before a new request can reuse either of them.
    pub fn poll(&mut self) -> Option<Result<Event, Status>> {
        if self.draining {
            let mut reply = Message::new(protocol::FILESYSTEM, 0);
            self.draining = rt::ipc_poll_reply(&mut reply) == Err(Status::Busy);
            return None;
        }
        let request = self.request.as_mut()?;
        let result = match request.advance() {
            Ok(Some(event)) => Ok(event),
            Ok(None) => return None,
            Err(status) => Err(status),
        };
        self.draining = request.sent;
        self.request = None;
        Some(result)
    }
}

impl Pending {
    fn advance(&mut self) -> Result<Option<Event>, Status> {
        if rt::clock_now()? >= self.deadline {
            return Err(Status::TimedOut);
        }
        let [id, base, offset, total, epoch, position] = self.message.words;
        let (id, offset) = (id as u32, offset as usize);
        let app = (APP_INFO..=APP_INSPECT).contains(&self.message.opcode);
        if !self.sent {
            if app {
                // A managed request uses a single page. Its PID is not a chunk offset.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        self.bytes.as_ptr(),
                        super::TERMINAL_SHARED_VA as *mut u8,
                        self.bytes.len(),
                    );
                }
                rt::fence();
            } else if matches!(self.message.opcode, SAVE | SAVE_DRAFT) {
                let bytes = &self.bytes[offset..];
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        bytes.as_ptr(),
                        super::TERMINAL_SHARED_VA as *mut u8,
                        bytes.len().min(PAGE),
                    );
                }
                rt::fence();
            }
            match rt::ipc_try_call(boot_cap::GUI_FILESYSTEM_ENDPOINT, &self.message) {
                Ok(()) => self.sent = true,
                Err(Status::Busy) => {}
                Err(Status::NotFound) => return Err(Status::Io),
                Err(status) => return Err(status),
            }
            return Ok(None);
        }
        let mut reply = Message::new(protocol::FILESYSTEM, 0);
        let result = rt::ipc_poll_reply(&mut reply);
        if result == Err(Status::Busy) {
            return Ok(None);
        }
        self.sent = false;
        result?;
        if reply.protocol != protocol::FILESYSTEM || reply.opcode != self.message.opcode {
            return Err(Status::Corrupt);
        }
        if u64::from(session()?.1) != epoch {
            return Err(Status::AccessDenied);
        }
        match reply.words[5] as i64 {
            0 => {}
            -1 => return Err(Status::Invalid),
            -3 => return Err(Status::AccessDenied),
            -4 if reply.opcode == DRAFT && offset == 0 => return Ok(Some(Event::Draft(None))),
            -4 => return Err(Status::NotFound),
            -5 => return Err(Status::NoMemory),
            -6 => return Err(Status::Busy),
            -7 => return Err(Status::TimedOut),
            -9 => return Err(Status::NotSupported),
            -11 => return Err(Status::NoSpace),
            -12 => return Err(Status::Corrupt),
            _ => return Err(Status::Io),
        }
        let [count, version, length, document, coordinates, _] = reply.words;
        if app {
            if count > PAGE as u64 {
                return Err(Status::Corrupt);
            }
            rt::fence();
            let payload = unsafe {
                core::slice::from_raw_parts(super::TERMINAL_SHARED_VA as *const u8, count as usize)
            };
            let text = core::str::from_utf8(payload)
                .map_err(|_| Status::Corrupt)?
                .into();
            return Ok(Some(Event::App(AppReply {
                version,
                rights: length,
                schema: document,
                extra: coordinates,
                text,
            })));
        }
        if reply.opcode == SUSPEND_SYNC {
            return Ok(Some(Event::Synced));
        }
        if reply.opcode == CLEAR_DRAFT {
            return Ok(Some(Event::DraftCleared));
        }
        if matches!(reply.opcode, PREFERENCES | SET_PREFERENCES) {
            if count > 63 {
                return Err(Status::Corrupt);
            }
            return Ok(Some(Event::Preferences {
                chinese: count & 1 != 0,
                reduced_motion: count & 2 != 0,
                buttons: count & 4 != 0,
                large_text: count & 8 != 0,
                mute_notes: count & 16 != 0,
                mute_files: count & 32 != 0,
            }));
        }
        if count > PAGE as u64 {
            return Err(Status::Corrupt);
        }
        let count = count as usize;
        let next = offset + count;
        if matches!(reply.opcode, SAVE | SAVE_DRAFT) {
            if count != (self.bytes.len() - offset).min(PAGE) {
                return Err(Status::Corrupt);
            }
            if next < self.bytes.len() {
                self.message.words[2] = next as u64;
                return Ok(None);
            }
            if reply.opcode == SAVE_DRAFT {
                return Ok(Some(Event::DraftSaved));
            }
            if base.checked_add(1) != Some(version) {
                return Err(Status::Corrupt);
            }
            return Ok(Some(Event::Saved { id, version }));
        }
        rt::fence();
        let payload =
            unsafe { core::slice::from_raw_parts(super::TERMINAL_SHARED_VA as *const u8, count) };
        if reply.opcode == LIST {
            if count % 4 != 0 {
                return Err(Status::Corrupt);
            }
            return Ok(Some(Event::List(
                payload
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect(),
            )));
        }
        if !(1..=u64::from(MAX_NOTES)).contains(&document)
            || (reply.opcode == READ && (version == 0 || document != u64::from(id)))
            || length > MAX_BYTES as u64
            || next > length as usize
            || (next < length as usize && count != PAGE)
            || (offset != 0
                && (base != version
                    || total != length
                    || document != u64::from(id)
                    || coordinates != position))
        {
            return Err(Status::Corrupt);
        }
        self.bytes.extend_from_slice(payload);
        if next < length as usize {
            self.message.words = [document, version, next as u64, length, epoch, coordinates];
            return Ok(None);
        }
        let text =
            String::from_utf8(core::mem::take(&mut self.bytes)).map_err(|_| Status::Corrupt)?;
        if reply.opcode == DRAFT {
            let cursor = coordinates as u32 as usize;
            if !text.is_char_boundary(cursor) {
                return Err(Status::Corrupt);
            }
            return Ok(Some(Event::Draft(Some(Draft {
                id: document as u32,
                version,
                cursor,
                scroll: (coordinates >> 32) as usize,
                text,
            }))));
        }
        Ok(Some(Event::Read { id, version, text }))
    }
}
