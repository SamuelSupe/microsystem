//! Mobile GUI application lifecycle. All state transitions use the same lock
//! as IPC delivery, timer expiry, notifications and both CPU dispatch paths.
use super::*;
use microsystem_abi::{
    Syscall, boot_cap, gui,
    mobile_task::{self as abi, InfoV1, Operation},
};
use microsystem_kernel::thread::exclusive_device;

const REMOTE_STOP_NS: u64 = 2_000_000;
const RECLAIMED: i64 = -125;

pub fn handle_mobile_task(frame: &mut ExceptionFrame, syscall: u64) -> Option<u64> {
    if syscall != Syscall::MobileTask as u64 {
        return None;
    }
    let result = if gui::MOBILE {
        control(frame)
    } else {
        Err(Status::NotSupported)
    };
    frame.registers[0] = result.err().unwrap_or(Status::Ok) as i64 as u64;
    Some(0)
}

fn control(frame: &ExceptionFrame) -> Result<(), Status> {
    if !active_on_current_cpu() {
        return Err(Status::AccessDenied);
    }
    let [pid, token, code, pointer, bytes, reserved] = frame.registers[..6].try_into().unwrap();
    let op = match code {
        0 => Operation::Inspect,
        1 => Operation::Freeze,
        2 => Operation::Thaw,
        3 => Operation::Reclaim,
        _ => return Err(Status::Invalid),
    };
    if bytes != mem::size_of::<InfoV1>() as u64 || reserved != 0 {
        return Err(Status::Invalid);
    }
    let mut guard = lock_state();
    if current_task(unsafe { &*STATE.0.get() }) != WINDOWD_TASK {
        return Err(Status::AccessDenied);
    }
    let (task, index) = application_slot(pid)?;
    if !validate_user_range(WINDOWD_TASK, pointer, bytes, true) {
        return Err(Status::Fault);
    }

    // Never acknowledge a remote CPU until its user registers are saved.
    // Release the ticket between probes, and cancel under the lock on timeout.
    let limit = arch::clock_nanos().saturating_add(REMOTE_STOP_NS);
    loop {
        let state = unsafe { &mut *STATE.0.get() };
        let thread = state.threads[task];
        if matches!(
            thread,
            ThreadState::Exited | ThreadState::Terminating { .. }
        ) {
            return Err(Status::NotFound);
        }
        let slot = &mut state.applications[index];
        if token == 0 || slot.gui_token != token {
            return Err(Status::AccessDenied);
        }
        let requested = mem::take(&mut slot.freeze_requested);
        let bits = blockers(state, task);
        match op {
            Operation::Inspect => {}
            Operation::Freeze => {
                if bits == abi::RUNNING
                    && let ThreadState::Running { cpu } = thread
                {
                    if arch::clock_nanos() >= limit {
                        return Err(Status::Busy);
                    }
                    state.applications[index].freeze_requested = true;
                    drop(guard);
                    if !requested {
                        arch::send_reschedule(cpu);
                    }
                    core::hint::spin_loop();
                    guard = lock_state();
                    continue;
                }
                state.threads[task].freeze(bits)?;
            }
            Operation::Thaw => state.threads[task].thaw(),
            Operation::Reclaim => {
                if !matches!(thread, ThreadState::Frozen(_)) || bits != 0 {
                    return Err(Status::Busy);
                }
            }
        }
        let info = accounting(state, task, bits);
        copy_to_user(
            WINDOWD_TASK,
            pointer,
            (&info as *const InfoV1).cast(),
            bytes as usize,
        )
        .ok_or(Status::Fault)?;
        if op == Operation::Reclaim {
            finish_application(state, task, RECLAIMED);
        }
        if op == Operation::Thaw && matches!(thread, ThreadState::Frozen(_)) {
            // Restore a wait before consuming pending bits or its original
            // absolute deadline. A completed notification wins exactly once.
            wake_notifications(None);
            expire_deadlines();
            arch::send_reschedule(0);
            arch::send_reschedule(1);
            arch::send_event();
        }
        return Ok(());
    }
}

pub(super) fn park_if_requested(state: &mut State, task: usize) {
    let Some(index) = task
        .checked_sub(APPLICATION_START)
        .filter(|i| *i < APPLICATION_COUNT)
    else {
        return;
    };
    if state.applications[index].freeze_requested {
        let bits = blockers(state, task);
        // A request could have entered IPC since we sent the IPI. In that
        // case keep the runnable client eligible to finish its operation.
        let _ = state.threads[task].freeze(bits);
    }
}

fn blockers(state: &State, task: usize) -> u32 {
    let table = unsafe { &(&*CAPS.0.get())[task] };
    let device = table.capabilities().any(|cap| match cap.object_type {
        ObjectType::Frame => runtime_frame_is_dma_mapped(cap.object),
        ObjectType::FrameRegion => frame_region(cap.object).is_some_and(|region| {
            region.frames[..region.pages as usize]
                .iter()
                .copied()
                .any(runtime_frame_is_dma_mapped)
        }),
        kind => exclusive_device(kind),
    });
    state.threads[task].blockers(
        &state.async_replies[task],
        state.reply_to[task].is_some(),
        device,
    )
}

fn accounting(state: &State, task: usize, blockers: u32) -> InfoV1 {
    let slot = &state.applications[task - APPLICATION_START];
    let mut cpu_ticks = slot.cpu_ticks.iter().sum::<u64>();
    if let ThreadState::Running { cpu } = state.threads[task] {
        cpu_ticks = cpu_ticks
            .saturating_add(arch::timer_ticks(cpu).saturating_sub(state.last_accounted_ticks[cpu]));
    }
    let anonymous_pages = virtual_memory::resident_pages(task);
    let table = unsafe { &(&*CAPS.0.get())[task] };
    let gui_pages = [boot_cap::SCRIPT_GUI_COMMANDS, boot_cap::SCRIPT_GUI_EVENTS]
        .into_iter()
        .filter_map(|cap| table.lookup(cap, Rights::MAP).ok())
        .map(|cap| frame_region(cap.object).map_or(1, |region| region.pages as u32))
        .sum();
    InfoV1 {
        version: 1,
        frozen: matches!(state.threads[task], ThreadState::Frozen(_)) as u32,
        dispatches: slot.dispatches,
        cpu_ticks,
        wakeups: slot.wakeups,
        anonymous_pages,
        shared_pages: task_owned_pages(task).saturating_sub(anonymous_pages),
        gui_pages,
        free_pages: physical_memory::free_frames() as u32,
        blockers,
        reserved: 0,
    }
}
