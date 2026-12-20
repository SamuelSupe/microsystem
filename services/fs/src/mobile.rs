//! Mobile system apps exchange document IDs, never user-supplied paths. The
//! one windowd endpoint serializes transfers. No partial upload reaches MFS.
use crate::{FileService, Operation, access};
use alloc::{format, string::String, vec::Vec};
use mfs1::{BlockDevice, Error};
use microsystem_abi::{Message, Status, filesystem::mobile::*};
use microsystem_identity::{Actor, MOBILE_DOCUMENTS, Snapshot};

pub mod apps;

const SETTINGS: &str = "/home/micro/.mobile-settings";
const DRAFT_PATH: &str = "/home/micro/.mobile-draft";

#[derive(Default)]
pub struct Documents {
    pending: Option<Transfer>,
}

// One endpoint, one in-flight transfer. Every follow-up must echo the
// metadata (including epoch) and advance exactly one page.
struct Transfer {
    opcode: u16,
    next: [u64; 6],
    bytes: Vec<u8>,
}

fn note_path(id: u32) -> Result<String, Status> {
    if !(1..=MAX_NOTES).contains(&id) {
        return Err(Status::Invalid);
    }
    Ok(format!("{MOBILE_DOCUMENTS}/note-{id}.txt"))
}

fn parse_note(data: &[u8]) -> Result<(u64, &str), Status> {
    let (header, text) = core::str::from_utf8(data)
        .ok()
        .and_then(|value| value.split_once('\n'))
        .ok_or(Status::Corrupt)?;
    let version = header
        .strip_prefix("MSNOTE1 ")
        .and_then(|number| number.parse::<u64>().ok())
        .filter(|version| *version != 0)
        .ok_or(Status::Corrupt)?;
    validate(text)?;
    Ok((version, text))
}

fn parse_draft(data: &[u8]) -> Result<(u32, u64, u64, &str), Status> {
    let (header, text) = core::str::from_utf8(data)
        .ok()
        .and_then(|data| data.split_once('\n'))
        .ok_or(Status::Corrupt)?;
    let mut parts = header
        .strip_prefix("MSDRAFT1 ")
        .ok_or(Status::Corrupt)?
        .split(' ');
    let id = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|id| (1..=MAX_NOTES).contains(id))
        .ok_or(Status::Corrupt)?;
    let base = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or(Status::Corrupt)?;
    let cursor = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or(Status::Corrupt)?;
    let scroll = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or(Status::Corrupt)?;
    if parts.next().is_some() || !text.is_char_boundary(cursor as usize) {
        return Err(Status::Corrupt);
    }
    validate(text).map_err(|_| Status::Corrupt)?;
    Ok((
        id,
        base,
        u64::from(cursor) | (u64::from(scroll) << 32),
        text,
    ))
}

fn validate(text: &str) -> Result<(), Status> {
    if text.len() > MAX_BYTES || text.split('\n').count() > MAX_LINES {
        return Err(Status::NoSpace);
    }
    if text.contains('\0') {
        return Err(Status::Invalid);
    }
    Ok(())
}

fn preferences(bits: u64) -> Result<String, Status> {
    if bits > 63 {
        return Err(Status::Invalid);
    }
    let old = bits <= 7;
    let mut result = String::from(if old { "MSPREF1" } else { "MSPREF2" });
    for i in 0..if old { 3 } else { 6 } {
        result.push(' ');
        result.push(if bits & (1 << i) == 0 { '0' } else { '1' });
    }
    result.push('\n');
    Ok(result)
}

fn parse_preferences(data: &[u8]) -> Result<u64, Status> {
    let mut fields = data
        .strip_suffix(b"\n")
        .ok_or(Status::Corrupt)?
        .split(|b| *b == b' ');
    let count = match fields.next() {
        Some(b"MSPREF1") => 3,
        Some(b"MSPREF2") => 6,
        _ => return Err(Status::Corrupt),
    };
    let mut bits = 0;
    for i in 0..count {
        match fields.next() {
            Some(b"1") => bits |= 1 << i,
            Some(b"0") => {}
            _ => return Err(Status::Corrupt),
        }
    }
    if fields.next().is_some() {
        return Err(Status::Corrupt);
    }
    Ok(bits)
}

fn error(error: Error) -> Status {
    match error {
        Error::NotFound => Status::NotFound,
        Error::NoSpace => Status::NoSpace,
        Error::Io => Status::Io,
        Error::Corrupt => Status::Corrupt,
        Error::Busy => Status::Busy,
        Error::ReadOnly => Status::AccessDenied,
        _ => Status::Invalid,
    }
}

