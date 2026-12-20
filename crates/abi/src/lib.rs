#![no_std]

pub const ABI_VERSION: u16 = 1;
pub const MESSAGE_WORDS: usize = 6;
pub const MESSAGE_CAPS: usize = 4;
pub const MESSAGE_CAP_MOVE_SHIFT: usize = 12;
pub const MESSAGE_CAP_MOVE_MASK: u16 = ((1 << MESSAGE_CAPS) - 1) << MESSAGE_CAP_MOVE_SHIFT;
pub const DEADLINE_INFINITE: u64 = 0;

pub const fn message_cap_move(index: usize) -> u16 {
    if index < MESSAGE_CAPS {
        1 << (MESSAGE_CAP_MOVE_SHIFT + index)
    } else {
        0
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct CapHandle(pub u32);

impl CapHandle {
    pub const INVALID: Self = Self(0);

    pub const fn from_parts(slot: u16, generation: u16) -> Self {
        Self(((generation as u32) << 16) | slot as u32)
    }

    pub const fn slot(self) -> usize {
        (self.0 & 0xffff) as usize
    }

    pub const fn generation(self) -> u16 {
        (self.0 >> 16) as u16
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rights(pub u32);

impl Rights {
    pub const NONE: Self = Self(0);
    pub const READ: Self = Self(1 << 0);
    pub const WRITE: Self = Self(1 << 1);
    pub const EXECUTE: Self = Self(1 << 2);
    pub const GRANT: Self = Self(1 << 3);
    pub const MANAGE: Self = Self(1 << 4);
    pub const MAP: Self = Self(1 << 5);
    pub const ACK: Self = Self(1 << 6);
    pub const ALL: Self = Self(u32::MAX);

    pub const fn contains(self, required: Self) -> bool {
        self.0 & required.0 == required.0
    }

    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectType {
    Task = 1,
    Thread = 2,
    Frame = 3,
    Endpoint = 4,
    Notification = 5,
    Irq = 6,
    MmioRegion = 7,
    MemoryPool = 8,
    DmaDomain = 9,
    SystemControl = 10,
    FrameRegion = 11,
    SystemInfo = 12,
    NetworkDevice = 13,
    RandomSource = 14,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message {
    pub protocol: u16,
    pub version: u16,
    pub opcode: u16,
    pub flags: u16,
    pub words: [u64; MESSAGE_WORDS],
    pub caps: [CapHandle; MESSAGE_CAPS],
}

impl Message {
    pub const fn new(protocol: u16, opcode: u16) -> Self {
        Self {
            protocol,
            version: ABI_VERSION,
            opcode,
            flags: 0,
            words: [0; MESSAGE_WORDS],
            caps: [CapHandle::INVALID; MESSAGE_CAPS],
        }
    }
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Syscall {
    Yield = 0,
    Exit = 1,
    IpcCall = 2,
    IpcRecv = 3,
    IpcReplyRecv = 4,
    NotificationWait = 5,
    CapCopy = 6,
    CapMove = 7,
    CapDelete = 8,
    CapRevoke = 9,
    ObjectCreate = 10,
    FrameMap = 11,
    FrameUnmap = 12,
    ThreadStart = 13,
    IrqBind = 14,
    IrqAck = 15,
    DmaMap = 16,
    DmaUnmap = 17,
    ClockNow = 18,
    DebugWrite = 19,
    ThreadStatus = 20,
    ThreadKill = 21,
    SystemControl = 22,
    NotificationSignal = 23,
    SystemStats = 24,
    GuiPresent = 25,
    GuiInput = 26,
    NetReceive = 27,
    NetSend = 28,
    RandomFill = 29,
    ThreadStartEx = 30,
    ClockRealtime = 31,
    IpcTryCall = 32,
    IpcPollReply = 33,
    NotificationPoll = 34,
    ServiceStatus = 35,
    ServiceStop = 36,
    VirtualMap = 37,
    VirtualUnmap = 38,
    VirtualProtect = 39,
    VirtualStats = 40,
    VirtualResize = 41,
    ThreadStartNative = 42,
    VirtualCommit = 43,
    NetworkInterfaceInfo = 44,
    IpcPeer = 45,
    IpcTryRecv = 46,
    SleepUntil = 47,
    NotificationWaitMasked = 48,
    GuiRotate = 49,
    MobileTask = 50,
}

/// Windowd only. PID and per-launch token identify one dynamic Mica GUI session.
pub mod mobile_task {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    #[repr(u64)]
    pub enum Operation {
        Inspect = 0,
        Freeze = 1,
        Thaw = 2,
        Reclaim = 3,
    }

    pub const SYNC_IPC: u32 = 1;
    pub const ASYNC_IPC: u32 = 2;
    pub const DEVICE: u32 = 4;
    pub const RUNNING: u32 = 8;

    /// shared_pages includes gui_pages. CPU ticks aggregate both processors.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    #[repr(C)]
    pub struct InfoV1 {
        pub version: u32,
        pub frozen: u32,
        pub dispatches: u64,
        pub cpu_ticks: u64,
        pub wakeups: u64,
        pub anonymous_pages: u32,
        pub shared_pages: u32,
        pub gui_pages: u32,
        pub free_pages: u32,
        pub blockers: u32,
        pub reserved: u32,
    }
}

/// SleepUntil flag for servers that poll more than one owned endpoint.
pub const SLEEP_WAKE_ON_IPC: u64 = 1;

#[repr(u64)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemControlOperation {
    ActivatePci = 1,
    Poweroff = 2,
    Reboot = 3,
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok = 0,
    Invalid = -1,
    BadCapability = -2,
    AccessDenied = -3,
    NotFound = -4,
    NoMemory = -5,
    Busy = -6,
    TimedOut = -7,
    Fault = -8,
    NotSupported = -9,
    Io = -10,
    NoSpace = -11,
    Corrupt = -12,
}

pub mod protocol {
    pub const CONSOLE: u16 = 1;
    pub const BLOCK: u16 = 2;
    pub const FILESYSTEM: u16 = 3;
    pub const PROCESS: u16 = 4;
    pub const TIME: u16 = 5;
    pub const GUI: u16 = 6;
    pub const SSH: u16 = 7;
    pub const SCRIPT: u16 = 8;
    pub const NETWORK: u16 = 9;
    pub const DATABASE: u16 = 10;
    pub const SERVICE: u16 = 11;
    pub const APPLICATION: u16 = 12;
    pub const IDENTITY: u16 = 13;
}

pub mod service {
    pub const NAMES: [&str; 13] = [
        "init", "console", "block", "mfs", "shell", "devmgr", "windowd", "terminal", "files",
        "monitor", "sshd", "netd", "db",
    ];

    // Keep service slots stable across profiles. Only the active set changes.
    pub const MOBILE_SLOTS: [usize; 9] = [0, 5, 1, 2, 3, 12, 4, 11, 6];
    pub const MOBILE_MASK: u32 = {
        let mut mask = 0;
        let mut index = 0;
        while index < MOBILE_SLOTS.len() {
            mask |= 1 << MOBILE_SLOTS[index];
            index += 1;
        }
        mask
    };
    pub const fn enabled(slot: usize) -> bool {
        slot < NAMES.len() && (!super::gui::MOBILE || MOBILE_MASK & (1 << slot) != 0)
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        List = 1,
        Restart = 2,
        Stop = 3,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct InfoV1 {
        pub pid: u32,
        pub state: u16,
        pub version: u16,
        pub program: u64,
        pub starts: u64,
        pub started_ns: u64,
        pub online_ns: u64,
        pub exit_status: i64,
    }
    impl InfoV1 {
        pub const EMPTY: Self = Self {
            pid: 0,
            state: 0,
            version: 1,
            program: 0,
            starts: 0,
            started_ns: 0,
            online_ns: 0,
            exit_status: 0,
        };
    }
    pub const STOPPED: u16 = 0;
    pub const STARTING: u16 = 1;
    pub const ONLINE: u16 = 2;
    pub const STOPPING: u16 = 3;
    pub const QUIESCE_FAILED: u16 = 4;
}

pub mod application {
    pub const MAX_IMAGE_BYTES: usize = 1024 * 1024;
    pub const RANDOM: u64 = 1;
    pub const SYSTEM_INFO: u64 = 2;
    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Command = 1,
    }
}

pub mod identity {
    pub const SNAPSHOT_VA: usize = 0x005d_0000;
    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Command = 1,
        AuthorizeSsh = 2,
        DropCredential = 3,
        SessionAccepted = 4,
    }
}

pub mod virtual_memory {
    pub const START: u64 = 0x0400_0000;
    pub const END: u64 = 0x4000_0000;
    pub const MAX_REGIONS: usize = 32;
    pub const PAGE_BUDGET: u32 = 4096;
    pub const READ: u64 = 1;
    pub const WRITE: u64 = 2;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct StatsV1 {
        pub version: u32,
        pub regions: u32,
        pub reserved_pages: u32,
        pub resident_pages: u32,
        pub page_budget: u32,
        pub reserved: u32,
        pub faults: u64,
        pub allocation_failures: u64,
    }
}

pub mod process {
    pub const FIRST_APPLICATION_PID: u64 = 14;
    pub const MAX_APPLICATIONS: usize = 16;

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Spawn = 1,
        Wait = 2,
        List = 3,
        Kill = 4,
        MemoryPool = 5,
        SpawnScript = 6,
    }
}

pub mod filesystem {
    /// One asynchronous windowd request at a time. The mobile profile reuses
    /// the otherwise inactive terminal's 4 KiB shared page for the payload.
    /// Words 0..4 carry document ID, base version, byte offset, total length,
    /// and user epoch. Settings use bits 0..=5 in word 0 (Chinese input,
    /// reduced motion, buttons, large text, mute Notes, mute Files).
    /// Draft word 5 packs the UTF-8 cursor offset (low u32) and scroll (high
    /// u32). Read replies carry count, version, length, ID, position, status.
    /// Continue with that ID, version, length and position at the next offset.
    pub mod mobile {
        pub const LIST: u16 = 0x110;
        pub const READ: u16 = 0x111;
        pub const SAVE: u16 = 0x112;
        pub const PREFERENCES: u16 = 0x113;
        /// PREFERENCES word 5 on the first request of a new windowd instance.
        pub const NEW_SHELL: u64 = 1;
        pub const SET_PREFERENCES: u16 = 0x114;
        pub const DRAFT: u16 = 0x115;
        pub const SAVE_DRAFT: u16 = 0x116;
        pub const CLEAR_DRAFT: u16 = 0x117;
        pub const SUSPEND_SYNC: u16 = 0x118;
        // Managed Mica broker: requests carry slot, endpoint token, PID,
        // operation argument, user epoch and operation-specific metadata.
        // A reply carries payload bytes, version, rights, schema, extra and status.
        pub const APP_INFO: u16 = 0x120;
        pub const APP_STAGE: u16 = 0x121;
        pub const APP_ROLLBACK: u16 = 0x122;
        pub const APP_ABORT: u16 = 0x123;
        pub const APP_UNINSTALL: u16 = 0x124;
        pub const APP_START: u16 = 0x125;
        pub const APP_CONFIRM: u16 = 0x126;
        pub const APP_PRIVATE: u16 = 0x127;
        pub const APP_GRANT: u16 = 0x128;
        pub const APP_REVOKE: u16 = 0x129;
        pub const APP_READ: u16 = 0x12a;
        pub const APP_WRITE: u16 = 0x12b;
        pub const APP_INSPECT: u16 = 0x12c;
        pub const MAX_BYTES: usize = 16 * 1024;
        pub const MAX_LINES: usize = 32;
        pub const PAGE: usize = 4096;
        pub const MAX_NOTES: u32 = (PAGE / 4) as u32;
    }

    pub const SCRIPT_REGISTER: u16 = 0x100;
    pub const SCRIPT_UNREGISTER: u16 = 0x101;
    pub const SCRIPT_REQUEST_MAGIC: u64 = u64::from_le_bytes(*b"MICAFS01");
    pub const SCRIPT_TRUSTED_READ_MAGIC: u64 = u64::from_le_bytes(*b"MICACA01");

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Stat = 1,
        List = 2,
        Read = 3,
        Write = 4,
        Mkdir = 5,
        Sync = 6,
        Open = 7,
        Fsync = 8,
        Rename = 9,
        Unlink = 10,
        Close = 11,
        WriteAtomic = 12,
        ReadRange = 13,
        Stats = 14,
        WriteRange = 15,
        Replace = 16,
        Append = 17,
        Copy = 18,
        Chmod = 19,
        Chown = 20,
        Attributes = 21,
        MountImage = 22,
        Unmount = 23,
        FormatImage = 24,
        MountList = 25,
    }

    impl Operation {
        /// Budget for synchronous clients. Even a read can queue behind
        /// writeback, which flushes data and the superblock separately.
        pub const fn request_timeout_ns(self) -> u64 {
            match self {
                Self::FormatImage => 120_000_000_000,
                _ => 25_000_000_000,
            }
        }

        pub const fn from_u64(value: u64) -> Option<Self> {
            match value {
                1 => Some(Self::Stat),
                2 => Some(Self::List),
                3 => Some(Self::Read),
                4 => Some(Self::Write),
                5 => Some(Self::Mkdir),
                6 => Some(Self::Sync),
                7 => Some(Self::Open),
                8 => Some(Self::Fsync),
                9 => Some(Self::Rename),
                10 => Some(Self::Unlink),
                11 => Some(Self::Close),
                12 => Some(Self::WriteAtomic),
                13 => Some(Self::ReadRange),
                14 => Some(Self::Stats),
                15 => Some(Self::WriteRange),
                16 => Some(Self::Replace),
                17 => Some(Self::Append),
                18 => Some(Self::Copy),
                19 => Some(Self::Chmod),
                20 => Some(Self::Chown),
                21 => Some(Self::Attributes),
                22 => Some(Self::MountImage),
                23 => Some(Self::Unmount),
                24 => Some(Self::FormatImage),
                25 => Some(Self::MountList),
                _ => None,
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct AttributesV1 {
        pub version: u32,
        pub mode: u32,
        pub uid: u32,
        pub gid: u32,
        pub created: u64,
        pub modified: u64,
        pub accessed: u64,
        pub changed: u64,
    }
}

pub mod database {
    pub const RESPONSE_MAGIC: u32 = u32::from_le_bytes(*b"SQL1");
    pub const RESPONSE_VERSION: u16 = 1;
    pub const SHARED_FRAME_BYTES: usize = 4096;

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Ping = 1,
        Execute = 2,
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum ResponseKind {
        Command = 1,
        Rows = 2,
        Error = 3,
    }

    #[repr(u8)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum ValueTag {
        Null = 0,
        Integer = 1,
        Text = 2,
        Bool = 3,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DbResponseHeaderV1 {
    pub magic: u32,
    pub version: u16,
    pub kind: u16,
    pub columns: u16,
    pub rows: u16,
    pub reserved: u32,
    pub affected_rows: u32,
    pub payload_bytes: u32,
}

pub const THREAD_LAUNCH_CAPS: usize = 6;
pub const THREAD_LAUNCH_V2_CAPS: usize = 9;
pub const THREAD_PROFILE_APPLICATION: u16 = 0;
pub const THREAD_PROFILE_MICA: u16 = 1;
pub const THREAD_PROFILE_NATIVE: u16 = 2;
pub const THREAD_LAUNCH_FLAG_GUI: u32 = 1 << 0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ThreadLaunchV1 {
    pub version: u16,
    pub profile: u16,
    pub flags: u32,
    pub program: u64,
    pub caps: [CapHandle; THREAD_LAUNCH_CAPS],
    pub rights: [Rights; THREAD_LAUNCH_CAPS],
    pub arguments: [u64; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ThreadLaunchV2 {
    pub version: u16,
    pub profile: u16,
    pub flags: u32,
    pub program: u64,
    pub caps: [CapHandle; THREAD_LAUNCH_V2_CAPS],
    pub rights: [Rights; THREAD_LAUNCH_V2_CAPS],
    pub arguments: [u64; 4],
}

pub mod network {
    /// Address word marker: 16 network-order IPv6 bytes follow the hostname in
    /// TCP/UDP request payloads. Hostname authorization still uses the original name.
    pub const IPV6_ADDRESS: u64 = 1 << 63;
    pub const MAX_INTERFACES: usize = 4;
    pub const HARDWARE_ACTIVE: u16 = 1;
    pub const HARDWARE_LINK_UP: u16 = 2;
    pub const HARDWARE_TX_READY: u16 = 4;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct HardwareInfoV1 {
        pub version: u32,
        pub index: u32,
        pub epoch: u64,
        pub mac: [u8; 6],
        pub status: u16,
        pub mtu: u32,
        pub requester_id: u32,
    }
    pub const BROWSE_REQUEST_MAGIC: u64 = u64::from_le_bytes(*b"MICAWEB1");

    pub const VERSION: u16 = 1;
    pub const MAX_CONNECTIONS_PER_SESSION: usize = 8;
    pub const MAX_CONNECTIONS: usize = 64;
    pub const MAX_TRANSFER_BYTES: usize = 32 * 1024;

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        OpenSession = 1,
        CloseSession = 2,
        Resolve = 3,
        TcpConnect = 4,
        TcpRead = 5,
        TcpWrite = 6,
        TcpClose = 7,
        UdpOpen = 8,
        UdpSendTo = 9,
        UdpRecvFrom = 10,
        UdpClose = 11,
        TlsConnect = 12,
        Cancel = 13,
        SshListen = 14,
        SshAccept = 15,
        SshSharedFrame = 16,
        SshReceive = 17,
        SshSend = 18,
        SshClose = 19,
        SshStatus = 20,
        Stats = 21,
        Configure = 22,
    }
}

pub mod script {
    pub const VERSION: u16 = 1;
    pub const SESSION_BYTES: usize = 64 * 1024;
    pub const SESSION_PAGES: u32 = 16;
    pub const SESSION_VA: u64 = 0x0058_0000;
    pub const GUI_COMMAND_VA: u64 = 0x0059_0000;
    pub const GUI_EVENT_VA: u64 = 0x005a_0000;
    pub const SOURCE_OFFSET: usize = 4096;
    // Eval sessions carry source inline. File sessions carry only the manifest
    // prefix here; the Mica task reads the exact launcher-selected path through
    // FileService so 64 KiB sources do not consume the I/O rings.
    pub const SOURCE_BYTES: usize = 16 * 1024;
    pub const STDIN_OFFSET: usize = SOURCE_OFFSET + SOURCE_BYTES;
    pub const STDIN_BYTES: usize = 8 * 1024;
    pub const STDOUT_OFFSET: usize = STDIN_OFFSET + STDIN_BYTES;
    pub const STDOUT_BYTES: usize = 32 * 1024;
    // File and network brokers may use the output ring as transient scratch. The
    // runtime preserves and restores committed output around each broker call.
    pub const BROKER_OFFSET: usize = STDOUT_OFFSET;
    pub const BROKER_BYTES: usize = STDOUT_BYTES;
    pub const POLICY_OFFSET: usize = 256;
    pub const POLICY_BYTES: usize = SOURCE_OFFSET - POLICY_OFFSET;
    pub const MODE_EVAL: u16 = 1;
    pub const MODE_FILE: u16 = 2;
    pub const MODE_REPL: u16 = 3;
    pub const FLAG_INTERRUPT: u32 = 1 << 0;
    pub const FLAG_OUTPUT_READY: u32 = 1 << 1;
    pub const FLAG_EXIT_READY: u32 = 1 << 2;
    /// File/eval completion and REPL input share a bit in mutually exclusive modes.
    pub const EVENT_COMPLETE: u64 = 1 << 0;
    pub const EVENT_INPUT: u64 = 1 << 0;
    pub const EVENT_OUTPUT: u64 = 1 << 1;
    pub const EVENT_EXIT: u64 = 1 << 2;
    pub const EVENT_GUI: u64 = 1 << 3;
    pub const FLAG_GUI_SESSION: u32 = 1 << 3;

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Collect = 1,
        Interrupt = 2,
        ProcessList = 3,
        ProcessSpawn = 4,
        ProcessWait = 5,
        ProcessKill = 6,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct SessionHeaderV1 {
        pub magic: u32,
        pub version: u16,
        pub mode: u16,
        pub flags: u32,
        pub source_bytes: u32,
        pub stdin_head: u32,
        pub stdin_tail: u32,
        pub stdout_head: u32,
        pub stdout_tail: u32,
        pub exit_status: i32,
        pub timeout_ns: u64,
        pub instruction_limit: u64,
        pub permission_mask: u64,
        pub policy_bytes: u32,
        pub argv_bytes: u16,
        pub path_bytes: u16,
    }

    pub const SESSION_MAGIC: u32 = u32::from_le_bytes(*b"MICA");
}

pub mod gui {
    pub const VERSION: u16 = 1;

    /// Trusted XRGB8888 scanout. Neither client-supplied geometry nor
    /// the final page's padding may extend the visible framebuffer.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct DisplayMode {
        pub width: u32,
        pub height: u32,
        pub scale: u32,
    }

    impl DisplayMode {
        const fn for_profile(mobile: Option<&str>) -> Self {
            let scale = match mobile {
                None => {
                    return Self {
                        width: 1024,
                        height: 768,
                        scale: 1,
                    };
                }
                Some(value) => match value.as_bytes() {
                    b"1" => 1,
                    b"2" => 2,
                    _ => panic!("MICROSYSTEM_MOBILE must be 1 or 2"),
                },
            };
            Self {
                width: 360 * scale,
                height: 800 * scale,
                scale,
            }
        }

        /// Select the orientation without changing scale or framebuffer size.
        pub const fn oriented(self, landscape: bool) -> Self {
            if (self.width > self.height) == landscape {
                self
            } else {
                Self {
                    width: self.height,
                    height: self.width,
                    scale: self.scale,
                }
            }
        }

        pub const fn stride_bytes(self) -> usize {
            self.width as usize * 4
        }

        pub const fn framebuffer_bytes(self) -> usize {
            self.stride_bytes() * self.height as usize
        }

        pub const fn framebuffer_pages(self) -> u32 {
            self.framebuffer_bytes().div_ceil(4096) as u32
        }

        pub const fn full_rect(self) -> Rect {
            Rect {
                x: 0,
                y: 0,
                width: self.width,
                height: self.height,
            }
        }

        /// The v1 present syscall reserves four zero words for a full update.
        /// Validate before narrowing any of the untrusted register values.
        pub fn present_rect(self, [x, y, width, height]: [u64; 4]) -> Option<Rect> {
            if [x, y, width, height] == [0; 4] {
                return Some(self.full_rect());
            }
            if width == 0
                || height == 0
                || x.checked_add(width)? > self.width as u64
                || y.checked_add(height)? > self.height as u64
            {
                return None;
            }
            Some(Rect {
                x: i32::try_from(x).ok()?,
                y: i32::try_from(y).ok()?,
                width: width as u32,
                height: height as u32,
            })
        }
    }

    const PROFILE: Option<&str> = option_env!("MICROSYSTEM_MOBILE");
    pub const MOBILE: bool = PROFILE.is_some();
    pub const DISPLAY: DisplayMode = DisplayMode::for_profile(PROFILE);
    pub const SCALE: u32 = DISPLAY.scale;
    pub const WIDTH: u32 = DISPLAY.width;
    pub const HEIGHT: u32 = DISPLAY.height;
    pub const LOGICAL_WIDTH: u32 = WIDTH / SCALE;
    pub const LOGICAL_HEIGHT: u32 = HEIGHT / SCALE;
    pub const STRIDE_BYTES: usize = DISPLAY.stride_bytes();
    pub const FRAMEBUFFER_BYTES: usize = DISPLAY.framebuffer_bytes();
    pub const FRAMEBUFFER_PAGES: u32 = DISPLAY.framebuffer_pages();
    const _: () = assert!(FRAMEBUFFER_BYTES <= u32::MAX as usize);

    // Windows use logical units. Only damage and scanout use physical pixels.
    pub const MENU_HEIGHT: u32 = if MOBILE { 32 } else { 30 };
    pub const DOCK_HEIGHT: u32 = if MOBILE { 24 } else { 80 };
    pub const TITLE_HEIGHT: u32 = 32;
    pub const WORK_AREA: Rect = Rect {
        x: 0,
        y: MENU_HEIGHT as i32,
        width: LOGICAL_WIDTH,
        height: LOGICAL_HEIGHT - MENU_HEIGHT - DOCK_HEIGHT,
    };
    pub const COMMAND_BYTES: usize = 64 * 1024;
    pub const EVENT_BYTES: usize = 4096;
    pub const MAX_COMMANDS: usize = 4096;
    pub const MAX_TEXT_BYTES: usize = 48 * 1024;
    pub const MAX_DAMAGE_RECTS: usize = 16;
    pub const COMMAND_HEADER_BYTES: usize = 512;
    pub const COMMAND_PAYLOAD_BYTES: usize = COMMAND_BYTES - COMMAND_HEADER_BYTES;
    pub const EVENT_RING_HEADER_BYTES: usize = 64;
    pub const EVENT_CAPACITY: usize =
        (EVENT_BYTES - EVENT_RING_HEADER_BYTES) / core::mem::size_of::<Event>();
    pub const PRESENT_MAGIC: u32 = u32::from_le_bytes(*b"GUIC");
    pub const EVENT_MAGIC: u32 = u32::from_le_bytes(*b"GUIE");
    pub const EVENT_RING_FLAG_CLOSE_REQUESTED: u32 = 1 << 0;
    pub const MAX_DYNAMIC_CLIENTS: usize = 8;
    pub const MAX_CLIENT_WINDOWS: usize = 4;
    pub const CLIPBOARD_BYTES: usize = 4096;

    /// One MobileEdit at a time owns the payload after COMMAND_HEADER_BYTES,
    /// until the matching MobileNote reply. All lengths and offsets are bytes.
    pub mod mobile {
        pub const LOAD: u32 = 1;
        pub const INSERT: u32 = 2;
        pub const BACKSPACE: u32 = 3;
        pub const LEFT: u32 = 4;
        pub const RIGHT: u32 = 5;
        pub const SEEK: u32 = 6;
        // Managed sessions receive one bounded input. Their reply concatenates
        // private state (or proposed export) and text for the system view.
        pub const APP_START: u32 = 20;
        pub const APP_IMPORT: u32 = 21;
        pub const APP_EXPORT: u32 = 22;
        pub const APP_DATA_BYTES: usize = 4096;
        pub const APP_VIEW_BYTES: usize = 512;

        pub const OK: u64 = 0;
        pub const TOO_LONG: u64 = 1;
        pub const TOO_MANY_LINES: u64 = 2;
        pub const INVALID: u64 = 3;
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        CreateWindow = 1,
        Present = 2,
        SetTitle = 3,
        QueryGeometry = 4,
        WindowAction = 5,
        TerminalCommand = 6,
        RegisterClient = 7,
        UnregisterClient = 8,
        EventConsumed = 9,
        LaunchApplication = 10,
        ClipboardRead = 11,
        ClipboardWrite = 12,
        /// Windowd requests a read-only sample over the monitor event endpoint.
        MonitorSample = 13,
        /// [window, text bytes, caret, sequence, edit result, 0]
        MobileNote = 14,
    }

    /// The monitor owns SystemInfo. The compositor only receives these
    /// display counters. Counts fit the resident task and 4 KiB frame limits.
    #[derive(Clone, Copy, Default)]
    pub struct MonitorSample {
        pub free_frames: u32,
        pub cpu_count: u16,
        pub runnable: u8,
        pub blocked: u8,
        pub heap_used: u64,
        pub heap_total: u64,
        pub irq_count: u64,
        pub ipc_calls: u64,
    }

    impl MonitorSample {
        pub fn encode(stats: &super::SystemStats) -> [u64; 6] {
            let counts = stats.free_frames.min(u32::MAX as u64)
                | ((stats.cpu_count as u64) << 32)
                | ((stats.runnable_threads.min(255) as u64) << 48)
                | ((stats.blocked_threads.min(255) as u64) << 56);
            [
                counts,
                stats.kernel_heap_used,
                stats.kernel_heap_total,
                stats.irq_count,
                stats.ipc_calls,
                0,
            ]
        }

        pub fn decode(words: [u64; 6]) -> Option<Self> {
            (words[5] == 0 && words[2] > 0).then_some(Self {
                free_frames: words[0] as u32,
                cpu_count: (words[0] >> 32) as u16,
                runnable: (words[0] >> 48) as u8,
                blocked: (words[0] >> 56) as u8,
                heap_used: words[1],
                heap_total: words[2],
                irq_count: words[3],
                ipc_calls: words[4],
            })
        }
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Application {
        Terminal = 1,
        Files = 2,
        Monitor = 3,
        Reader = 4,
        Editor = 5,
        Capture = 6,
        Review = 7,
    }

    impl Application {
        pub const fn from_u64(value: u64) -> Option<Self> {
            match value {
                1 => Some(Self::Terminal),
                2 => Some(Self::Files),
                3 => Some(Self::Monitor),
                4 => Some(Self::Reader),
                5 => Some(Self::Editor),
                6 if MOBILE => Some(Self::Capture),
                7 if MOBILE => Some(Self::Review),
                _ => None,
            }
        }

        pub const fn managed_slot(self) -> Option<u32> {
            match self {
                Self::Capture if MOBILE => Some(1),
                Self::Review if MOBILE => Some(2),
                _ => None,
            }
        }
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum WindowAction {
        Minimize = 1,
        Maximize = 2,
        Restore = 3,
        Close = 4,
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum CommandKind {
        Clear = 1,
        FillRect = 2,
        StrokeRect = 3,
        Text = 4,
        Icon = 5,
        SetClip = 6,
    }

    /// Text commands use `argument` to opt into widget typography. A zero
    /// argument keeps the canvas origin and its fixed-width character grid.
    #[repr(u32)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum TextStyle {
        Monospace = 0,
        Label = 1,
        Button = 2,
        Field = 3,
    }

    pub const ASCII_ADVANCE: u32 = 9;
    pub const WIDE_ADVANCE: u32 = 18;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct Rect {
        pub x: i32,
        pub y: i32,
        pub width: u32,
        pub height: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct CommandHeader {
        pub kind: u16,
        pub flags: u16,
        pub bytes: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct DrawCommand {
        pub header: CommandHeader,
        pub rect: Rect,
        pub color: u32,
        pub argument: u32,
    }

    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum EventKind {
        PointerMove = 1,
        PointerButton = 2,
        PointerWheel = 3,
        Key = 4,
        TextInput = 5,
        Focus = 6,
        Configure = 7,
        Expose = 8,
        CloseRequested = 9,
        /// [command, text bytes or seek offset, sequence, 0, 0, 0]
        MobileEdit = 10,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct InputEvent {
        pub event_type: u16,
        pub code: u16,
        pub value: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct Event {
        pub kind: u16,
        pub flags: u16,
        pub window: u32,
        pub words: [u32; 6],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct PresentHeaderV1 {
        pub magic: u32,
        pub version: u16,
        pub reserved: u16,
        pub sequence: u64,
        pub command_bytes: u32,
        pub damage_count: u16,
        pub flags: u16,
        pub payload_hash: u64,
        pub title_bytes: u16,
        pub title: [u8; 64],
        pub damage: [Rect; MAX_DAMAGE_RECTS],
    }

    impl Default for PresentHeaderV1 {
        fn default() -> Self {
            Self {
                magic: 0,
                version: 0,
                reserved: 0,
                sequence: 0,
                command_bytes: 0,
                damage_count: 0,
                flags: 0,
                payload_hash: 0,
                title_bytes: 0,
                title: [0; 64],
                damage: [Rect::default(); MAX_DAMAGE_RECTS],
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct EventRingHeaderV1 {
        pub magic: u32,
        pub version: u16,
        pub capacity: u16,
        pub head: u32,
        pub tail: u32,
        pub dropped_pointer_moves: u32,
        pub flags: u32,
        pub reserved: [u32; 10],
    }

    #[cfg(test)]
    mod tests {
        use super::DisplayMode;

        #[test]
        fn rotation_keeps_backing_and_changes_stride_and_visible_bounds() {
            for (profile, width, height) in [("1", 800, 360), ("2", 1600, 720)] {
                let portrait = DisplayMode::for_profile(Some(profile));
                let landscape = portrait.oriented(true);
                assert_eq!((landscape.width, landscape.height), (width, height));
                assert_eq!(landscape.scale, portrait.scale);
                assert_eq!(landscape.stride_bytes(), width as usize * 4);
                assert_eq!(landscape.framebuffer_pages(), portrait.framebuffer_pages());
                assert_eq!(landscape.framebuffer_bytes(), portrait.framebuffer_bytes());
                assert_eq!(landscape.oriented(true), landscape);
                assert_eq!(landscape.oriented(false), portrait);
                let (w, h) = (u64::from(width), u64::from(height));
                assert!(landscape.present_rect([0, 0, h, w]).is_none());
                assert!(portrait.present_rect([0, 0, w, h]).is_none());
                assert!(landscape.present_rect([w - 1, h - 1, 1, 1]).is_some());
                assert!(landscape.present_rect([w - 1, h - 1, 1, 2]).is_none());
                assert!(landscape.present_rect([0, 0, u64::MAX, 1]).is_none());
            }
        }

        #[test]
        fn present_includes_the_last_pixel_but_never_page_padding() {
            for (profile, width, height, pages) in [
                (None, 1024, 768, 768),
                (Some("1"), 360, 800, 282),
                (Some("2"), 720, 1600, 1125),
            ] {
                let mode = DisplayMode::for_profile(profile);
                let full = mode.present_rect([0; 4]).unwrap();
                assert_eq!((full.width, full.height), (width, height));
                assert_eq!(mode.framebuffer_pages(), pages);
                let (w, h) = (u64::from(width), u64::from(height));
                let last = mode.present_rect([w - 1, h - 1, 1, 1]).unwrap();
                let end = last.y as usize * mode.stride_bytes() + (last.x as usize + 1) * 4;
                assert_eq!(end, mode.framebuffer_bytes());
                assert!(mode.present_rect([w - 1, h - 1, 2, 1]).is_none());
                assert!(mode.present_rect([0, h, 1, 1]).is_none());
                assert!(mode.present_rect([0, 0, w, 0]).is_none());
                assert!(mode.present_rect([u64::MAX, 0, 1, 1]).is_none());
                assert!(mode.present_rect([0, 1, 1, u64::MAX]).is_none());
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SystemStats {
    pub version: u16,
    pub cpu_count: u16,
    pub reserved: u32,
    pub cpu_ticks: [u64; 2],
    pub free_frames: u64,
    pub kernel_heap_used: u64,
    pub kernel_heap_total: u64,
    pub runnable_threads: u32,
    pub blocked_threads: u32,
    pub irq_count: u64,
    pub ipc_calls: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FilesystemStatsV1 {
    pub version: u16,
    pub reserved: u16,
    pub block_size: u32,
    pub total_blocks: u64,
    pub used_blocks: u64,
    pub free_blocks: u64,
    pub generation: u64,
    pub transaction: u64,
    pub entries: u64,
    pub checkpoint_block: u64,
    pub segments_since_checkpoint: u64,
    pub active_arena: u8,
    pub segment_directory: u8,
    pub active_segments: u16,
    pub reserved_tail: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProcessInfoV2 {
    pub version: u16,
    pub running: u16,
    pub pid: u32,
    pub exit_status: i64,
    pub program: u64,
    pub cpu_ticks: [u64; 2],
    pub cpu_mask: u32,
    pub owned_pages: u32,
}

pub mod time {
    #[repr(u16)]
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Operation {
        Sleep = 1,
        Uptime = 2,
        Realtime = 3,
    }
}

pub mod boot_cap {
    use super::CapHandle;

    pub const SHARED_BLOCK_FRAME: CapHandle = CapHandle::from_parts(16, 1);
    pub const BLOCK_IRQ_NOTIFICATION: CapHandle = CapHandle::from_parts(17, 1);
    pub const VIRTIO_BLOCK_IRQ: CapHandle = CapHandle::from_parts(18, 1);
    pub const DEVICE_SYSTEM_CONTROL: CapHandle = CapHandle::from_parts(19, 1);
    pub const DEVMGR_VIRTIO_MMIO: CapHandle = CapHandle::from_parts(20, 1);
    pub const DEVMGR_QUEUE_FRAME: CapHandle = CapHandle::from_parts(21, 1);
    pub const DEVMGR_DMA_DOMAIN: CapHandle = CapHandle::from_parts(22, 1);
    pub const DEVMGR_VIRTIO_IRQ: CapHandle = CapHandle::from_parts(23, 1);
    pub const ROOT_MEMORY_POOL: CapHandle = CapHandle::from_parts(24, 1);
    pub const SHARED_FILESYSTEM_FRAME: CapHandle = CapHandle::from_parts(25, 1);
    pub const CONSOLE_ENDPOINT: CapHandle = CapHandle::from_parts(32, 1);
    pub const BLOCK_ENDPOINT: CapHandle = CapHandle::from_parts(33, 1);
    pub const FILESYSTEM_ENDPOINT: CapHandle = CapHandle::from_parts(34, 1);
    pub const PROCESS_ENDPOINT: CapHandle = CapHandle::from_parts(35, 1);
    pub const DEVMGR_ENDPOINT: CapHandle = CapHandle::from_parts(36, 1);
    pub const BLOCK_CONFIG_ENDPOINT: CapHandle = CapHandle::from_parts(37, 1);
    pub const DRIVER_MEMORY_POOL: CapHandle = CapHandle::from_parts(38, 1);
    pub const TIME_ENDPOINT: CapHandle = CapHandle::from_parts(39, 1);
    pub const GUI_TERMINAL_ENDPOINT: CapHandle = CapHandle::from_parts(40, 1);
    pub const GUI_FILES_ENDPOINT: CapHandle = CapHandle::from_parts(41, 1);
    pub const GUI_MONITOR_ENDPOINT: CapHandle = CapHandle::from_parts(42, 1);
    pub const GUI_TERMINAL_COMMANDS: CapHandle = CapHandle::from_parts(43, 1);
    pub const GUI_FILES_COMMANDS: CapHandle = CapHandle::from_parts(44, 1);
    pub const GUI_MONITOR_COMMANDS: CapHandle = CapHandle::from_parts(45, 1);
    pub const GUI_TERMINAL_EVENTS: CapHandle = CapHandle::from_parts(46, 1);
    pub const GUI_FILES_EVENTS: CapHandle = CapHandle::from_parts(47, 1);
    pub const GUI_MONITOR_EVENTS: CapHandle = CapHandle::from_parts(48, 1);
    pub const GUI_TERMINAL_NOTIFICATION: CapHandle = CapHandle::from_parts(49, 1);
    pub const GUI_FILES_NOTIFICATION: CapHandle = CapHandle::from_parts(50, 1);
    pub const GUI_MONITOR_NOTIFICATION: CapHandle = CapHandle::from_parts(51, 1);
    pub const GUI_MEMORY_POOL: CapHandle = CapHandle::from_parts(52, 1);
    pub const SYSTEM_INFO: CapHandle = CapHandle::from_parts(53, 1);
    pub const GUI_CONFIG_ENDPOINT: CapHandle = CapHandle::from_parts(54, 1);
    pub const GUI_FILESYSTEM_ENDPOINT: CapHandle = CapHandle::from_parts(55, 1);
    pub const TERMINAL_FILESYSTEM_ENDPOINT: CapHandle = CapHandle::from_parts(56, 1);
    pub const FILES_FILESYSTEM_ENDPOINT: CapHandle = CapHandle::from_parts(57, 1);
    pub const NETWORK_DEVICE: CapHandle = CapHandle::from_parts(58, 1);
    pub const RANDOM_SOURCE: CapHandle = CapHandle::from_parts(59, 1);
    pub const NETWORK_ENDPOINT: CapHandle = CapHandle::from_parts(60, 1);
    pub const NETWORK_MEMORY_POOL: CapHandle = CapHandle::from_parts(61, 1);
    pub const SCRIPT_MEMORY_POOL: CapHandle = CapHandle::from_parts(62, 1);
    pub const SCRIPT_SESSION_REGION: CapHandle = CapHandle::from_parts(63, 1);
    pub const SCRIPT_IO_NOTIFICATION: CapHandle = CapHandle::from_parts(64, 1);
    pub const SCRIPT_FILESYSTEM_ENDPOINT: CapHandle = CapHandle::from_parts(65, 1);
    pub const SCRIPT_NETWORK_ENDPOINT: CapHandle = CapHandle::from_parts(66, 1);
    pub const SCRIPT_RANDOM_SOURCE: CapHandle = CapHandle::from_parts(67, 1);
    pub const SCRIPT_SYSTEM_DATA: CapHandle = CapHandle::from_parts(68, 1);
    pub const SSH_NETWORK_ENDPOINT: CapHandle = CapHandle::from_parts(69, 1);
    pub const SCRIPT_BROKER_ENDPOINT: CapHandle = CapHandle::from_parts(70, 1);
    pub const SSH_FILESYSTEM_FRAME: CapHandle = CapHandle::from_parts(71, 1);
    pub const SCRIPT_GUI_COMMANDS: CapHandle = CapHandle::from_parts(72, 1);
    pub const SCRIPT_GUI_EVENTS: CapHandle = CapHandle::from_parts(73, 1);
    pub const SCRIPT_GUI_ENDPOINT: CapHandle = CapHandle::from_parts(74, 1);
    pub const GUI_DYNAMIC_ENDPOINT_BASE: u16 = 75;
    pub const WINDOWD_FILESYSTEM_FRAME: CapHandle = CapHandle::from_parts(83, 1);
    pub const GUI_LAUNCH_ENDPOINT: CapHandle = CapHandle::from_parts(84, 1);
    pub const SHELL_SYSTEM_CONTROL: CapHandle = CapHandle::from_parts(85, 1);
    pub const DATABASE_ENDPOINT: CapHandle = CapHandle::from_parts(86, 1);
    pub const SERVICE_ENDPOINT: CapHandle = CapHandle::from_parts(87, 1);
    pub const DATABASE_FILESYSTEM_FRAME: CapHandle = CapHandle::from_parts(87, 1);
    pub const ROOT_FILESYSTEM_FRAME: CapHandle = CapHandle::from_parts(88, 1);
    pub const APPLICATION_ENDPOINT: CapHandle = CapHandle::from_parts(89, 1);
    pub const NETWORK_FILESYSTEM_FRAME: CapHandle = CapHandle::from_parts(90, 1);
    pub const IDENTITY_SNAPSHOT: CapHandle = CapHandle::from_parts(91, 1);
    pub const IDENTITY_ENDPOINT: CapHandle = CapHandle::from_parts(92, 1);
    /// Optional read-only wakeup for the serial shell. Data stays in the console.
    pub const CONSOLE_RX_NOTIFICATION: CapHandle = CapHandle::from_parts(93, 1);

    pub const fn gui_dynamic_endpoint(index: usize) -> CapHandle {
        CapHandle::from_parts(GUI_DYNAMIC_ENDPOINT_BASE + index as u16, 1)
    }
}
