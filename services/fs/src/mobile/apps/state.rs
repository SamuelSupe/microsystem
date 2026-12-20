//! A single MFS replacement publishes code and its private data together.
//! Never look up an installed release by re-reading its mutable inbox file.
use super::*;
use alloc::string::String;
use core::fmt::Write;
use mfs1::Metadata;
use microsystem_msapp as msapp;

const ROOT: &str = "/.system/managed";
const MAGIC: &[u8] = b"MSREG1";
const MAX_RECORD: usize = 64 + 2 * (msapp::MAX_BYTES + PAGE);

pub(super) struct Release {
    pub package: Vec<u8>,
    pub source: String,
    pub private: Vec<u8>,
    pub version: u32,
    pub rights: u32,
    pub schema: u32,
    pub quota: usize,
    pub digest: u64,
}

impl Release {
    fn verified(slot: u32, bytes: &[u8]) -> Result<Self, Status> {
        let app = msapp::verify(bytes).map_err(|err| match err {
            msapp::Error::Unsupported => Status::NotSupported,
            _ => Status::AccessDenied,
        })?;
        if app.slot != slot
            || app.publisher != msapp::PUBLISHER
            || Some(app.id) != msapp::app_id(slot)
            || !matches!(app.rights, 1 | 3)
            || app.source.len() > microsystem_abi::script::BROKER_BYTES
        {
            return Err(Status::AccessDenied);
        }
        Ok(Self {
            package: bytes.to_vec(),
            source: String::from(app.source),
            private: Vec::new(),
            version: app.version,
            rights: app.rights,
            schema: app.data_version,
            quota: (app.quota as usize).min(PAGE),
            digest: u64::from_le_bytes(app.digest[..8].try_into().unwrap()),
        })
    }

    pub fn inspect<D: BlockDevice>(
        fs: &FileService<D>,
        slot: u32,
        number: u64,
    ) -> Result<Self, Status> {
        if !matches!(number, 1 | 2) {
            return Err(Status::Invalid);
        }
        let path = format!("{ROOT}/{slot}-{number}.msapp");
        let bytes = fs
            .read_range(&path, 0, msapp::MAX_BYTES + 1)
            .map_err(error)?;
        Self::verified(slot, &bytes)
    }

    pub fn describe(&self, reply: &mut Message, extra: u64) {
        reply.words[1..5].copy_from_slice(&[
            self.version.into(),
            self.rights.into(),
            self.schema.into(),
            extra,
        ]);
    }

    fn encode(&self, buffer: &mut Vec<u8>, private: &[u8]) -> Result<(), Status> {
        if private.len() > self.quota {
            return Err(Status::NoSpace);
        }
        for n in [self.package.len(), private.len(), self.schema as usize] {
            buffer.extend_from_slice(&(n as u32).to_le_bytes());
        }
        buffer.extend_from_slice(&self.package);
        buffer.extend_from_slice(private);
        Ok(())
    }

    fn decode(slot: u32, input: &mut &[u8]) -> Result<Self, Status> {
        let package_size = word(input)? as usize;
        let private_size = word(input)? as usize;
        let schema = word(input)?;
        let mut release = Self::verified(slot, take(input, package_size)?)?;
        let private = take(input, private_size)?;
        if schema != release.schema
            || private_size > release.quota
            || private.contains(&0)
            || core::str::from_utf8(private).is_err()
        {
            return Err(Status::Corrupt);
        }
        release.private = private.to_vec();
        Ok(release)
    }
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8], Status> {
    let (prefix, rest) = input.split_at_checked(count).ok_or(Status::Corrupt)?;
    *input = rest;
    Ok(prefix)
}

fn word(input: &mut &[u8]) -> Result<u32, Status> {
    Ok(u32::from_le_bytes(take(input, 4)?.try_into().unwrap()))
}

pub(super) struct State {
    pub active: Release,
    pub previous: Option<Release>,
}

impl State {
    pub fn rollback_version(&self) -> u64 {
        self.previous.as_ref().map_or(0, |r| r.version.into())
    }

