use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_arch = "aarch64")]
static UART_BASE: AtomicUsize = AtomicUsize::new(0xffff_ff80_0900_0000);
#[cfg(target_arch = "riscv64")]
static UART_BASE: AtomicUsize = AtomicUsize::new(0xffff_ffc0_1000_0000);
#[cfg(target_arch = "x86_64")]
static UART_BASE: AtomicUsize = AtomicUsize::new(0x3f8);
static PRINT_NEXT: AtomicUsize = AtomicUsize::new(0);
static PRINT_SERVING: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
const TX_OFFSET: usize = 0x00;
#[cfg(target_arch = "aarch64")]
const READY_OFFSET: usize = 0x18;
#[cfg(target_arch = "aarch64")]
const READY_MASK: u32 = 1 << 5;
#[cfg(target_arch = "riscv64")]
const TX_OFFSET: usize = 0x00;
#[cfg(target_arch = "riscv64")]
const READY_OFFSET: usize = 0x05;
#[cfg(target_arch = "riscv64")]
const READY_MASK: u32 = 1 << 5;
#[cfg(target_arch = "x86_64")]
const TX_OFFSET: usize = 0x00;

pub struct Uart;

impl Uart {
    fn read_reg(offset: usize) -> u32 {
        let base = UART_BASE.load(Ordering::Relaxed);
        #[cfg(target_arch = "riscv64")]
        unsafe {
            core::ptr::read_volatile((base + offset) as *const u8) as u32
        }
        #[cfg(target_arch = "aarch64")]
        unsafe {
            core::ptr::read_volatile((base + offset) as *const u32)
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            let value: u8;
            core::arch::asm!(
                "in al, dx",
                in("dx") (base + offset) as u16,
                out("al") value,
                options(nomem, nostack, preserves_flags)
            );
            value as u32
        }
    }
    fn write_reg(offset: usize, value: u32) {
        let base = UART_BASE.load(Ordering::Relaxed);
        #[cfg(target_arch = "riscv64")]
        unsafe {
            core::ptr::write_volatile((base + offset) as *mut u8, value as u8)
        }
        #[cfg(target_arch = "aarch64")]
        unsafe {
            core::ptr::write_volatile((base + offset) as *mut u32, value)
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            core::arch::asm!(
                "out dx, al",
                in("dx") (base + offset) as u16,
                in("al") value as u8,
                options(nomem, nostack, preserves_flags)
            )
        }
    }

    pub fn put(byte: u8) {
        #[cfg(target_arch = "aarch64")]
        while Self::read_reg(READY_OFFSET) & READY_MASK != 0 {
            core::hint::spin_loop();
        }
        #[cfg(target_arch = "riscv64")]
        while Self::read_reg(READY_OFFSET) & READY_MASK == 0 {
            core::hint::spin_loop();
        }
        #[cfg(target_arch = "x86_64")]
        while Self::read_reg(5) & (1 << 5) == 0 {
            core::hint::spin_loop();
        }
        Self::write_reg(TX_OFFSET, byte as u32);
    }

    #[cfg(target_arch = "x86_64")]
    pub fn get() -> Option<u8> {
        (Self::read_reg(5) & 1 != 0).then(|| Self::read_reg(0) as u8)
    }
}

pub fn initialize(physical: usize) {
    if physical != 0 {
        #[cfg(not(target_arch = "x86_64"))]
        UART_BASE.store(
            crate::arch::phys_to_virt(physical as u64),
            Ordering::Relaxed,
        );
        #[cfg(target_arch = "x86_64")]
        UART_BASE.store(physical, Ordering::Relaxed);
        enable_receive_fifo();
    }
}

#[cfg(target_arch = "aarch64")]
const RX_EMPTY: u32 = 1 << 4;
#[cfg(target_arch = "aarch64")]
const INTERRUPT_MASK: usize = 0x38;
#[cfg(target_arch = "aarch64")]
const RX_TIMEOUT: u32 = 1 << 6;
#[cfg(target_arch = "aarch64")]
const RX_INTERRUPTS: u32 = (1 << 4) | RX_TIMEOUT;

