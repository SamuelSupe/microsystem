use microsystem_abi::{CapHandle, Message, ObjectType, Rights, Status};
use microsystem_kernel::capability::{CapabilityTable, MAX_CAPABILITIES};
use microsystem_kernel::elf::{EM_AARCH64, ET_EXEC, ElfImage, PF_W, PF_X, USER_MIN};
use microsystem_kernel::ipc::{EndpointQueue, Envelope, ReplySlot};
use microsystem_kernel::memory::{FrameAllocator, Mapping, PAGE_SIZE};
use microsystem_kernel::scheduler::{Scheduler, ThreadState};
use microsystem_kernel::thread::{ThreadState as Resident, exclusive_device};

#[test]
fn freeze_defers_to_ipc_completion_and_preserves_unread_replies() {
    for original in [
        Resident::Sending {
            endpoint: 7,
            reply_buffer: 4096,
            deadline: 500,
        },
        Resident::WaitingReply {
            server: 6,
            reply_buffer: 4096,
            deadline: 500,
        },
        Resident::Receiving {
            endpoint: 7,
            buffer: 8192,
            deadline: 1000,
        },
    ] {
        let mut task = original;
        let blockers = task.blockers(&ReplySlot::Idle, false, false);
        assert_eq!(task.freeze(blockers), Err(Status::Busy));
        assert_eq!(task, original);
    }
    let mut task = Resident::Runnable;
    let mut mailbox = ReplySlot::Idle;
    assert_eq!(
        task.freeze(task.blockers(&mailbox, true, false)),
        Err(Status::Busy)
    );
    mailbox.begin(7).unwrap();
    assert_eq!(
        task.freeze(task.blockers(&mailbox, false, false)),
        Err(Status::Busy)
    );
    assert_eq!(task, Resident::Runnable);
    let reply = Message::new(6, 14);
    mailbox.complete(7, reply).unwrap();
    task.freeze(task.blockers(&mailbox, false, false)).unwrap();
    assert!(matches!(task, Resident::Frozen(_)));
    task.thaw();
    assert_eq!(task, Resident::Runnable);
    assert_eq!(mailbox.result(), Ok(reply));
}

#[test]
fn freeze_restores_masks_and_absolute_deadlines_without_rearming() {
    for original in [
        Resident::WaitingNotification {
            object: 12,
            mask: 1 << 7,
            deadline: 900,
        },
        Resident::WaitingNotification {
            object: 15,
            mask: 0xff,
            deadline: 0,
        },
        Resident::Sleeping {
            deadline: 42,
            wake_on_ipc: true,
        },
    ] {
        let mut task = original;
        task.freeze(0).unwrap();
        task.freeze(0).unwrap();
        assert!(matches!(task, Resident::Frozen(_)));
        task.thaw();
        task.thaw();
        assert_eq!(task, original);
    }
    let mut exited = Resident::Exited;
    exited.thaw();
    assert_eq!(exited.freeze(0), Err(Status::NotFound));
}

#[test]
fn device_owners_and_running_cores_cannot_be_acknowledged_as_stopped() {
    for cpu in 0..2 {
        let mut task = Resident::Running { cpu };
        assert_eq!(
            task.freeze(task.blockers(&ReplySlot::Idle, false, false)),
            Err(Status::Busy)
        );
        assert_eq!(task, Resident::Running { cpu });
    }
    let mut table = CapabilityTable::new();
    let mut task = Resident::Runnable;
    for kind in [
        ObjectType::DmaDomain,
        ObjectType::MmioRegion,
        ObjectType::Irq,
        ObjectType::NetworkDevice,
    ] {
        let lease = table.insert_root(44, kind, Rights::READ).unwrap();
        let occupied = table
            .capabilities()
            .any(|c| exclusive_device(c.object_type));
        assert_eq!(
            task.freeze(task.blockers(&ReplySlot::Idle, false, occupied)),
            Err(Status::Busy)
        );
        table.delete(lease).unwrap();
    }
    let occupied = table
        .capabilities()
        .any(|c| exclusive_device(c.object_type));
    task.freeze(task.blockers(&ReplySlot::Idle, false, occupied))
        .unwrap();
    assert!(matches!(task, Resident::Frozen(_)));
}

