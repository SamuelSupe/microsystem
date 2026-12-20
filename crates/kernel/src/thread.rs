//! Scheduler states shared by the resident runtime and its transition tests.
use crate::ipc::ReplySlot;
use microsystem_abi::{ObjectType, Status, mobile_task};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadState {
    Frozen(Resume),
    Runnable,
    Running {
        cpu: usize,
    },
    Exited,
    Sending {
        endpoint: usize,
        reply_buffer: u64,
        deadline: u64,
    },
    Receiving {
        endpoint: usize,
        buffer: u64,
        deadline: u64,
    },
    WaitingReply {
        server: usize,
        reply_buffer: u64,
        deadline: u64,
    },
    WaitingNotification {
        object: u32,
        mask: u64,
        deadline: u64,
    },
    Sleeping {
        deadline: u64,
        wake_on_ipc: bool,
    },
    Terminating {
        cpu: usize,
        status: i64,
    },
}

/// Preserve the wait itself. Signals accumulate in the notification object,
/// rather than being consumed and then injected again when the task resumes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resume {
    Ready,
    Notification {
        object: u32,
        mask: u64,
        deadline: u64,
    },
    Sleep {
        deadline: u64,
        wake_on_ipc: bool,
    },
}

impl ThreadState {
    pub fn blockers(self, reply: &ReplySlot, serving: bool, device: bool) -> u32 {
        let mut bits = match self {
            Self::Running { .. } | Self::Terminating { .. } => mobile_task::RUNNING,
            Self::Sending { .. } | Self::WaitingReply { .. } | Self::Receiving { .. } => {
                mobile_task::SYNC_IPC
            }
            _ => 0,
        };
        if serving {
            bits |= mobile_task::SYNC_IPC;
        }
        if matches!(reply, ReplySlot::Pending(_)) {
            bits |= mobile_task::ASYNC_IPC;
        }
        if device {
            bits |= mobile_task::DEVICE;
        }
        bits
    }

    pub fn freeze(&mut self, blockers: u32) -> Result<(), Status> {
        if blockers != 0 {
            return Err(Status::Busy);
        }
        let resume = match *self {
            Self::Runnable => Resume::Ready,
            Self::WaitingNotification {
                object,
                mask,
                deadline,
            } => Resume::Notification {
                object,
                mask,
                deadline,
            },
            Self::Sleeping {
                deadline,
                wake_on_ipc,
            } => Resume::Sleep {
                deadline,
                wake_on_ipc,
            },
            Self::Frozen(_) => return Ok(()),
            Self::Exited => return Err(Status::NotFound),
            _ => return Err(Status::Busy),
        };
        *self = Self::Frozen(resume);
        Ok(())
    }

    pub fn thaw(&mut self) {
        if let Self::Frozen(resume) = *self {
            *self = match resume {
                Resume::Ready => Self::Runnable,
                Resume::Notification {
                    object,
                    mask,
                    deadline,
                } => Self::WaitingNotification {
                    object,
                    mask,
                    deadline,
                },
                Resume::Sleep {
                    deadline,
                    wake_on_ipc,
                } => Self::Sleeping {
                    deadline,
                    wake_on_ipc,
                },
            };
        }
    }
}

/// Device capabilities cannot be handed to an inactive owner. Also inspect
/// frames separately in the runtime for active DMA mappings.
pub fn exclusive_device(kind: ObjectType) -> bool {
    matches!(
        kind,
        ObjectType::Irq
            | ObjectType::MmioRegion
            | ObjectType::DmaDomain
            | ObjectType::NetworkDevice
    )
}
