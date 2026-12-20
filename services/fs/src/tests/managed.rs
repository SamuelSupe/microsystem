use super::*;
use crate::mobile::apps::Registry;
use alloc::format;

type Reply = ([u64; 6], String);

#[derive(Clone, Copy)]
struct Client {
    slot: u64,
    token: u64,
    pid: u64,
}
const A: Client = Client {
    slot: 1,
    token: 111,
    pid: 14,
};
const B: Client = Client {
    slot: 2,
    token: 222,
    pid: 15,
};
const NOTE: &str = "/home/micro/Documents/note-1.txt";

struct Device {
    disk: Disk,
    fs: FileService<Disk>,
    snapshot: Snapshot,
    registry: Registry,
    now: u64,
}

impl Device {
    fn new() -> Self {
        let (disk, mut fs, snapshot) = mobile_fixture();
        fs.mkdir("/.system").unwrap();
        fs.mkdir("/.system/managed").unwrap();
        for (name, bytes) in [
            (
                "1-1",
                &include_bytes!("../../../../assets/msapp/tests/1-1.msapp")[..],
            ),
            (
                "1-2",
                &include_bytes!("../../../../assets/msapp/tests/1-2.msapp")[..],
            ),
            (
                "2-1",
                &include_bytes!("../../../../assets/msapp/tests/2-1.msapp")[..],
            ),
        ] {
            fs.write(&format!("/.system/managed/{name}.msapp"), bytes)
                .unwrap();
        }
        fs.write(NOTE, "MSNOTE1 1\n正文".as_bytes()).unwrap();
        fs.chown(NOTE, MOBILE_UID, MOBILE_UID).unwrap();
        fs.sync().unwrap();
        Self {
            disk,
            fs,
            snapshot,
            registry: Registry::default(),
            now: 100,
        }
    }

    fn reboot(&mut self) {
        self.registry = Registry::default();
        self.fs = FileService::mount(self.disk.clone(), self.now).unwrap();
    }

    fn call(
        &mut self,
        app: Client,
        opcode: u16,
        arg: u64,
        aux: u64,
        body: &str,
    ) -> Result<Reply, Status> {
        let mut request = Message::new(protocol::FILESYSTEM, opcode);
        let mut reply = Message::new(protocol::FILESYSTEM, opcode);
        let epoch = self.snapshot.uid(MOBILE_UID).unwrap().epoch as u64;
        request.words = [app.slot, app.token, app.pid, arg, epoch, aux];
        let mut page = [0; PAGE];
        page[..body.len()].copy_from_slice(body.as_bytes());
        self.registry.request(
            &mut self.fs,
            &self.snapshot,
            &request,
            &mut page,
            &mut reply,
            self.now,
            |_| {},
        )?;
        let data = String::from_utf8(page[..reply.words[0] as usize].to_vec()).unwrap();
        Ok((reply.words, data))
    }

    fn status(&mut self, app: Client) -> [u64; 6] {
        self.call(app, APP_INFO, 0, 0, "").unwrap().0
    }

    fn stage(&mut self, app: Client, version: u64) {
        let info = self.call(app, APP_INSPECT, version, 0, "").unwrap().0;
        assert_eq!(info[1], version);
        self.call(app, APP_STAGE, version, info[2], "").unwrap();
    }

    fn launch(&mut self, app: Client) -> Reply {
        self.registry
            .register(
                &mut self.fs,
                &self.snapshot,
                app.slot,
                MOBILE_UID.into(),
                app.token,
            )
            .unwrap();
        let path = format!("/.system/managed/{}.mica", app.slot);
        let bytes = self
            .registry
            .entry(&self.snapshot, app.slot, app.token, app.pid, &path)
            .unwrap();
        assert!(bytes.starts_with(b"--!mica 1\n--!allow gui.window\n"));
        self.call(app, APP_START, 0, 0, "").unwrap()
    }

    fn install(&mut self, app: Client, version: u64, body: &str) {
        self.stage(app, version);
        let (info, data) = self.launch(app);
        assert_eq!(info[4], 1);
        assert!(data.is_empty());
        self.call(app, APP_CONFIRM, body.len() as u64, 0, body)
            .unwrap();
    }

    fn grant(&mut self, app: Client, mode: u64) -> u64 {
        self.call(app, APP_GRANT, 1, mode, "").unwrap().0[4]
    }
}