fn rights(bits: &[Rights]) -> Rights {
    Rights(bits.iter().fold(0, |value, right| value | right.0))
}

#[test]
fn asynchronous_reply_is_owned_until_consumed_and_other_calls_can_progress() {
    let mut waiting = ReplySlot::Idle;
    let mut independent = ReplySlot::Idle;
    let reply = Message::new(6, 1);
    waiting.begin(7).unwrap();
    assert_eq!(waiting.result(), Err(Status::Busy));
    independent.begin(9).unwrap();
    independent.complete(9, reply).unwrap();
    assert_eq!(independent.result(), Ok(reply));
    assert_eq!(waiting.complete(9, reply), Err(Status::AccessDenied));
    waiting.complete(7, reply).unwrap();
    assert_eq!(waiting.begin(7), Err(Status::Busy));
    assert_eq!(waiting.result(), Ok(reply));
    assert_eq!(waiting.result(), Ok(reply));
    waiting = ReplySlot::Idle;
    waiting.begin(7).unwrap();
}

#[test]
fn service_boot_snapshot_retains_handles_without_resurrecting_runtime_resources() {
    let mut table = CapabilityTable::new();
    let boot = table
        .insert_root(27, ObjectType::Endpoint, Rights::READ)
        .unwrap();
    let runtime = table
        .insert_root(1000, ObjectType::Frame, Rights::READ)
        .unwrap();
    let mut restored = table.snapshot_matching(|capability| capability.object < 100);
    assert_eq!(restored.lookup(boot, Rights::READ).unwrap().object, 27);
    assert_eq!(
        restored.lookup(runtime, Rights::READ),
        Err(Status::BadCapability)
    );
    let replacement = restored
        .insert_root(1001, ObjectType::Frame, Rights::READ)
        .unwrap();
    assert_ne!(runtime, replacement);
}

#[test]
fn capability_generation_blocks_stale_handles_and_limits_rights() {
    let mut table = CapabilityTable::new();
    let root = table
        .insert_root(
            42,
            ObjectType::Frame,
            rights(&[Rights::READ, Rights::WRITE, Rights::GRANT, Rights::MANAGE]),
        )
        .unwrap();
    let read_only = table.copy_cap(root, Rights::READ).unwrap();
    assert_eq!(table.lookup(read_only, Rights::READ).unwrap().object, 42);
    assert_eq!(
        table.copy_cap(read_only, Rights::WRITE),
        Err(Status::AccessDenied)
    );

    table.delete(read_only).unwrap();
    assert_eq!(
        table.lookup(read_only, Rights::READ),
        Err(Status::BadCapability)
    );
    let recycled = table
        .insert_root(43, ObjectType::Frame, Rights::READ)
        .unwrap();
    assert_eq!(recycled.slot(), read_only.slot());
    assert_ne!(recycled.generation(), read_only.generation());
    assert_eq!(
        table.lookup(read_only, Rights::READ),
        Err(Status::BadCapability)
    );
}

#[test]
fn revoke_does_not_cross_generation_reuse_into_old_descendants() {
    let mut table = CapabilityTable::new();
    let old_parent = table
        .insert_root(
            7,
            ObjectType::Endpoint,
            rights(&[Rights::READ, Rights::GRANT, Rights::MANAGE]),
        )
        .unwrap();
    let old_child = table.copy_cap(old_parent, Rights::READ).unwrap();

    table.delete(old_parent).unwrap();
    let new_parent = table
        .insert_root(
            8,
            ObjectType::Endpoint,
            rights(&[Rights::READ, Rights::GRANT, Rights::MANAGE]),
        )
        .unwrap();
    assert_eq!(new_parent.slot(), old_parent.slot());
    assert_ne!(new_parent.generation(), old_parent.generation());

    table.revoke(new_parent).unwrap();
    assert!(table.lookup(old_child, Rights::READ).is_ok());
    assert!(table.lookup(new_parent, Rights::MANAGE).is_ok());
}

