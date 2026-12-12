//! Single producer (windowd) and single consumer (Mica) on the shared GUI page.
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicU32, Ordering};
use microsystem_abi::{Status, gui};

const CAPACITY: u32 = gui::EVENT_CAPACITY as u32;
// A page holds 126 events. Wrapping at 2^32 would reuse a live slot because
// 126 does not divide 2^32. End the last complete lap instead.
const WRAP: u32 = (u32::MAX / CAPACITY) * CAPACITY;

fn next(cursor: u32) -> u32 {
    if cursor + 1 == WRAP { 0 } else { cursor + 1 }
}

fn distance(head: u32, tail: u32) -> Result<u32, Status> {
    if head >= WRAP || tail >= WRAP {
        return Err(Status::Invalid);
    }
    let count = if head >= tail {
        head - tail
    } else {
        WRAP - tail + head
    };
    if count > CAPACITY {
        return Err(Status::Invalid);
    }
    Ok(count)
}

pub struct EventRing(*mut gui::EventRingHeaderV1);

impl EventRing {
    /// # Safety
    /// The caller keeps an aligned, initialized GUI event page mapped for this
    /// view's lifetime. Only windowd publishes events. Only the owning client
    /// consumes them, either directly or through a synchronous acknowledgement.
    pub unsafe fn from_page(page: *mut u8) -> Self {
        Self(page.cast())
    }

    fn head(&self) -> &AtomicU32 {
        unsafe { AtomicU32::from_ptr(addr_of_mut!((*self.0).head)) }
    }

    fn tail(&self) -> &AtomicU32 {
        unsafe { AtomicU32::from_ptr(addr_of_mut!((*self.0).tail)) }
    }

    fn state(&self) -> Result<(u32, u32, u32), Status> {
        unsafe {
            if addr_of_mut!((*self.0).magic).read_volatile() != gui::EVENT_MAGIC
                || addr_of_mut!((*self.0).version).read_volatile() != gui::VERSION
                || addr_of_mut!((*self.0).capacity).read_volatile() as u32 != CAPACITY
            {
                return Err(Status::Invalid);
            }
        }
        let head = self.head().load(Ordering::Acquire);
        let tail = self.tail().load(Ordering::Acquire);
        Ok((head, tail, distance(head, tail)?))
    }

    fn slot(&self, cursor: u32) -> *mut gui::Event {
        unsafe {
            self.0
                .cast::<u8>()
                .add(gui::EVENT_RING_HEADER_BYTES)
                .cast::<gui::Event>()
                .add((cursor % CAPACITY) as usize)
        }
    }

    pub fn available(&self) -> Result<usize, Status> {
        let (_, _, used) = self.state()?;
        Ok((CAPACITY - used) as usize)
    }

    pub fn push(&self, event: gui::Event) -> Result<(), Status> {
        let (head, _, used) = self.state()?;
        if used == CAPACITY {
            return Err(Status::Busy);
        }
        unsafe { self.slot(head).write_volatile(event) };
        self.head().store(next(head), Ordering::Release);
        Ok(())
    }

    pub fn pop(&self) -> Result<Option<gui::Event>, Status> {
        let (_, tail, used) = self.state()?;
        if used == 0 {
            return Ok(None);
        }
        let event = unsafe { self.slot(tail).read_volatile() };
        self.tail().store(next(tail), Ordering::Release);
        Ok(Some(event))
    }

    /// Older clients submit EventConsumed after advancing the shared tail.
    /// An acknowledgement can repeat that position but cannot rewind it.
    pub fn acknowledge(&self, position: u32) -> Result<(), Status> {
        let (_, tail, used) = self.state()?;
        if distance(position, tail)? > used {
            return Err(Status::Invalid);
        }
        self.tail().store(position, Ordering::Release);
        Ok(())
    }
}

#[test]
fn full_ring_preserves_fifo_across_rollover_and_rejects_stale_acks() {
    let mut page = [0u32; gui::EVENT_BYTES / 4];
    let base = page.as_mut_ptr().cast::<u8>();
    let start = WRAP - 3;
    unsafe {
        base.cast::<gui::EventRingHeaderV1>()
            .write(gui::EventRingHeaderV1 {
                magic: gui::EVENT_MAGIC,
                version: gui::VERSION,
                capacity: CAPACITY as u16,
                head: start,
                tail: start,
                ..Default::default()
            });
    }
    let ring = unsafe { EventRing::from_page(base) };
    for window in 0..CAPACITY {
        ring.push(gui::Event {
            window,
            ..Default::default()
        })
        .unwrap();
    }
    assert_eq!(ring.available(), Ok(0));
    assert_eq!(ring.push(Default::default()), Err(Status::Busy));
    assert_eq!(ring.pop().unwrap().unwrap().window, 0);
    assert_eq!(ring.acknowledge(start), Err(Status::Invalid));
    ring.acknowledge(start + 1).unwrap();
    for window in 1..CAPACITY {
        assert_eq!(ring.pop().unwrap().unwrap().window, window);
    }
    assert_eq!(ring.pop(), Ok(None));
    assert_eq!(ring.available(), Ok(gui::EVENT_CAPACITY));
    assert_eq!(ring.acknowledge(CAPACITY - 2), Err(Status::Invalid));
}
