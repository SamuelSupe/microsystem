use super::{FontCache, TerminalView, desktop::emblem, paint::*};
use alloc::string::String;
use microsystem_abi::gui::Rect;

const PROMPT: &str = "micro> ";
const INK: u32 = 0xe3eefd;
const MINT: u32 = 0x74ecc9;
const MUTED: u32 = 0xa3b8d9;

pub fn draw(c: &mut Canvas, r: Rect, terminal: &TerminalView, font: &mut FontCache, active: bool) {
    let text = String::from_utf8_lossy(&terminal.bytes[..terminal.length]);
    let left = r.x + 18;
    let right = r.x + r.width as i32 - 14;
    let mut y = r.y + 13;
    let welcome = terminal.welcome && r.height >= 196 && r.width >= 406;
    if welcome {
        emblem(c, left, y + 9, 0x98baff, MINT);
        c.text(NUMBER, left + 35, y + 4, "MicroSystem", INK);
        let arch = if cfg!(target_arch = "aarch64") {
            "AArch64"
        } else if cfg!(target_arch = "riscv64") {
            "RISC-V"
        } else {
            "x86-64"
        };
        let tag = rect(left + 177, y + 7, CAPTION.width(arch) as u32 + 20, 21);
        c.round(tag, 6, 0x273b5b);
        c.text(CAPTION, tag.x + 10, tag.y + 3, arch, 0xbfd7ff);
        c.text(MONO, left, y + 47, "Type 'help' to list commands.", MUTED);
        y += 84;
        if r.width >= 490 {
            let footer = r.y + r.height as i32 - 40;
            c.fill(rect(left, footer, (right - left - 4) as u32, 1), 0x2a3953);
            for (x, keys, label) in [
                (left, "Ctrl C", "Cancel"),
                (left + 129, "Ctrl Shift V", "Paste"),
                (left + 301, "Ctrl Space", "Pinyin"),
            ] {
                let width = CAPTION.width(keys);
                c.round(rect(x, footer + 10, width as u32 + 14, 20), 5, 0x253852);
                c.text(CAPTION, x + 7, footer + 12, keys, 0xc6d8f4);
                c.text(CAPTION, x + width + 22, footer + 12, label, MUTED);
            }
        }
    }
    let visible = ((r.y + r.height as i32 - y - 8) / 19).max(1) as usize;
    let mut rows = 1usize;
    let mut x = left;
    for ch in text.chars() {
        if ch == '\n' {
            rows += 1;
            x = left;
            continue;
        }
        let width = if ch.is_ascii() { 9 } else { 18 };
        if x + width > right {
            rows += 1;
            x = left;
        }
        x += width;
    }
    let mut line = 0;
    let first = rows.saturating_sub(visible);
    for logical in text.split('\n') {
        x = left;
        let prompt = logical.starts_with(PROMPT);
        for (i, ch) in logical.char_indices() {
            let width = if ch.is_ascii() { 9 } else { 18 };
            if x + width > right {
                line += 1;
                x = left;
            }
            if line >= first {
                let top = y + (line - first) as i32 * 19;
                let color = if prompt && i < PROMPT.len() {
                    MINT
                } else if prompt {
                    INK
                } else {
                    0xbcd1ef
                };
                c.character(font, MONO, x, top, ch, color);
            }
            x += width;
        }
        line += 1;
    }
    if active && !terminal.pending {
        c.round(
            rect(x.min(right), y + (line - 1 - first) as i32 * 19 + 2, 2, 16),
            1,
            MINT,
        );
    }
}