#[test]
fn revoke_removes_the_entire_derived_capability_tree() {
    let mut table = CapabilityTable::new();
    let root = table
        .insert_root(
            7,
            ObjectType::Endpoint,
            rights(&[Rights::READ, Rights::GRANT, Rights::MANAGE]),
        )
        .unwrap();
    let child = table
        .copy_cap(root, rights(&[Rights::READ, Rights::GRANT]))
        .unwrap();
    let grandchild = table.copy_cap(child, Rights::READ).unwrap();
    assert_eq!(table.revoke(root).unwrap(), 2);
    assert!(table.lookup(root, Rights::MANAGE).is_ok());
    assert_eq!(
        table.lookup(child, Rights::READ),
        Err(Status::BadCapability)
    );
    assert_eq!(
        table.lookup(grandchild, Rights::READ),
        Err(Status::BadCapability)
    );
    assert_eq!(table.len(), 1);
}

#[test]
fn cross_table_derivation_survives_generation_reuse_and_global_revoke() {
    let mut sender = CapabilityTable::new();
    let mut receiver = CapabilityTable::new();
    let root = sender
        .insert_root_with_node(
            100,
            ObjectType::Endpoint,
            rights(&[Rights::READ, Rights::GRANT, Rights::MANAGE]),
            0x100,
        )
        .unwrap();
    let exported = sender.capability(root, Rights::GRANT).unwrap();
    let imported = receiver.import_copy(exported, 0x200).unwrap();
    let child = receiver
        .copy_cap_with_node(imported, Rights::READ, 0x201)
        .unwrap();

    sender.delete(root).unwrap();
    let replacement = sender
        .insert_root_with_node(
            101,
            ObjectType::Endpoint,
            rights(&[Rights::READ, Rights::GRANT, Rights::MANAGE]),
            0x300,
        )
        .unwrap();
    assert_eq!(replacement.slot(), root.slot());
    assert_ne!(replacement.generation(), root.generation());
    assert_eq!(receiver.lookup(imported, Rights::READ).unwrap().object, 100);

    // A cross-table revoke walks stable derivation nodes, not slot handles.
    let mut nodes = [0u32; 4];
    nodes[0] = exported.node;
    let mut node_count = 1;
    loop {
        let mut changed = false;
        changed |= sender.collect_child_nodes(&mut nodes, &mut node_count);
        changed |= receiver.collect_child_nodes(&mut nodes, &mut node_count);
        if !changed {
            break;
        }
    }
    assert_eq!(&nodes[..node_count], &[0x100, 0x200, 0x201]);
    sender.delete_nodes(&nodes[1..node_count]);
    receiver.delete_nodes(&nodes[1..node_count]);
    assert_eq!(
        receiver.lookup(imported, Rights::READ),
        Err(Status::BadCapability)
    );
    assert_eq!(
        receiver.lookup(child, Rights::READ),
        Err(Status::BadCapability)
    );
    assert!(sender.lookup(replacement, Rights::MANAGE).is_ok());
}

#[test]
fn move_failure_when_destination_is_full_is_atomic() {
    let mut table = CapabilityTable::new();
    let source = table
        .insert_root(1, ObjectType::Frame, Rights::READ)
        .unwrap();
    for object in 2..=(MAX_CAPABILITIES as u32 - 1) {
        table
            .insert_root(object, ObjectType::Frame, Rights::READ)
            .unwrap();
    }
    assert_eq!(table.free_slots(), 0);
    assert_eq!(table.move_cap(source), Err(Status::NoMemory));
    assert_eq!(table.lookup(source, Rights::READ).unwrap().object, 1);
}