fn load<D: BlockDevice>(
    fs: &mut FileService<D>,
    actor: Actor,
    path: &str,
) -> Result<Vec<u8>, Status> {
    if let Err(status) = access::authorize(fs, actor, Operation::Read as u16, path, &[]) {
        if path == DRAFT_PATH && status == Status::NotFound {
            // A restarted windowd must not mistake an uncommitted deletion
            // for a durable absence and then overwrite the last draft.
            flush_unlink(fs, path)?;
        }
        return Err(status);
    }
    // A previous fsync might have returned an error with pending mutations.
    // Reconcile them before reporting a revision as durable.
    fs.fsync(path).map_err(error)?;
    let bytes = fs.read_range(path, 0, MAX_BYTES + 64).map_err(error)?;
    if bytes.len() >= MAX_BYTES + 64 {
        return Err(Status::NoSpace);
    }
    Ok(bytes)
}

fn replace<D: BlockDevice>(
    fs: &mut FileService<D>,
    actor: Actor,
    path: &str,
    bytes: &[u8],
    mut invalidate: impl FnMut(&str),
) -> Result<(), Status> {
    let temporary = format!("{path}.pending");
    access::authorize(fs, actor, Operation::WriteAtomic as u16, path, &[])?;
    access::authorize(fs, actor, Operation::Write as u16, &temporary, &[])?;
    access::authorize(
        fs,
        actor,
        Operation::Replace as u16,
        &temporary,
        path.as_bytes(),
    )?;
    let original = fs.attributes(path).ok();
    fs.write(&temporary, &[]).map_err(error)?;
    let mut attributes = fs.attributes(&temporary).map_err(error)?;
    attributes.uid = actor.uid;
    attributes.gid = actor.gid;
    attributes.mode = 0o600;
    if let Some(original) = original {
        attributes.created = original.created;
    }
    fs.set_attributes(&temporary, attributes).map_err(error)?;
    fs.write(&temporary, bytes).map_err(error)?;
    fs.fsync(&temporary).map_err(error)?;
    fs.replace_file(&temporary, path).map_err(error)?;
    invalidate(&temporary);
    invalidate(path);
    fs.fsync(path).map_err(error)
}

fn flush_unlink<D: BlockDevice>(fs: &mut FileService<D>, path: &str) -> Result<(), Status> {
    match fs.fsync(path) {
        Ok(()) | Err(Error::NotFound) => Ok(()),
        Err(e) => Err(error(e)),
    }
}

fn clear_draft<D: BlockDevice>(
    fs: &mut FileService<D>,
    actor: Actor,
    mut invalidate: impl FnMut(&str),
) -> Result<(), Status> {
    // Staging can survive a crash between fsync and replace. Remove it first
    // so a reported success never leaves a second copy of discarded text.
    for path in [&format!("{DRAFT_PATH}.pending"), DRAFT_PATH] {
        access::authorize(fs, actor, Operation::Unlink as u16, path, &[])?;
        match fs.unlink(path) {
            Ok(()) => invalidate(path),
            Err(Error::NotFound) => {}
            Err(e) => return Err(error(e)),
        }
        // Retry a pending unlink even when the live view already lacks it.
        flush_unlink(fs, path)?;
    }
    Ok(())
}