#[test]
fn trial_requires_approved_verified_package_and_preserves_rollback_data() {
    let mut d = Device::new();
    d.install(A, 1, "A1\n原始");
    assert_eq!(d.call(A, APP_GRANT, 1, 2, ""), Err(Status::AccessDenied));
    d.registry.unregister(A.token);
    d.call(A, APP_INSPECT, 2, 0, "").unwrap();
    assert_eq!(d.call(A, APP_STAGE, 2, 1, ""), Err(Status::AccessDenied));
    let inbox = "/.system/managed/1-2.msapp";
    let signed = d.fs.read(inbox).unwrap();
    d.call(A, APP_INSPECT, 2, 0, "").unwrap();
    let mut altered = signed.clone();
    altered[72] ^= 1;
    d.fs.write(inbox, &altered).unwrap();
    assert_eq!(d.call(A, APP_STAGE, 2, 3, ""), Err(Status::AccessDenied));
    assert_eq!(d.call(A, APP_INSPECT, 2, 0, ""), Err(Status::AccessDenied));
    d.fs.write(inbox, &signed).unwrap();
    d.stage(A, 2);
    assert_eq!(d.launch(A).1, "A1\n原始");
    assert_eq!(d.call(A, APP_GRANT, 1, 2, ""), Err(Status::AccessDenied));
    d.call(A, APP_ABORT, 0, 0, "").unwrap();
    assert_eq!(d.call(A, APP_CONFIRM, 0, 0, ""), Err(Status::AccessDenied));
    assert_eq!(d.status(A)[1], 1);
    d.stage(A, 2);
    d.launch(A);
    d.call(A, APP_CONFIRM, 4, 0, "A2\nx").unwrap();
    d.call(A, APP_PRIVATE, 5, 0, "A2\nyz").unwrap();
    d.reboot();
    assert_eq!(d.status(A), [0, 2, 3, 2, 1, 0]);
    assert_eq!(d.launch(A).1, "A2\nyz");
    d.registry.unregister(A.token);
    d.call(A, APP_ROLLBACK, 0, 0, "").unwrap();
    let (info, old) = d.launch(A);
    assert_eq!((info[1], info[3], info[4]), (1, 1, 1));
    assert_eq!(old, "A1\n原始");
    d.call(A, APP_CONFIRM, old.len() as u64, 0, &old).unwrap();
    d.reboot();
    assert_eq!(d.status(A), [0, 1, 1, 1, 0, 0]);
    assert_eq!(d.launch(A).1, old);
}

#[test]
fn apps_cannot_reuse_grants_after_revocation_expiry_epoch_change_or_pid_reuse() {
    let mut d = Device::new();
    d.install(A, 1, "A1\na");
    d.install(B, 1, "B1\nb");
    let once = d.grant(A, 1);
    for wrong in [
        B,
        Client { slot: 2, ..A },
        Client { pid: 15, ..A },
        Client { token: 222, ..A },
    ] {
        assert_eq!(
            d.call(wrong, APP_READ, once, 0, ""),
            Err(Status::AccessDenied)
        );
    }
    assert_eq!(
        d.registry.entry(
            &d.snapshot,
            A.slot,
            A.token,
            B.pid,
            "/.system/managed/1.mica"
        ),
        Err(Status::AccessDenied)
    );
    assert_eq!(
        d.registry.entry(
            &d.snapshot,
            A.slot,
            A.token,
            A.pid,
            "/.system/managed/2.mica"
        ),
        Err(Status::AccessDenied)
    );
    assert_eq!(d.call(A, APP_READ, once, 0, "").unwrap().1, "正文");
    assert_eq!(d.call(A, APP_READ, once, 0, ""), Err(Status::AccessDenied));
    let active = d.grant(A, 3);
    d.now += 300_000_000_000 - 1;
    for _ in 0..2 {
        assert_eq!(d.call(A, APP_READ, active, 0, "").unwrap().1, "正文");
    }
    d.now += 1;
    assert_eq!(
        d.call(A, APP_READ, active, 0, ""),
        Err(Status::AccessDenied)
    );
    let handle = d.grant(A, 3);
    d.call(A, APP_REVOKE, 0, 0, "").unwrap();
    assert_eq!(
        d.call(A, APP_READ, handle, 0, ""),
        Err(Status::AccessDenied)
    );
    let handle = d.grant(A, 3);
    d.registry.unregister(A.token);
    let reused = Client { token: 444, ..A };
    assert_eq!(d.launch(reused).1, "A1\na");
    assert_eq!(d.call(A, APP_START, 0, 0, ""), Err(Status::AccessDenied));
    assert_eq!(
        d.call(reused, APP_READ, handle, 0, ""),
        Err(Status::AccessDenied)
    );
    assert_eq!(d.call(B, APP_START, 0, 0, "").unwrap().1, "B1\nb");
    let handle = d.grant(B, 3);
    d.snapshot.set_enabled(MOBILE_UID, false).unwrap();
    assert_eq!(
        d.call(B, APP_READ, handle, 0, ""),
        Err(Status::AccessDenied)
    );
    d.snapshot.set_enabled(MOBILE_UID, true).unwrap();
    assert_eq!(
        d.call(B, APP_READ, handle, 0, ""),
        Err(Status::AccessDenied)
    );
}