#[test]
fn allocator_respects_reservations_and_double_release() {
    let mut allocator = FrameAllocator::empty();
    allocator.initialize(0x1000_0000, PAGE_SIZE * 4).unwrap();
    allocator.reserve(0x1000_1000, PAGE_SIZE).unwrap();
    assert_eq!(allocator.allocate().unwrap(), 0x1000_0000);
    assert_eq!(allocator.allocate().unwrap(), 0x1000_2000);
    assert_eq!(allocator.free_frames(), 1);
    assert_eq!(
        allocator.release(0x1000_0000),
        Ok(()),
        "allocated frames may be returned"
    );
    assert_eq!(allocator.release(0x1000_0000), Err(Status::Invalid));
    assert_eq!(allocator.release(0x1000_1000), Err(Status::Invalid));
}

#[test]
fn firmware_low_memory_stays_reserved_after_main_ram_exhaustion() {
    use microsystem_kernel::memory::PhysicalRange;
    let mut allocator = FrameAllocator::empty();
    allocator.initialize_regions(&[
        PhysicalRange { base: 0, bytes: 4 * PAGE_SIZE },
        PhysicalRange { base: 0x0200_0000, bytes: 2 * PAGE_SIZE },
    ]).unwrap();
    allocator.reserve(0, 0x0200_0000).unwrap();
    assert_eq!(allocator.allocate().unwrap(), 0x0200_0000);
    assert_eq!(allocator.allocate().unwrap(), 0x0200_1000);
    assert_eq!(allocator.allocate(), Err(Status::NoMemory));
    assert_eq!(allocator.release(0x1000), Err(Status::Invalid));
}

#[test]
fn frame_cleanup_respects_holes_and_allocator_wrap() {
    use microsystem_kernel::memory::frame_runs;

    let mut allocator = FrameAllocator::empty();
    allocator.initialize(0x1000, 7 * PAGE_SIZE).unwrap();
    let other_owner = allocator.allocate().unwrap();
    allocator.reserve(0x4000, PAGE_SIZE).unwrap();
    let mut pages: Vec<_> = (0..5).map(|_| allocator.allocate().unwrap()).collect();
    allocator.release(other_owner).unwrap();
    pages.push(allocator.allocate().unwrap());
    let runs: Vec<_> = frame_runs(pages.into_iter()).collect();
    assert_eq!(runs, [0x2000..=0x3000, 0x5000..=0x7000, 0x1000..=0x1000]);
}

#[test]
fn mapping_validation_enforces_alignment_and_w_x() {
    let valid = Mapping {
        virtual_address: 0x4000,
        physical_address: 0x8000,
        writable: true,
        executable: false,
        user: true,
    };
    assert_eq!(valid.validate().unwrap(), valid);
    assert_eq!(
        Mapping {
            executable: true,
            ..valid
        }
        .validate(),
        Err(Status::AccessDenied)
    );
    assert_eq!(
        Mapping {
            virtual_address: 0x4001,
            ..valid
        }
        .validate(),
        Err(Status::Invalid)
    );
}

#[test]
fn elf_loader_rejects_wx_segments_sharing_one_page() {
    let mut image = vec![0u8; 0x140];
    image[0..4].copy_from_slice(b"\x7fELF");
    image[4] = 2;
    image[5] = 1;
    put_u16(&mut image, 16, ET_EXEC);
    put_u16(&mut image, 18, test_machine());
    put_u64(&mut image, 24, USER_MIN);
    put_u64(&mut image, 32, 64);
    put_u16(&mut image, 54, 56);
    put_u16(&mut image, 56, 2);

    // The byte ranges are disjoint, but both segments resolve to page
    // 0x0040_0000. Mapping them independently could let the second segment
    // replace the first page's execute permission with write permission.
    put_load_segment(&mut image, 64, 0x100, USER_MIN, 0x10, PF_X);
    put_load_segment(&mut image, 120, 0x120, USER_MIN + 0x10, 0x10, PF_W);

    assert!(matches!(ElfImage::parse(&image), Err(Status::Invalid)));
}

