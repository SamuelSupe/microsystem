#![no_std]

#[repr(u16)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Ping = 0,
    Write = 1,
    Read = 2,
    ReadLineChunk = 3,
    PollInterrupt = 4,
}

pub const INLINE_BYTES: usize = 32;

/// Stop at the first line boundary. A command may transfer stdin to another
/// consumer (such as the Mica REPL) before the next byte is read.
pub fn read_line_chunk(
    mut read: impl FnMut() -> Option<u8>,
    bytes: &mut [u8; INLINE_BYTES],
) -> usize {
    let mut count = 0;
    while count < bytes.len() {
        let Some(byte) = read() else { break };
        bytes[count] = byte;
        count += 1;
        if matches!(byte, b'\r' | b'\n') {
            break;
        }
    }
    count
}

pub struct ByteRing<const N: usize> {
    bytes: [u8; N],
    head: usize,
    len: usize,
    dropped: u64,
}

impl<const N: usize> ByteRing<N> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            head: 0,
            len: 0,
            dropped: 0,
        }
    }
    /// Look for Ctrl+C in fresh input without consuming ordinary typeahead.
    /// Stop reading the device when the queue fills, leaving later bytes there.
    pub fn poll_interrupt(&mut self, mut read: impl FnMut() -> Option<u8>) -> bool {
        for _ in 0..INLINE_BYTES.min(N - self.len) {
            let Some(byte) = read() else { break };
            if byte == 3 {
                return true;
            }
            self.push(byte);
        }
        false
    }

    pub fn push(&mut self, byte: u8) -> bool {
        if self.len == N || N == 0 {
            self.dropped += 1;
            return false;
        }
        self.bytes[(self.head + self.len) % N] = byte;
        self.len += 1;
        true
    }
    pub fn pop(&mut self) -> Option<u8> {
        if self.len == 0 || N == 0 {
            return None;
        }
        let byte = self.bytes[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        Some(byte)
    }
    pub const fn len(&self) -> usize {
        self.len
    }
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }
}

impl<const N: usize> Default for ByteRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[test]
fn interrupt_poll_preserves_typeahead_across_a_full_queue_and_line_boundary() {
    let mut device = b"exit\n\x03echo next\n".iter().copied();
    let mut pending = ByteRing::<4>::new();
    assert!(!pending.poll_interrupt(|| device.next()));
    assert!(!pending.poll_interrupt(|| device.next()));
    assert_eq!(pending.pop(), Some(b'e'));
    assert_eq!(pending.pop(), Some(b'x'));
    assert!(pending.poll_interrupt(|| device.next()));

    let mut bytes = [0; INLINE_BYTES];
    let mut read = || pending.pop().or_else(|| device.next());
    let len = read_line_chunk(&mut read, &mut bytes);
    assert_eq!(&bytes[..len], b"it\n");
    let len = read_line_chunk(&mut read, &mut bytes);
    assert_eq!(&bytes[..len], b"echo next\n");
    assert_eq!(read(), None);
}

#[test]
fn line_chunk_preserves_following_consumer_and_partial_input() {
    let mut input = b"mica\rprint(42)\nexit".iter().copied();
    let mut bytes = [0; INLINE_BYTES];
    assert_eq!(read_line_chunk(|| input.next(), &mut bytes), 5);
    assert_eq!(&bytes[..5], b"mica\r");
    assert_eq!(input.next(), Some(b'p'));
    assert_eq!(read_line_chunk(|| input.next(), &mut bytes), 9);
    assert_eq!(&bytes[..9], b"rint(42)\n");
    assert_eq!(read_line_chunk(|| input.next(), &mut bytes), 4);
    assert_eq!(read_line_chunk(|| input.next(), &mut bytes), 0);
}