// A level interrupt would keep firing until the console drains the FIFO.
#[cfg(target_arch = "aarch64")]
pub fn mask_receive() {
    const INTERRUPT_CLEAR: usize = 0x44;
    let mask = Uart::read_reg(INTERRUPT_MASK);
    Uart::write_reg(INTERRUPT_MASK, mask & !RX_INTERRUPTS);
    Uart::write_reg(INTERRUPT_CLEAR, RX_TIMEOUT);
}

/// Arm before rechecking RXFE so a byte arriving after the console's last
/// read cannot be missed. Only the console service consumes the FIFO.
#[cfg(target_arch = "aarch64")]
pub fn arm_receive() -> bool {
    let mask = Uart::read_reg(INTERRUPT_MASK);
    if mask & RX_INTERRUPTS != RX_INTERRUPTS {
        Uart::write_reg(INTERRUPT_MASK, mask | RX_INTERRUPTS);
    }
    if Uart::read_reg(READY_OFFSET) & RX_EMPTY == 0 {
        mask_receive();
        return true;
    }
    false
}

// Switching FIFO mode clears the receive buffer. Keep any early input
// intact, and configure the device only once, before the console runs.
#[cfg(target_arch = "aarch64")]
fn enable_receive_fifo() {
    const BUSY: u32 = 1 << 3;
    const LINE_CONTROL: usize = 0x2c;
    const FIFO_ENABLE: u32 = 1 << 4;
    if Uart::read_reg(READY_OFFSET) & (RX_EMPTY | BUSY) == RX_EMPTY {
        let line = Uart::read_reg(LINE_CONTROL);
        Uart::write_reg(LINE_CONTROL, line | FIFO_ENABLE);
    }
}

#[cfg(any(target_arch = "riscv64", target_arch = "x86_64"))]
fn enable_receive_fifo() {
    const LINE_STATUS: usize = 5;
    const RX_READY: u32 = 1;
    const FIFO_CONTROL: usize = 2;
    const FIFO_ENABLE: u32 = 1;
    const TRIGGER_14_BYTES: u32 = 0b11 << 6;
    if Uart::read_reg(LINE_STATUS) & RX_READY == 0 {
        Uart::write_reg(FIFO_CONTROL, FIFO_ENABLE | TRIGGER_14_BYTES);
    }
}

impl Write for Uart {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            if byte == b'\n' {
                Self::put(b'\r');
            }
            Self::put(byte);
        }
        Ok(())
    }
}

pub fn print(args: fmt::Arguments<'_>) {
    let ticket = PRINT_NEXT.fetch_add(1, Ordering::Relaxed);
    while PRINT_SERVING.load(Ordering::Acquire) != ticket {
        core::hint::spin_loop();
    }
    let _ = Uart.write_fmt(args);
    PRINT_SERVING.store(ticket.wrapping_add(1), Ordering::Release);
}

pub fn write_bytes(bytes: &[u8]) {
    let ticket = PRINT_NEXT.fetch_add(1, Ordering::Relaxed);
    while PRINT_SERVING.load(Ordering::Acquire) != ticket {
        core::hint::spin_loop();
    }
    for byte in bytes {
        if *byte == b'\n' {
            Uart::put(b'\r');
        }
        Uart::put(*byte);
    }
    PRINT_SERVING.store(ticket.wrapping_add(1), Ordering::Release);
}

#[cfg(target_arch = "x86_64")]
pub fn emergency_write(bytes: &[u8]) {
    let port = UART_BASE.load(Ordering::Relaxed) as u16;
    for byte in bytes {
        unsafe {
            core::arch::asm!(
                "out dx, al",
                in("dx") port,
                in("al") *byte,
                options(nomem, nostack, preserves_flags)
            )
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub fn get() -> Option<u8> {
    Uart::get()
}

#[macro_export]
macro_rules! kprint { ($($arg:tt)*) => { $crate::uart::print(format_args!($($arg)*)) }; }

#[macro_export]
macro_rules! kprintln {
    () => { $crate::kprint!("\n") };
    ($fmt:expr) => { $crate::kprint!(concat!($fmt, "\n")) };
    ($fmt:expr, $($arg:tt)*) => { $crate::kprint!(concat!($fmt, "\n"), $($arg)*) };
}
