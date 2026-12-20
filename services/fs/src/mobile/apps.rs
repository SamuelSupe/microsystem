//! Managed mobile applications. Only init registers a token. Reading the
//! verified Mica entry binds it to the kernel's IPC peer. Windowd may then
//! relay operations for exactly that session, never an application path.
use super::*;
use microsystem_abi::process;
use microsystem_msapp::{READ as DOC_READ, WRITE as DOC_WRITE};
use state::{Release, State, Store};

mod state;

const LIFETIME: u64 = 300_000_000_000;

#[derive(Default)]
pub struct Registry {
    slots: [Slot; 2],
    last_handle: u64,
}

#[derive(Default)]
struct Slot {
    epoch: u32,
    inspected: Option<Release>,
    candidate: Option<State>,
    session: Option<Session>,
}

struct Session {
    token: u64,
    pid: u64,
    installed: State,
    trial: bool,
    started: bool,
    grant: Option<Grant>,
}

#[derive(Clone, Copy)]
struct Grant {
    handle: u64,
    document: u32,
    version: u64,
    mode: u64,
    expires: u64,
}

fn slot_index(slot: u64) -> Result<usize, Status> {
    match slot {
        1 | 2 => Ok(slot as usize - 1),
        _ => Err(Status::Invalid),
    }
}

fn payload(page: &[u8], length: u64) -> Result<&[u8], Status> {
    let bytes = page.get(..length as usize).ok_or(Status::NoSpace)?;
    if bytes.contains(&0) || core::str::from_utf8(bytes).is_err() {
        return Err(Status::Invalid);
    }
    Ok(bytes)
}

fn output(page: &mut [u8], reply: &mut Message, bytes: &[u8]) -> Result<(), Status> {
    page.get_mut(..bytes.len())
        .ok_or(Status::NoSpace)?
        .copy_from_slice(bytes);
    reply.words[0] = bytes.len() as u64;
    Ok(())
}

impl Slot {
    fn refresh(&mut self, epoch: u32) {
        if self.epoch != epoch {
            *self = Self {
                epoch,
                ..Self::default()
            };
        }
    }

    fn stage<D: BlockDevice>(
        &mut self,
        fs: &mut FileService<D>,
        store: &Store,
        slot: u32,
        request: &Message,
    ) -> Result<(), Status> {
        if self.session.is_some() || self.candidate.is_some() {
            return Err(Status::Busy);
        }
        let old = store.load(fs)?;
        let candidate = if request.opcode == APP_ROLLBACK {
            let current = old.ok_or(Status::NotFound)?;
            let previous = current.previous.ok_or(Status::NotFound)?;
            if previous.rights & !current.active.rights != 0 {
                return Err(Status::AccessDenied);
            }
            State {
                active: previous,
                previous: None,
            }
        } else {
            let inspected = self.inspected.take().ok_or(Status::AccessDenied)?;
            let mut release = Release::inspect(fs, slot, request.words[3])?;
            if release.package != inspected.package || request.words[5] != u64::from(release.rights)
            {
                return Err(Status::AccessDenied);
            }
            let previous = old.map(|state| state.active);
            if let Some(old) = &previous {
                if release.version <= old.version || release.schema < old.schema {
                    return Err(Status::Invalid);
                }
                // Trial code migrates a copy. A failed launch cannot mutate
                // the durable old record, including its rollback snapshot.
                release.private.clone_from(&old.private);
            }
            State {
                active: release,
                previous,
            }
        };
        candidate.preflight(fs)?;
        self.candidate = Some(candidate);
        Ok(())
    }
}

impl Registry {
    /// A restarted shell cannot vouch for the previous instance's UI consent,
    /// client tokens or trials. Keep the handle counter monotonic across resets.
    pub fn new_shell(&mut self) {
        self.slots = Default::default();
    }

    pub fn register<D: BlockDevice>(
        &mut self,
        fs: &mut FileService<D>,
        snapshot: &Snapshot,
        slot: u64,
        uid: u64,
        token: u64,
    ) -> Result<(), Status> {
        let user = snapshot.mobile_user()?;
        if uid != u64::from(user.uid) || token == 0 {
            return Err(Status::AccessDenied);
        }
        let entry = &mut self.slots[slot_index(slot)?];
        entry.refresh(user.epoch);
        if entry.session.is_some() {
            return Err(Status::Busy);
        }
        let trial = entry.candidate.is_some();
        let installed = match entry.candidate.take() {
            Some(candidate) => candidate,
            None => Store::new(slot as u32, user.uid)?
                .load(fs)?
                .ok_or(Status::NotFound)?,
        };
        entry.session = Some(Session {
            token,
            pid: 0,
            installed,
            trial,
            started: false,
            grant: None,
        });
        Ok(())
    }

    pub fn unregister(&mut self, token: u64) {
        for slot in &mut self.slots {
            if slot.session.as_ref().is_some_and(|s| s.token == token) {
                slot.session = None;
            }
        }
    }

    pub fn entry(
        &mut self,
        snapshot: &Snapshot,
        slot: u64,
        token: u64,
        peer: u64,
        path: &str,
    ) -> Result<&[u8], Status> {
        let user = snapshot.mobile_user()?;
        let entry = &mut self.slots[slot_index(slot)?];
        entry.refresh(user.epoch);
        let session = entry.session.as_mut().ok_or(Status::AccessDenied)?;
        let app_pids = process::FIRST_APPLICATION_PID
            ..process::FIRST_APPLICATION_PID + process::MAX_APPLICATIONS as u64;
        if token != session.token
            || !app_pids.contains(&peer)
            || (session.pid != 0 && session.pid != peer)
            || path != format!("/.system/managed/{slot}.mica")
        {
            return Err(Status::AccessDenied);
        }
        session.pid = peer;
        Ok(session.installed.active.source.as_bytes())
    }