    // This preflight is a lower bound. A concurrent storage consumer or GC
    // can still make the final replacement fail, so it must also be checked.
    pub fn preflight<D: BlockDevice>(&self, fs: &FileService<D>) -> Result<(), Status> {
        let bytes = 64
            + self.active.package.len()
            + self.active.quota
            + self
                .previous
                .as_ref()
                .map_or(0, |r| r.package.len() + r.private.len());
        if fs.stats().free_blocks < bytes.div_ceil(PAGE) as u64 {
            return Err(Status::NoSpace);
        }
        Ok(())
    }
}

pub(super) struct Store {
    slot: u32,
    user: u32,
    parent: String,
    dir: String,
}

impl Store {
    pub fn new(slot: u32, user: u32) -> Result<Self, Status> {
        let id = msapp::app_id(slot).ok_or(Status::Invalid)?;
        let mut parent = format!("{ROOT}/u{user}-");
        for byte in msapp::PUBLISHER {
            let _ = write!(parent, "{byte:02x}");
        }
        Ok(Self {
            slot,
            user,
            dir: format!("{parent}/{id}"),
            parent,
        })
    }

    pub fn load<D: BlockDevice>(&self, fs: &mut FileService<D>) -> Result<Option<State>, Status> {
        let path = format!("{}/state", self.dir);
        flush_unlink(fs, &path)?;
        let bytes = match fs.read_range(&path, 0, MAX_RECORD + 1) {
            Ok(data) => data,
            Err(Error::NotFound) => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        let mut input = bytes.as_slice();
        if bytes.len() > MAX_RECORD
            || take(&mut input, MAGIC.len())? != MAGIC
            || word(&mut input)? != self.user
            || word(&mut input)? != self.slot
        {
            return Err(Status::Corrupt);
        }
        let count = word(&mut input)?;
        if !matches!(count, 1 | 2) {
            return Err(Status::Corrupt);
        }
        let active = Release::decode(self.slot, &mut input)?;
        let previous = if count == 2 {
            let old = Release::decode(self.slot, &mut input)?;
            if old.version >= active.version {
                return Err(Status::Corrupt);
            }
            Some(old)
        } else {
            None
        };
        if !input.is_empty() {
            return Err(Status::Corrupt);
        }
        Ok(Some(State { active, previous }))
    }

    pub fn publish<D: BlockDevice>(
        &self,
        fs: &mut FileService<D>,
        state: &State,
        private: &[u8],
        invalidate: impl FnMut(&str),
    ) -> Result<(), Status> {
        let mut record = Vec::from(MAGIC);
        for n in [
            self.user,
            self.slot,
            if state.previous.is_some() { 2 } else { 1 },
        ] {
            record.extend_from_slice(&n.to_le_bytes());
        }
        state.active.encode(&mut record, private)?;
        if let Some(old) = &state.previous {
            old.encode(&mut record, &old.private)?;
        }
        for dir in [&self.parent, &self.dir] {
            match fs.metadata(dir) {
                Err(Error::NotFound) => fs.mkdir(dir).map_err(error)?,
                Ok(Metadata::Directory) => {}
                Ok(_) => return Err(Status::Corrupt),
                Err(e) => return Err(error(e)),
            }
            let attrs = fs.attributes(dir).map_err(error)?;
            if attrs.uid != 0 || attrs.gid != 0 {
                return Err(Status::AccessDenied);
            }
            if attrs.mode != 0o700 {
                fs.chmod(dir, 0o700).map_err(error)?;
            }
        }
        replace(
            fs,
            Actor::SYSTEM,
            &format!("{}/state", self.dir),
            &record,
            invalidate,
        )
    }

    pub fn remove<D: BlockDevice>(
        &self,
        fs: &mut FileService<D>,
        mut invalidate: impl FnMut(&str),
    ) -> Result<(), Status> {
        for path in [
            format!("{}/state.pending", self.dir),
            format!("{}/state", self.dir),
            self.dir.clone(),
        ] {
            match fs.unlink(&path) {
                Ok(()) => invalidate(&path),
                Err(Error::NotFound) => {}
                Err(e) => return Err(error(e)),
            }
            flush_unlink(fs, &path)?;
        }
        Ok(())
    }
}