impl Documents {
    /// Returns the new revision only after the final fsync. A repeated request
    /// with the previous base and identical body acknowledges a lost reply.
    pub fn request<D: BlockDevice>(
        &mut self,
        fs: &mut FileService<D>,
        snapshot: &Snapshot,
        request: &Message,
        page: &mut [u8; PAGE],
        reply: &mut Message,
        invalidate: impl FnMut(&str),
    ) -> Result<(), Status> {
        let pending = self.pending.take();
        let user = snapshot.mobile_user()?;
        if request.words[4] != u64::from(user.epoch) {
            return Err(Status::AccessDenied);
        }
        let actor = user.actor();
        let [number, base, offset, total, epoch, position] = request.words;
        let offset = usize::try_from(offset).map_err(|_| Status::Invalid)?;
        let continuation = || {
            pending
                .filter(|transfer| {
                    transfer.opcode == request.opcode && transfer.next == request.words
                })
                .map(|transfer| transfer.bytes)
                .ok_or(Status::Invalid)
        };
        match request.opcode {
            SUSPEND_SYNC => fs.sync().map_err(error)?,
            LIST => {
                access::authorize(fs, actor, Operation::List as u16, MOBILE_DOCUMENTS, &[])?;
                let entries = fs.list(MOBILE_DOCUMENTS).map_err(error)?;
                let mut ids = Vec::new();
                for entry in entries {
                    if let Some(id) = entry
                        .strip_prefix(MOBILE_DOCUMENTS)
                        .and_then(|name| name.strip_prefix("/note-"))
                        .and_then(|name| name.strip_suffix(".txt"))
                        .and_then(|number| number.parse::<u32>().ok())
                        && note_path(id).as_ref() == Ok(&entry)
                    {
                        ids.push(id);
                    }
                }
                ids.sort_unstable_by(|a, b| b.cmp(a));
                for (chunk, id) in page.chunks_exact_mut(4).zip(&ids) {
                    chunk.copy_from_slice(&id.to_le_bytes());
                }
                reply.words[0] = (ids.len() * 4) as u64;
            }
            READ | DRAFT => {
                // A draft can change without changing its base revision.
                // Serve all pages of one read from the same immutable body.
                let (id, version, position, bytes) = if offset != 0 {
                    (number, base, position, continuation()?)
                } else if request.opcode == DRAFT {
                    let bytes = load(fs, actor, DRAFT_PATH)?;
                    let (id, base, position, text) = parse_draft(&bytes)?;
                    (u64::from(id), base, position, text.as_bytes().to_vec())
                } else {
                    let id = u32::try_from(number).map_err(|_| Status::Invalid)?;
                    let bytes = load(fs, actor, &note_path(id)?)?;
                    let (version, text) = parse_note(&bytes)?;
                    (number, version, 0, text.as_bytes().to_vec())
                };
                let tail = bytes.get(offset..).ok_or(Status::Invalid)?;
                let count = tail.len().min(PAGE);
                page[..count].copy_from_slice(&tail[..count]);
                let length = bytes.len() as u64;
                reply.words[..5].copy_from_slice(&[count as u64, version, length, id, position]);
                if offset + count < bytes.len() {
                    self.pending = Some(Transfer {
                        opcode: request.opcode,
                        next: [
                            id,
                            version,
                            (offset + count) as u64,
                            length,
                            epoch,
                            position,
                        ],
                        bytes,
                    });
                }
            }
            SAVE | SAVE_DRAFT => {
                let id = u32::try_from(number).map_err(|_| Status::Invalid)?;
                let path = note_path(id)?;
                let total = usize::try_from(total).map_err(|_| Status::Invalid)?;
                if total > MAX_BYTES || offset > total {
                    return Err(Status::Invalid);
                }
                let mut bytes = if offset == 0 {
                    Vec::with_capacity(total)
                } else {
                    continuation()?
                };
                let count = (total - offset).min(PAGE);
                bytes.extend_from_slice(&page[..count]);
                reply.words[0] = count as u64;
                if bytes.len() != total {
                    let mut next = request.words;
                    next[2] = bytes.len() as u64;
                    self.pending = Some(Transfer {
                        opcode: request.opcode,
                        next,
                        bytes,
                    });
                    return Ok(());
                }
                let text = core::str::from_utf8(&bytes).map_err(|_| Status::Invalid)?;
                validate(text)?;
                if request.opcode == SAVE_DRAFT {
                    let cursor = position as u32;
                    let scroll = position >> 32;
                    if !text.is_char_boundary(cursor as usize) {
                        return Err(Status::Invalid);
                    }
                    let data = format!("MSDRAFT1 {id} {base} {cursor} {scroll}\n{text}");
                    return replace(fs, actor, DRAFT_PATH, data.as_bytes(), invalidate);
                }
                let version = base.checked_add(1).ok_or(Status::NoSpace)?;
                match load(fs, actor, &path) {
                    Ok(existing) => {
                        let (current, body) = parse_note(&existing)?;
                        if version == current && text == body {
                            reply.words[1] = current;
                            return Ok(());
                        }
                        if current != base {
                            return Err(Status::Busy);
                        }
                    }
                    Err(Status::NotFound) if base == 0 => {}
                    Err(status) => return Err(status),
                }
                let bytes = format!("MSNOTE1 {version}\n{text}");
                replace(fs, actor, &path, bytes.as_bytes(), invalidate)?;
                reply.words[1] = version;
            }
            CLEAR_DRAFT => clear_draft(fs, actor, invalidate)?,
            PREFERENCES => {
                reply.words[0] = match load(fs, actor, SETTINGS) {
                    Ok(bytes) => parse_preferences(&bytes)?,
                    Err(Status::NotFound) => 1,
                    Err(status) => return Err(status),
                };
            }
            SET_PREFERENCES => {
                let settings = preferences(number)?;
                replace(fs, actor, SETTINGS, settings.as_bytes(), invalidate)?;
                reply.words[0] = number;
            }
            _ => return Err(Status::Invalid),
        }
        Ok(())
    }
}
