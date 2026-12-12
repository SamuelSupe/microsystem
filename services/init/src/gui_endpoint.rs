//! Ownership follows the session token, even after the process slot is reused.
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use microsystem_abi::{CapHandle, Message, Rights, Status, boot_cap, gui, protocol, script};

static GUI_ENDPOINT_OWNERS: [AtomicU64; gui::MAX_DYNAMIC_CLIENTS] =
    [const { AtomicU64::new(0) }; gui::MAX_DYNAMIC_CLIENTS];
static RETIRING: AtomicU32 = AtomicU32::new(0);

pub(super) fn reserve(token: u64) -> Option<usize> {
    GUI_ENDPOINT_OWNERS
        .iter()
        .enumerate()
        .find_map(|(index, owner)| {
            owner
                .compare_exchange(0, token, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
                .then_some(index)
        })
}

pub(super) fn release(index: usize, token: u64) {
    if let Some(owner) = GUI_ENDPOINT_OWNERS.get(index) {
        let _ = owner.compare_exchange(token, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

pub(super) fn initialize_ring(events: CapHandle) -> Result<(), Status> {
    microsystem_user_rt::frame_map(
        events,
        script::GUI_EVENT_VA,
        Rights(Rights::READ.0 | Rights::WRITE.0),
    )?;
    unsafe { core::ptr::write_bytes(script::GUI_EVENT_VA as *mut u8, 0, gui::EVENT_BYTES) };
    let header = unsafe { &mut *(script::GUI_EVENT_VA as *mut gui::EventRingHeaderV1) };
    *header = gui::EventRingHeaderV1 {
        magic: gui::EVENT_MAGIC,
        version: gui::VERSION,
        capacity: gui::EVENT_CAPACITY as u16,
        ..gui::EventRingHeaderV1::default()
    };
    microsystem_user_rt::frame_unmap(events, script::GUI_EVENT_VA)
}

pub(super) fn register(
    endpoint_slot: usize,
    pid: u64,
    token: u64,
    desktop_application: Option<gui::Application>,
    commands: CapHandle,
    events: CapHandle,
    notification: CapHandle,
) -> Result<(), Status> {
    let _ = microsystem_user_rt::debug_write_u64(
        b"[gui] mica registration requested endpoint=",
        endpoint_slot as u64,
        b"\n",
    );
    let mut request = Message::new(protocol::GUI, gui::Operation::RegisterClient as u16);
    request.words[0] = endpoint_slot as u64;
    request.words[1] = pid;
    request.words[2] = token;
    request.words[3] = desktop_application.map_or(0, |application| application as u64);
    request.caps[0] = commands;
    request.caps[1] = events;
    request.caps[2] = notification;
    let mut reply = Message::new(protocol::GUI, 0);
    let deadline = microsystem_user_rt::clock_now()?.saturating_add(2_000_000_000);
    if let Err(status) = microsystem_user_rt::ipc_call(
        boot_cap::GUI_CONFIG_ENDPOINT,
        &request,
        &mut reply,
        deadline,
    ) {
        let _ = microsystem_user_rt::debug_write_u64(
            b"[gui] mica registration IPC failed status=",
            (status as i64).unsigned_abs(),
            b"\n",
        );
        return Err(status);
    }
    let result = super::status_word(reply.words[5]);
    if let Err(status) = result {
        let _ = microsystem_user_rt::debug_write_u64(
            b"[gui] mica registration rejected status=",
            (status as i64).unsigned_abs(),
            b"\n",
        );
    }
    result
}

pub(super) fn retire(index: usize, token: u64) {
    if GUI_ENDPOINT_OWNERS[index].load(Ordering::Acquire) != token {
        return;
    }
    let mut request = Message::new(protocol::GUI, gui::Operation::UnregisterClient as u16);
    request.words[0] = index as u64;
    request.words[2] = token;
    let mut reply = Message::new(protocol::GUI, 0);
    let deadline = microsystem_user_rt::clock_now()
        .unwrap_or(1)
        .saturating_add(500_000_000);
    let result = microsystem_user_rt::ipc_call(
        boot_cap::GUI_CONFIG_ENDPOINT,
        &request,
        &mut reply,
        deadline,
    );
    // A timeout may occur on either side of delivery. A token-specific
    // NotFound acknowledges an earlier attempt or a windowd restart.
    if result.is_ok()
        && reply.protocol == protocol::GUI
        && reply.opcode == request.opcode
        && matches!(
            super::status_word(reply.words[5]),
            Ok(()) | Err(Status::NotFound)
        )
    {
        RETIRING.fetch_and(!(1 << index), Ordering::AcqRel);
        release(index, token);
    } else {
        RETIRING.fetch_or(1 << index, Ordering::AcqRel);
    }
}

pub(super) fn retry_retired() {
    let index = RETIRING.load(Ordering::Acquire).trailing_zeros() as usize;
    if let Some(owner) = GUI_ENDPOINT_OWNERS.get(index) {
        retire(index, owner.load(Ordering::Acquire));
    }
}