#[test]
fn single_write_checks_mode_and_revision_uninstall_preserves_document() {
    let mut d = Device::new();
    d.install(A, 2, "A2\na");
    let handle = d.grant(A, 2);
    assert_eq!(
        d.call(A, APP_READ, handle, 0, ""),
        Err(Status::AccessDenied)
    );
    d.fs.write(NOTE, "MSNOTE1 2\n外部修改".as_bytes()).unwrap();
    assert_eq!(d.call(A, APP_WRITE, handle, 1, "x"), Err(Status::Busy));
    assert_eq!(
        d.call(A, APP_WRITE, handle, 1, "x"),
        Err(Status::AccessDenied)
    );
    let write = d.grant(A, 2);
    assert_eq!(d.call(A, APP_WRITE, write, 6, "更新").unwrap().0[4], 3);
    assert_eq!(
        d.call(A, APP_WRITE, write, 6, "重复"),
        Err(Status::AccessDenied)
    );
    assert_eq!(d.call(A, APP_PRIVATE, 4097, 0, ""), Err(Status::NoSpace));
    d.registry.unregister(A.token);
    d.call(A, APP_UNINSTALL, 0, 0, "").unwrap();
    d.reboot();
    assert_eq!(d.status(A)[1], 0);
    assert_eq!(d.fs.read(NOTE).unwrap(), "MSNOTE1 3\n更新".as_bytes());
    d.install(A, 1, "A1\n");
}

#[test]
fn interrupted_upgrade_publishes_only_a_matching_package_and_data_pair() {
    // MFS writes two barriers for staging and two for the atomic rename.
    // Remount the block image immediately after each failed barrier, without
    // syncing any queued writes from the abandoned mount.
    for fail_at in 1..=4 {
        let mut d = Device::new();
        d.install(A, 1, "A1\na");
        d.registry.unregister(A.token);
        d.stage(A, 2);
        d.launch(A);
        d.disk.fail_flush_at.set(fail_at);
        assert_eq!(d.call(A, APP_CONFIRM, 4, 0, "A2\nb"), Err(Status::Io));
        d.reboot();
        let (info, private) = d.launch(A);
        let expected = if fail_at < 4 {
            (1, 1, "A1\na")
        } else {
            (2, 2, "A2\nb")
        };
        assert_eq!((info[1], info[3], private.as_str()), expected);
        assert_eq!(info[4], 0);
    }
}

#[test]
fn new_shell_cancels_unlaunched_trial_and_invalidates_active_credentials() {
    let mut d = Device::new();
    d.install(B, 1, "B1\na");
    let handle = d.grant(B, 3);
    d.stage(A, 1);
    d.registry.new_shell();
    assert_eq!(
        d.call(B, APP_READ, handle, 0, ""),
        Err(Status::AccessDenied)
    );
    assert_eq!(
        d.registry
            .register(&mut d.fs, &d.snapshot, A.slot, MOBILE_UID.into(), A.token),
        Err(Status::NotFound)
    );
    assert_eq!(d.launch(Client { token: 333, ..B }).1, "B1\na");
    d.install(A, 1, "A1\na");
}

#[test]
fn uninstall_after_an_interrupted_switch_removes_both_files_even_after_a_retry() {
    let mut d = Device::new();
    d.install(A, 1, "A1\na");
    d.registry.unregister(A.token);
    d.stage(A, 2);
    d.launch(A);
    d.disk.fail_flush_at.set(3);
    assert_eq!(d.call(A, APP_CONFIRM, 4, 0, "A2\nb"), Err(Status::Io));
    d.reboot();
    let owner =
        d.fs.list("/.system/managed")
            .unwrap()
            .into_iter()
            .find(|path| path.contains("/u1000-"))
            .unwrap();
    let dir = format!("{owner}/org.microsystem.capture");
    let actor = d.snapshot.mobile_user().unwrap().actor();
    for path in [format!("{dir}/state.pending"), format!("{dir}/state")] {
        assert_eq!(d.fs.attributes(&path).unwrap().mode, 0o600);
        assert_eq!(
            access::authorize(&d.fs, actor, Operation::Read as u16, &path, &[]),
            Err(Status::AccessDenied)
        );
    }
    d.disk.fail_flush_at.set(1);
    assert_eq!(d.call(A, APP_UNINSTALL, 0, 0, ""), Err(Status::Io));
    d.call(A, APP_UNINSTALL, 0, 0, "").unwrap();
    d.reboot();
    assert_eq!(d.fs.metadata(&dir), Err(Error::NotFound));
    assert_eq!(d.status(A)[1], 0);
    d.install(A, 1, "A1\na");
}

#[test]
fn retry_after_failed_publish_keeps_the_original_rollback_snapshot() {
    for fail_at in 1..=4 {
        let mut d = Device::new();
        d.install(A, 1, "A1\na");
        d.registry.unregister(A.token);
        d.stage(A, 2);
        d.launch(A);
        d.disk.fail_flush_at.set(fail_at);
        assert_eq!(d.call(A, APP_CONFIRM, 4, 0, "A2\nb"), Err(Status::Io));
        d.call(A, APP_CONFIRM, 4, 0, "A2\nb").unwrap();
        d.reboot();
        assert_eq!(d.status(A), [0, 2, 3, 2, 1, 0]);
        assert_eq!(d.launch(A).1, "A2\nb");
        d.registry.unregister(A.token);
        d.call(A, APP_ROLLBACK, 0, 0, "").unwrap();
        assert_eq!(d.launch(A).1, "A1\na");
    }
}