    pub fn request<D: BlockDevice>(
        &mut self,
        fs: &mut FileService<D>,
        snapshot: &Snapshot,
        request: &Message,
        page: &mut [u8; PAGE],
        reply: &mut Message,
        now: u64,
        invalidate: impl FnMut(&str),
    ) -> Result<(), Status> {
        let [number, token, pid, arg, epoch, aux] = request.words;
        let user = snapshot.mobile_user()?;
        let entry = &mut self.slots[slot_index(number)?];
        entry.refresh(user.epoch);
        if epoch != u64::from(user.epoch) {
            return Err(Status::AccessDenied);
        }
        let slot = number as u32;
        let store = Store::new(slot, user.uid)?;
        match request.opcode {
            APP_INFO => {
                if let Some(state) = store.load(fs)? {
                    state.active.describe(reply, state.rollback_version());
                }
                return Ok(());
            }
            APP_INSPECT => {
                entry.inspected = None;
                let release = Release::inspect(fs, slot, arg)?;
                if u64::from(release.version) != arg {
                    return Err(Status::Invalid);
                }
                release.describe(reply, release.digest);
                entry.inspected = Some(release);
                return Ok(());
            }
            APP_STAGE | APP_ROLLBACK => {
                entry.stage(fs, &store, slot, request)?;
                if let Some(state) = &entry.candidate {
                    state.active.describe(reply, state.rollback_version());
                }
                return Ok(());
            }
            APP_ABORT => {
                entry.inspected = None;
                entry.candidate = None;
                if entry.session.as_ref().is_some_and(|s| s.trial) {
                    entry.session = None;
                }
                return Ok(());
            }
            APP_UNINSTALL => {
                if entry.session.is_some() {
                    return Err(Status::Busy);
                }
                *entry = Slot::default();
                return store.remove(fs, invalidate);
            }
            _ => {}
        }
        let session = entry.session.as_mut().ok_or(Status::AccessDenied)?;
        if pid == 0 || session.pid != pid || session.token != token {
            return Err(Status::AccessDenied);
        }
        let state = &mut session.installed;
        state.active.describe(reply, state.rollback_version());
        if request.opcode == APP_START {
            reply.words[4] = u64::from(session.trial);
            output(page, reply, &state.active.private)?;
            session.started = true;
            return Ok(());
        }
        if !session.started || (session.trial && request.opcode != APP_CONFIRM) {
            return Err(Status::AccessDenied);
        }
        match request.opcode {
            APP_CONFIRM | APP_PRIVATE => {
                if (request.opcode == APP_CONFIRM) != session.trial {
                    return Err(Status::AccessDenied);
                }
                let private = payload(page, arg)?;
                store.publish(fs, state, private, invalidate)?;
                state.active.private = private.to_vec();
                session.trial = false;
            }
            APP_GRANT => {
                session.grant = None;
                let right = match aux {
                    1 | 3 => DOC_READ,
                    2 => DOC_WRITE,
                    _ => return Err(Status::Invalid),
                };
                if state.active.rights & right == 0 {
                    return Err(Status::AccessDenied);
                }
                let document = u32::try_from(arg).map_err(|_| Status::Invalid)?;
                let path = note_path(document)?;
                let bytes = load(fs, user.actor(), &path)?;
                let (version, body) = parse_note(&bytes)?;
                if right == DOC_WRITE {
                    access::authorize(fs, user.actor(), Operation::WriteAtomic as u16, &path, &[])?;
                } else if body.len() > PAGE {
                    return Err(Status::NoSpace);
                }
                self.last_handle = self
                    .last_handle
                    .checked_add(1)
                    .ok_or(Status::NoMemory)?
                    .max(now);
                reply.words[4] = self.last_handle;
                session.grant = Some(Grant {
                    document,
                    version,
                    handle: self.last_handle,
                    mode: aux,
                    expires: now.saturating_add(LIFETIME),
                });
            }
            APP_REVOKE => session.grant = None,
            APP_READ | APP_WRITE => {
                let grant = session.grant.ok_or(Status::AccessDenied)?;
                if now >= grant.expires {
                    session.grant = None;
                    return Err(Status::AccessDenied);
                }
                let write = request.opcode == APP_WRITE;
                if arg != grant.handle || write != (grant.mode == 2) {
                    return Err(Status::AccessDenied);
                }
                // One-shot permissions are consumed before any I/O. A retry
                // after an ambiguous write requires fresh consent.
                if grant.mode != 3 {
                    session.grant = None;
                }
                let path = note_path(grant.document)?;
                let bytes = load(fs, user.actor(), &path)?;
                let (version, body) = parse_note(&bytes)?;
                if write {
                    if grant.version != version {
                        return Err(Status::Busy);
                    }
                    let next = version.checked_add(1).ok_or(Status::NoSpace)?;
                    let text =
                        core::str::from_utf8(payload(page, aux)?).map_err(|_| Status::Invalid)?;
                    validate(text)?;
                    let record = format!("MSNOTE1 {next}\n{text}");
                    replace(fs, user.actor(), &path, record.as_bytes(), invalidate)?;
                    reply.words[4] = next;
                } else {
                    output(page, reply, body.as_bytes())?;
                    reply.words[4] = version;
                }
            }
            _ => return Err(Status::Invalid),
        }
        Ok(())
    }
}
