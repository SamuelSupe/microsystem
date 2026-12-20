#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use mfs1::{Attributes, BlockDevice, Error, Metadata, Stats};

pub mod access;
pub mod mobile;
mod vfs;
mod volume;
use vfs::Vfs;
pub use vfs::{MAX_VOLUMES, MountInfo};

pub use microsystem_abi::filesystem::Operation;

pub struct FileService<D: BlockDevice> {
    vfs: Vfs<D>,
    writeback_interval_ns: u64,
    next_writeback_ns: u64,
}

impl<D: BlockDevice> FileService<D> {
    pub fn mount(device: D, now_ns: u64) -> Result<Self, Error> {
        Ok(Self {
            vfs: Vfs::new(device)?,
            writeback_interval_ns: 1_000_000_000,
            next_writeback_ns: now_ns.saturating_add(1_000_000_000),
        })
    }
    pub fn read(&self, path: &str) -> Result<Vec<u8>, Error> {
        self.vfs
            .with(path, false, |filesystem, local| filesystem.read(local))
    }
    pub fn read_range(&self, path: &str, offset: usize, maximum: usize) -> Result<Vec<u8>, Error> {
        self.vfs.with(path, false, |filesystem, local| {
            filesystem.read_range(local, offset, maximum)
        })
    }
    /// The slice stays borrowed only while the broker fills the caller's frame.
    pub fn with_read_slice(
        &self,
        path: &str,
        offset: usize,
        maximum: usize,
        consume: impl FnOnce(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.vfs.with(path, false, |filesystem, local| {
            consume(filesystem.read_slice(local, offset, maximum)?)
        })
    }
    pub fn metadata(&self, path: &str) -> Result<Metadata, Error> {
        self.vfs
            .with(path, false, |filesystem, local| filesystem.metadata(local))
    }
    pub fn set_timestamp(&mut self, seconds: u64) {
        self.vfs.set_timestamp(seconds);
    }
    pub fn attributes(&self, path: &str) -> Result<Attributes, Error> {
        self.vfs.with(path, false, |filesystem, local| {
            filesystem.attributes(local)
        })
    }
    pub fn set_attributes(&mut self, path: &str, attributes: Attributes) -> Result<(), Error> {
        self.vfs.with(path, true, |filesystem, local| {
            filesystem.set_attributes(local, attributes)
        })
    }
    pub fn chmod(&mut self, path: &str, mode: u32) -> Result<(), Error> {
        self.vfs.with(path, true, |filesystem, local| {
            let mut attributes = filesystem.attributes(local)?;
            attributes.mode = mode;
            filesystem.set_attributes(local, attributes)
        })
    }
    pub fn chown(&mut self, path: &str, uid: u32, gid: u32) -> Result<(), Error> {
        self.vfs.with(path, true, |filesystem, local| {
            let mut attributes = filesystem.attributes(local)?;
            attributes.uid = uid;
            attributes.gid = gid;
            filesystem.set_attributes(local, attributes)
        })
    }
    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.vfs
            .with(path, true, |filesystem, local| filesystem.put(local, data))
    }
    pub fn write_owned(&mut self, path: &str, data: Vec<u8>) -> Result<(), Error> {
        self.vfs.with(path, true, |filesystem, local| {
            filesystem.put_owned(local, data)
        })
    }
    pub fn write_range(&mut self, path: &str, offset: usize, data: &[u8]) -> Result<(), Error> {
        self.vfs.with(path, true, |filesystem, local| {
            filesystem.write_range(local, offset, data)
        })
    }
    /// Appends and durably publishes one request without rewriting the file's
    /// previous bytes. Creates a missing file in one durable transaction.
    pub fn append(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.vfs.with(path, true, |filesystem, local| {
            match filesystem.metadata(local) {
                Ok(Metadata::File { bytes }) => filesystem.write_range(local, bytes, data),
                Ok(Metadata::Directory) => Err(Error::IsDirectory),
                Err(Error::NotFound) => {
                    filesystem.put(local, data)?;
                    filesystem.fsync(local)
                }
                Err(error) => return Err(error),
            }
        })
    }
    pub fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        self.vfs
            .with(path, true, |filesystem, local| filesystem.mkdir(local))
    }
    pub fn list(&self, path: &str) -> Result<Vec<String>, Error> {
        self.vfs.list(path)
    }
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        self.vfs.rename(from, to, false)
    }
    pub fn replace_file(&mut self, from: &str, to: &str) -> Result<(), Error> {
        self.vfs.rename(from, to, true)
    }
    pub fn unlink(&mut self, path: &str) -> Result<(), Error> {
        self.vfs.unlink(path)
    }
    pub fn fsync(&mut self, path: &str) -> Result<(), Error> {
        self.vfs
            .with(path, false, |filesystem, local| filesystem.fsync(local))
    }
    pub fn sync(&mut self) -> Result<(), Error> {
        self.vfs.sync()
    }
    pub fn writeback_deadline(&self) -> u64 {
        self.next_writeback_ns
    }
    pub fn poll_writeback(&mut self, now_ns: u64) -> Result<bool, Error> {
        if now_ns < self.next_writeback_ns {
            return Ok(false);
        }
        self.next_writeback_ns = now_ns.saturating_add(self.writeback_interval_ns);
        self.vfs.sync()?;
        Ok(true)
    }
    pub fn collect_once(&mut self) -> Result<bool, Error> {
        self.vfs.collect_once()
    }
    pub fn stats(&self) -> Stats {
        self.vfs.root_stats()
    }
    pub fn stats_path(&self, path: &str) -> Result<Stats, Error> {
        self.vfs.with(path, false, |filesystem, local| {
            filesystem.metadata(local)?;
            Ok(filesystem.stats())
        })
    }

    pub fn format_image(&mut self, image: &str, mib: u32) -> Result<(), Error> {
        self.vfs.format_image(image, mib)
    }
    pub fn mount_image(&mut self, image: &str, point: &str, readonly: bool) -> Result<(), Error> {
        self.vfs.mount_image(image, point, readonly)
    }
    pub fn unmount(&mut self, point: &str) -> Result<(), Error> {
        self.vfs.unmount(point)
    }
    pub fn mounts(&self) -> impl Iterator<Item = &MountInfo> {
        self.vfs.mounts()
    }
    pub fn mount_failures(&self) -> &[(usize, Error)] {
        &self.vfs.failures
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    mod managed;
    use super::*;
    use alloc::rc::Rc;
    use core::cell::{Cell, RefCell};
    use mfs1::BLOCK_SIZE;
    use microsystem_abi::{Message, Status, filesystem::mobile::*, protocol};
    use microsystem_identity::{MOBILE_DOCUMENTS, MOBILE_HOME, MOBILE_UID, Snapshot};

    #[derive(Clone)]
    struct Disk {
        blocks: Rc<RefCell<Vec<[u8; BLOCK_SIZE]>>>,
        // Fail the nth subsequent flush, then disarm. Zero disables faults.
        fail_flush_at: Rc<Cell<usize>>,
    }
    impl BlockDevice for Disk {
        fn block_count(&self) -> u64 {
            self.blocks.borrow().len() as u64
        }
        fn read_block(&mut self, block: u64, output: &mut [u8; BLOCK_SIZE]) -> Result<(), Error> {
            output.copy_from_slice(self.blocks.borrow().get(block as usize).ok_or(Error::Io)?);
            Ok(())
        }
        fn write_block(&mut self, block: u64, bytes: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
            *self
                .blocks
                .borrow_mut()
                .get_mut(block as usize)
                .ok_or(Error::Io)? = *bytes;
            Ok(())
        }
        fn flush(&mut self) -> Result<(), Error> {
            let remaining = self.fail_flush_at.get();
            self.fail_flush_at.set(remaining.saturating_sub(1));
            if remaining == 1 {
                Err(Error::Io)
            } else {
                Ok(())
            }
        }
    }

    fn prepared() -> (Disk, FileService<Disk>) {
        let disk = Disk {
            blocks: Rc::new(RefCell::new(alloc::vec![[0; BLOCK_SIZE]; 8192])),
            fail_flush_at: Rc::new(Cell::new(0)),
        };
        mfs1::format(disk.clone()).unwrap();
        let mut service = FileService::mount(disk.clone(), 0).unwrap();
        service.set_timestamp(1234);
        for path in ["/volumes", "/mnt", "/mnt/a", "/mnt/ab"] {
            service.mkdir(path).unwrap();
        }
        service.sync().unwrap();
        (disk, service)
    }

    fn mobile_fixture() -> (Disk, FileService<Disk>, Snapshot) {
        let (disk, mut fs) = prepared();
        let mut session = Snapshot::defaults([1; 32]);
        session.desktop_uid = MOBILE_UID;
        session.core_uids[6] = MOBILE_UID;
        fs.mkdir("/home").unwrap();
        for path in [MOBILE_HOME, MOBILE_DOCUMENTS] {
            fs.mkdir(path).unwrap();
            fs.chown(path, MOBILE_UID, MOBILE_UID).unwrap();
            fs.chmod(path, 0o700).unwrap();
        }
        fs.sync().unwrap();
        (disk, fs, session)
    }

    fn mobile_request(
        documents: &mut mobile::Documents,
        fs: &mut FileService<Disk>,
        session: &Snapshot,
        opcode: u16,
        words: [u64; 6],
        page: &mut [u8; PAGE],
    ) -> Result<[u64; 6], Status> {
        let mut request = Message::new(protocol::FILESYSTEM, opcode);
        request.words = words;
        let mut reply = Message::new(protocol::FILESYSTEM, opcode);
        documents.request(fs, session, &request, page, &mut reply, |_| {})?;
        Ok(reply.words)
    }

    #[test]
    fn mobile_revision_is_atomic_across_pages_and_retries_and_survives_remount() {
        let (disk, mut fs, mut session) = mobile_fixture();
        let mut documents = mobile::Documents::default();
        let mut page = [0; PAGE];
        let mut reply = Message::new(protocol::FILESYSTEM, SAVE);
        let mut request = Message::new(protocol::FILESYSTEM, SAVE);
        let epoch = session.mobile_user().unwrap().epoch as u64;
        let path = "/home/micro/Documents/note-1.txt";
        let body = "a".repeat(PAGE - 1) + "现场记录";
        request.words = [1, 0, 0, body.len() as u64, epoch, 0];
        page.copy_from_slice(&body.as_bytes()[..PAGE]);
        documents
            .request(&mut fs, &session, &request, &mut page, &mut reply, |_| {})
            .unwrap();
        assert_eq!(fs.read(path), Err(Error::NotFound));
        request.words[2] = PAGE as u64;
        page[..body.len() - PAGE].copy_from_slice(&body.as_bytes()[PAGE..]);
        documents
            .request(&mut fs, &session, &request, &mut page, &mut reply, |_| {})
            .unwrap();
        assert_eq!(reply.words[1], 1);
        let mut fs = FileService::mount(disk.clone(), 0).unwrap();
        assert_eq!(
            fs.read(path).unwrap(),
            alloc::format!("MSNOTE1 1\n{body}").as_bytes()
        );
        let attributes = fs.attributes(path).unwrap();
        assert_eq!((attributes.uid, attributes.mode), (MOBILE_UID, 0o600));

        request.words = [1, 1, 0, 3, epoch, 0];
        page[..3].copy_from_slice(b"new");
        for _ in 0..2 {
            documents
                .request(&mut fs, &session, &request, &mut page, &mut reply, |_| {})
                .unwrap();
            assert_eq!(reply.words[1], 2);
        }
        page[..3].copy_from_slice(b"old");
        assert_eq!(
            documents.request(&mut fs, &session, &request, &mut page, &mut reply, |_| {}),
            Err(Status::Busy)
        );
        request.opcode = SET_PREFERENCES;
        request.words = [6, 0, 0, 0, epoch, 0];
        documents
            .request(&mut fs, &session, &request, &mut page, &mut reply, |_| {})
            .unwrap();
        let mut fs = FileService::mount(disk, 0).unwrap();
        assert_eq!(fs.read(path).unwrap(), b"MSNOTE1 2\nnew");
        request.opcode = PREFERENCES;
        documents
            .request(&mut fs, &session, &request, &mut page, &mut reply, |_| {})
            .unwrap();
        assert_eq!(reply.words[0], 6);

        request.opcode = READ;
        request.words[0] = 1;
        session.set_enabled(MOBILE_UID, false).unwrap();
        session.set_enabled(MOBILE_UID, true).unwrap();
        assert_eq!(
            documents.request(&mut fs, &session, &request, &mut page, &mut reply, |_| {}),
            Err(Status::AccessDenied)
        );
    }

    #[test]
    fn mobile_draft_round_trips_empty_and_full_utf8_bodies_without_touching_newer_notes() {
        let (disk, mut fs, session) = mobile_fixture();
        let epoch = u64::from(session.mobile_user().unwrap().epoch);
        let mut docs = mobile::Documents::default();
        let mut page = [0; PAGE];
        let draft = "/home/micro/.mobile-draft";
        let note = "/home/micro/Documents/note-2.txt";
        let first = [0, 0, 0, 0, epoch, 0];
        mobile_request(
            &mut docs,
            &mut fs,
            &session,
            SAVE_DRAFT,
            [2, 0, 0, 0, epoch, 0],
            &mut page,
        )
        .unwrap();
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, DRAFT, first, &mut page).unwrap(),
            [0, 0, 0, 2, 0, 0]
        );
        assert_eq!(fs.read(draft).unwrap(), b"MSDRAFT1 2 0 0 0\n");
        let attr = fs.attributes(draft).unwrap();
        assert_eq!((attr.uid, attr.mode), (MOBILE_UID, 0o600));

        let body = "x".repeat(PAGE - 1) + "中" + &"y".repeat(MAX_BYTES - PAGE - 2);
        let position = (13 << 32) | (PAGE as u64 + 2);
        for (i, chunk) in body.as_bytes().chunks_exact(PAGE).enumerate() {
            page.copy_from_slice(chunk);
            let words = [2, 1, (i * PAGE) as u64, MAX_BYTES as u64, epoch, position];
            let reply =
                mobile_request(&mut docs, &mut fs, &session, SAVE_DRAFT, words, &mut page).unwrap();
            assert_eq!(reply[0], PAGE as u64);
            if (i + 1) * PAGE < MAX_BYTES {
                assert_eq!(fs.read(draft).unwrap(), b"MSDRAFT1 2 0 0 0\n");
            }
        }
        drop(fs);
        let mut fs = FileService::mount(disk.clone(), 0).unwrap();
        let mut docs = mobile::Documents::default();
        let mut newer = fs.read(draft).unwrap();
        *newer.last_mut().unwrap() = b'z';
        let mut words = first;
        let mut read = Vec::new();
        while read.len() < MAX_BYTES {
            let reply =
                mobile_request(&mut docs, &mut fs, &session, DRAFT, words, &mut page).unwrap();
            assert_eq!(reply, [PAGE as u64, 1, MAX_BYTES as u64, 2, position, 0]);
            read.extend_from_slice(&page);
            if read.len() == PAGE {
                // Same ID, version, cursor and length. A second fetch would
                // otherwise mix two different bodies across the page split.
                fs.write(draft, &newer).unwrap();
                fs.fsync(draft).unwrap();
            }
            words = [
                reply[3],
                reply[1],
                read.len() as u64,
                reply[2],
                epoch,
                reply[4],
            ];
        }
        assert_eq!(read, body.as_bytes());
        for base in [0, 1] {
            page[..3].copy_from_slice(if base == 0 { b"old" } else { b"new" });
            mobile_request(
                &mut docs,
                &mut fs,
                &session,
                SAVE,
                [2, base, 0, 3, epoch, 0],
                &mut page,
            )
            .unwrap();
        }
        page[..3].copy_from_slice(b"old");
        assert_eq!(
            mobile_request(
                &mut docs,
                &mut fs,
                &session,
                SAVE,
                [2, 1, 0, 3, epoch, 0],
                &mut page
            ),
            Err(Status::Busy)
        );
        assert_eq!(fs.read(note).unwrap(), b"MSNOTE1 2\nnew");
        assert_eq!(fs.read(draft).unwrap(), newer);

        let staging = "/home/micro/.mobile-draft.pending";
        fs.write(staging, b"interrupted stage").unwrap();
        fs.fsync(staging).unwrap();
        for _ in 0..2 {
            mobile_request(&mut docs, &mut fs, &session, CLEAR_DRAFT, first, &mut page).unwrap();
        }
        let fs = FileService::mount(disk, 0).unwrap();
        assert_eq!(fs.read(draft), Err(Error::NotFound));
        assert_eq!(fs.read(staging), Err(Error::NotFound));
        assert_eq!(fs.read(note).unwrap(), b"MSNOTE1 2\nnew");
    }

    #[test]
    fn mobile_draft_rejects_invalid_cursor_partial_replay_and_stale_epoch() {
        let (_, mut fs, mut session) = mobile_fixture();
        let epoch = u64::from(session.mobile_user().unwrap().epoch);
        let mut docs = mobile::Documents::default();
        let mut page = [0; PAGE];
        page[..3].copy_from_slice("中".as_bytes());
        let draft = "/home/micro/.mobile-draft";
        assert_eq!(
            mobile_request(
                &mut docs,
                &mut fs,
                &session,
                SAVE_DRAFT,
                [1, 0, 0, 3, epoch, 1],
                &mut page
            ),
            Err(Status::Invalid)
        );
        let mut words = [1, 0, 0, PAGE as u64 + 1, epoch, 0];
        page.fill(b'a');
        mobile_request(&mut docs, &mut fs, &session, SAVE_DRAFT, words, &mut page).unwrap();
        words[2] = PAGE as u64;
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, SAVE, words, &mut page),
            Err(Status::Invalid)
        );
        words[2] = 0;
        mobile_request(&mut docs, &mut fs, &session, SAVE_DRAFT, words, &mut page).unwrap();
        session.set_enabled(MOBILE_UID, false).unwrap();
        session.set_enabled(MOBILE_UID, true).unwrap();
        words[2] = PAGE as u64;
        for opcode in [SAVE_DRAFT, DRAFT, CLEAR_DRAFT, SET_PREFERENCES, PREFERENCES] {
            assert_eq!(
                mobile_request(&mut docs, &mut fs, &session, opcode, words, &mut page),
                Err(Status::AccessDenied)
            );
        }
        words[4] = u64::from(session.mobile_user().unwrap().epoch);
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, SAVE_DRAFT, words, &mut page),
            Err(Status::Invalid)
        );
        assert_eq!(fs.read(draft), Err(Error::NotFound));
        assert_eq!(
            fs.read("/home/micro/Documents/note-1.txt"),
            Err(Error::NotFound)
        );
    }

    #[test]
    fn mobile_draft_flush_failure_preserves_previous_commit_and_clear_can_retry() {
        let (disk, mut fs, session) = mobile_fixture();
        let epoch = u64::from(session.mobile_user().unwrap().epoch);
        let mut docs = mobile::Documents::default();
        let mut page = [0; PAGE];
        let words = [1, 3, 0, 3, epoch, 3];
        let draft = "/home/micro/.mobile-draft";
        page[..3].copy_from_slice(b"old");
        mobile_request(&mut docs, &mut fs, &session, SAVE_DRAFT, words, &mut page).unwrap();
        page[..3].copy_from_slice(b"new");
        disk.fail_flush_at.set(1);
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, SAVE_DRAFT, words, &mut page),
            Err(Status::Io)
        );
        drop(fs);
        let mut fs = FileService::mount(disk.clone(), 0).unwrap();
        assert_eq!(fs.read(draft).unwrap(), b"MSDRAFT1 1 3 3 0\nold");
        disk.fail_flush_at.set(1);
        let clear = [0, 0, 0, 0, epoch, 0];
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, CLEAR_DRAFT, clear, &mut page),
            Err(Status::Io)
        );
        disk.fail_flush_at.set(1);
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, DRAFT, clear, &mut page),
            Err(Status::Io)
        );
        mobile_request(&mut docs, &mut fs, &session, CLEAR_DRAFT, clear, &mut page).unwrap();
        drop(fs);
        assert_eq!(
            FileService::mount(disk, 0).unwrap().read(draft),
            Err(Error::NotFound)
        );
    }

    #[test]
    fn mobile_preferences_preserve_v1_and_persist_extended_flags_independently() {
        let (disk, mut fs, session) = mobile_fixture();
        let epoch = u64::from(session.mobile_user().unwrap().epoch);
        let mut docs = mobile::Documents::default();
        let mut page = [0; PAGE];
        let path = "/home/micro/.mobile-settings";
        let first = [0, 0, 0, 0, epoch, 0];
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, PREFERENCES, first, &mut page).unwrap()[0],
            1
        );
        for (bits, expected) in [
            (6, "MSPREF1 0 1 1\n"),
            (8, "MSPREF2 0 0 0 1 0 0\n"),
            (16, "MSPREF2 0 0 0 0 1 0\n"),
            (32, "MSPREF2 0 0 0 0 0 1\n"),
            (63, "MSPREF2 1 1 1 1 1 1\n"),
            (1, "MSPREF1 1 0 0\n"),
        ] {
            mobile_request(
                &mut docs,
                &mut fs,
                &session,
                SET_PREFERENCES,
                [bits, 0, 0, 0, epoch, 0],
                &mut page,
            )
            .unwrap();
            fs = FileService::mount(disk.clone(), 0).unwrap();
            assert_eq!(fs.read(path).unwrap(), expected.as_bytes());
            assert_eq!(
                mobile_request(&mut docs, &mut fs, &session, PREFERENCES, first, &mut page)
                    .unwrap()[0],
                bits
            );
        }
        fs.write(path, b"MSPREF2 1 1 1\n").unwrap();
        assert_eq!(
            mobile_request(&mut docs, &mut fs, &session, PREFERENCES, first, &mut page),
            Err(Status::Corrupt)
        );
    }

    #[test]
    fn mounted_images_preserve_namespace_metadata_and_readonly_after_restart() {
        let (disk, mut service) = prepared();
        for name in ["a", "ab"] {
            let image = alloc::format!("/volumes/{name}.img");
            let point = alloc::format!("/mnt/{name}");
            service.format_image(&image, 3).unwrap();
            service.mount_image(&image, &point, false).unwrap();
        }
        service.write("/mnt/a/note", b"first").unwrap();
        service.chmod("/mnt/a/note", 0o600).unwrap();
        service.chown("/mnt/a/note", 42, 7).unwrap();
        service.fsync("/mnt/a/note").unwrap();
        service.write("/mnt/ab/note", b"second").unwrap();
        service.fsync("/mnt/ab/note").unwrap();
        assert_eq!(service.list("/mnt/a").unwrap(), ["/mnt/a/note"]);
        assert_eq!(service.read("/mnt/ab/note").unwrap(), b"second");
        assert_eq!(
            service.stats_path("/mnt/a/note").unwrap().total_blocks,
            3 * 1024 * 1024 / BLOCK_SIZE as u64
        );
        assert_eq!(service.stats_path("/missing"), Err(Error::NotFound));
        assert_eq!(
            service.rename("/mnt/a/note", "/mnt/ab/new"),
            Err(Error::CrossDevice)
        );
        assert_eq!(
            service.write("/volumes/a.img", b"corrupt"),
            Err(Error::Busy)
        );
        assert_eq!(service.rename("/volumes", "/moved"), Err(Error::Busy));
        assert_eq!(service.unlink("/mnt/a"), Err(Error::Busy));
        drop(service);
        let mut service = FileService::mount(disk.clone(), 0).unwrap();
        assert!(service.mount_failures().is_empty());
        assert_eq!(service.mounts().count(), 2);
        assert_eq!(service.read("/mnt/a/note").unwrap(), b"first");
        let attributes = service.attributes("/mnt/a/note").unwrap();
        assert_eq!(
            (
                attributes.uid,
                attributes.gid,
                attributes.mode,
                attributes.created
            ),
            (42, 7, 0o600, 1234)
        );
        service.unmount("/mnt/a").unwrap();
        assert_eq!(service.read("/mnt/a/note"), Err(Error::NotFound));
        service
            .mount_image("/volumes/a.img", "/mnt/a", true)
            .unwrap();
        assert_eq!(
            service.write("/mnt/a/note", b"denied"),
            Err(Error::ReadOnly)
        );
        assert_eq!(
            service.append("/mnt/a/note", b"denied"),
            Err(Error::ReadOnly)
        );
        assert_eq!(service.chmod("/mnt/a/note", 0o777), Err(Error::ReadOnly));
        drop(service);
        let service = FileService::mount(disk, 0).unwrap();
        assert_eq!(service.read("/mnt/a/note").unwrap(), b"first");
        assert!(
            service
                .mounts()
                .any(|mount| mount.point == "/mnt/a" && mount.readonly)
        );
    }

    #[test]
    fn mounted_rename_counts_the_mount_point_in_the_path_limit() {
        let (disk, mut service) = prepared();
        service.format_image("/volumes/a.img", 3).unwrap();
        service
            .mount_image("/volumes/a.img", "/mnt/a", false)
            .unwrap();
        service.mkdir("/mnt/a/d").unwrap();
        let path = alloc::format!("/mnt/a/d/{}", "x".repeat(246));
        service.write(&path, b"last byte").unwrap();
        assert_eq!(
            service.rename("/mnt/a/d", "/mnt/a/dd"),
            Err(Error::NameTooLong)
        );
        service.fsync(&path).unwrap();
        drop(service);
        let restored = FileService::mount(disk, 0).unwrap();
        assert_eq!(restored.read(&path).unwrap(), b"last byte");
    }

    #[test]
    fn nested_mount_commits_parent_and_refuses_parent_unmount() {
        let (disk, mut service) = prepared();
        service.format_image("/volumes/a.img", 3).unwrap();
        service.format_image("/volumes/b.img", 3).unwrap();
        service
            .mount_image("/volumes/a.img", "/mnt/a", false)
            .unwrap();
        service.mkdir("/mnt/a/nested").unwrap();
        service
            .mount_image("/volumes/b.img", "/mnt/a/nested", false)
            .unwrap();
        service.write("/mnt/a/nested/note", b"nested").unwrap();
        service.fsync("/mnt/a/nested/note").unwrap();
        assert_eq!(service.unmount("/mnt/a"), Err(Error::Busy));
        drop(service);
        let mut restored = FileService::mount(disk, 0).unwrap();
        assert!(restored.mount_failures().is_empty());
        assert_eq!(restored.read("/mnt/a/nested/note").unwrap(), b"nested");
        restored.unmount("/mnt/a/nested").unwrap();
        restored.unmount("/mnt/a").unwrap();
        assert_eq!(restored.mounts().count(), 0);
    }

    #[test]
    fn invalid_stored_mount_preserves_root_and_valid_entries() {
        let (disk, mut service) = prepared();
        service.mkdir("/.system").unwrap();
        service.format_image("/volumes/a.img", 3).unwrap();
        service
            .write(
                "/.system/volumes.mounts",
                b"/missing.img\t/mnt/ab\trw\n/volumes/a.img\t/mnt/a\trw\n",
            )
            .unwrap();
        service.sync().unwrap();
        drop(service);
        let mut service = FileService::mount(disk, 0).unwrap();
        assert_eq!(service.mounts().count(), 1);
        assert_eq!(service.mount_failures(), &[(1, Error::NotFound)]);
        service.write("/root-proof", b"available").unwrap();
        service.fsync("/root-proof").unwrap();
        assert_eq!(service.read("/root-proof").unwrap(), b"available");
        service.unmount("/mnt/a").unwrap();
        assert!(service.mount_failures().is_empty());
    }
    #[test]
    fn user_access_preserves_ancestor_search_ownership_and_reader_restrictions() {
        use microsystem_identity::{Actor, OPERATOR, READER};
        let (_, mut fs) = prepared();
        fs.mkdir("/private").unwrap();
        fs.chown("/private", 1000, 1000).unwrap();
        fs.chmod("/private", 0o700).unwrap();
        fs.write("/private/public", b"secret through private directory")
            .unwrap();
        fs.chmod("/private/public", 0o644).unwrap();
        let alice = Actor {
            uid: 1000,
            gid: 1000,
            role: OPERATOR,
        };
        let bob = Actor {
            uid: 1001,
            gid: 1001,
            role: OPERATOR,
        };
        assert!(
            access::authorize(&fs, alice, Operation::Read as u16, "/private/public", &[]).is_ok()
        );
        assert_eq!(
            access::authorize(&fs, bob, Operation::Read as u16, "/private/public", &[]),
            Err(microsystem_abi::Status::AccessDenied)
        );
        fs.mkdir("/shared").unwrap();
        fs.chmod("/shared", 0o777).unwrap();
        assert!(access::authorize(&fs, bob, Operation::Write as u16, "/shared/new", &[]).is_ok());
        fs.write("/shared/new", b"owned").unwrap();
        access::own_created(&mut fs, bob, "/shared/new").unwrap();
        assert_eq!(fs.attributes("/shared/new").unwrap().uid, 1001);
        assert_eq!(
            access::authorize(&fs, alice, Operation::Write as u16, "/shared/new", &[]),
            Err(microsystem_abi::Status::AccessDenied)
        );
        let reader = Actor {
            role: READER,
            ..bob
        };
        assert_eq!(
            access::authorize(&fs, reader, Operation::Write as u16, "/shared/new", &[]),
            Err(microsystem_abi::Status::AccessDenied)
        );
        assert_eq!(
            access::authorize(&fs, bob, Operation::Chown as u16, "/shared/new", &[]),
            Err(microsystem_abi::Status::AccessDenied)
        );
        assert_eq!(
            access::authorize(
                &fs,
                bob,
                Operation::Rename as u16,
                "/shared/new",
                b"/private/stolen"
            ),
            Err(microsystem_abi::Status::AccessDenied)
        );
        assert!(
            access::authorize(
                &fs,
                Actor::SYSTEM,
                Operation::Read as u16,
                "/private/public",
                &[]
            )
            .is_ok()
        );
    }
}