#[test]
fn static_loader_rejects_interpreters_and_dynamic_tables_before_execution() {
    for kind in [2, 3] {
        let mut image = vec![0u8; 0x140];
        image[..4].copy_from_slice(b"\x7fELF");
        image[4] = 2;
        image[5] = 1;
        put_u16(&mut image, 16, ET_EXEC);
        put_u16(&mut image, 18, test_machine());
        put_u64(&mut image, 24, USER_MIN);
        put_u64(&mut image, 32, 64);
        put_u16(&mut image, 54, 56);
        put_u16(&mut image, 56, 2);
        put_load_segment(&mut image, 64, 0x100, USER_MIN, 0x10, PF_X);
        put_u32(&mut image, 120, kind);
        assert!(matches!(ElfImage::parse(&image), Err(Status::NotSupported)));
    }
}

fn test_machine() -> u16 {
    if cfg!(target_arch = "x86_64") {
        microsystem_kernel::elf::EM_X86_64
    } else if cfg!(target_arch = "riscv64") {
        microsystem_kernel::elf::EM_RISCV
    } else {
        EM_AARCH64
    }
}

fn put_load_segment(
    image: &mut [u8],
    offset: usize,
    file_offset: u64,
    virtual_address: u64,
    size: u64,
    flags: u32,
) {
    put_u32(image, offset, 1);
    put_u32(image, offset + 4, flags);
    put_u64(image, offset + 8, file_offset);
    put_u64(image, offset + 16, virtual_address);
    put_u64(image, offset + 32, size);
    put_u64(image, offset + 40, size);
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn scheduler_preempts_and_wakes_threads_without_losing_fifo_order() {
    let mut scheduler = Scheduler::new();
    let first = scheduler.create(1).unwrap();
    let second = scheduler.create(2).unwrap();
    assert_eq!(scheduler.schedule(0), Some(first));
    assert_eq!(scheduler.thread(first).unwrap().state, ThreadState::Running);
    scheduler.preempt(first).unwrap();
    assert_eq!(scheduler.schedule(1), Some(second));
    scheduler.block(second).unwrap();
    assert_eq!(scheduler.schedule(0), Some(first));
    scheduler.block(first).unwrap();
    assert_eq!(scheduler.schedule(0), None);
    scheduler.wake(second).unwrap();
    assert_eq!(scheduler.schedule(0), Some(second));
}

#[test]
fn cancelled_senders_leave_fifo_order_and_room_for_reused_slots() {
    let mut queue = EndpointQueue::<4, usize>::new();
    for task in 0..4 {
        queue.send(task).unwrap();
    }
    assert_eq!(queue.receive(), Some(0));
    queue.send(4).unwrap();
    queue.remove(2);
    queue.remove(1);
    queue.remove(1);
    queue.send(2).unwrap();
    queue.send(1).unwrap();
    for expected in [3, 4, 2, 1] {
        assert_eq!(queue.front(), Some(expected));
        assert_eq!(queue.receive(), Some(expected));
    }
    assert_eq!(queue.front(), None);
}

#[test]
fn endpoint_queue_is_fifo_and_has_a_hard_capacity_bound() {
    let mut queue = EndpointQueue::<2>::new();
    let first = Envelope {
        sender: 1,
        message: Message::new(1, 1),
    };
    let second = Envelope {
        sender: 2,
        message: Message::new(1, 2),
    };
    queue.send(first).unwrap();
    queue.send(second).unwrap();
    assert_eq!(queue.send(first), Err(Status::Busy));
    assert_eq!(queue.receive(), Some(first));
    assert_eq!(queue.receive(), Some(second));
    assert_eq!(queue.receive(), None);
}

#[test]
fn zero_capacity_endpoint_cannot_accept_messages() {
    let mut queue = EndpointQueue::<0>::new();
    let envelope = Envelope {
        sender: 1,
        message: Message::new(1, 1),
    };
    assert_eq!(queue.send(envelope), Err(Status::Busy));
    assert!(queue.receive().is_none());
    assert_eq!(CapHandle::INVALID.generation(), 0);
}
