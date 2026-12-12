//! Paint a previously validated, private snapshot of one Mica window.
use super::{FontCache, paint::*};
use microsystem_abi::gui::{CommandKind, DrawCommand, Rect, TextStyle};
use microsystem_gui::damage::intersect_rect;

pub fn draw(c: &mut Canvas, content: Rect, mut bytes: &[u8], font: &mut FontCache) {
    let mut clip = content;
    while bytes.len() >= size_of::<DrawCommand>() {
        let command = unsafe { core::ptr::read_unaligned(bytes.as_ptr().cast::<DrawCommand>()) };
        let length = command.header.bytes as usize;
        if length < size_of::<DrawCommand>() || length > bytes.len() {
            return;
        }
        let payload = &bytes[size_of::<DrawCommand>()..length];
        bytes = &bytes[length..];
        let r = Rect {
            x: content.x.saturating_add(command.rect.x),
            y: content.y.saturating_add(command.rect.y),
            ..command.rect
        };
        let kind = command.header.kind;
        if kind == CommandKind::SetClip as u16 {
            clip = intersect_rect(r, content).unwrap_or_default();
            continue;
        }
        let Some(bounds) = intersect_rect(r, clip) else {
            continue;
        };
        let color = command.color;
        c.clipped(bounds, |c| match kind {
            k if k == CommandKind::Clear as u16 => c.fill(r, color),
            k if k == CommandKind::FillRect as u16 => {
                c.round(r, command.argument.min(24) as i32, color);
            }
            k if k == CommandKind::StrokeRect as u16 => {
                c.stroke(r, color, command.argument.clamp(1, 8))
            }
            k if k == CommandKind::Text as u16 => {
                if let Ok(text) = core::str::from_utf8(payload) {
                    let middle = r.y + (r.height.saturating_sub(18) / 2) as i32;
                    let (face, x, y) = match command.argument {
                        v if v == TextStyle::Button as u32 => {
                            let x = r.x + ((r.width as i32 - LABEL.width(text)) / 2).max(0);
                            (LABEL, x, middle)
                        }
                        v if v == TextStyle::Label as u32 => (BODY, r.x, middle),
                        v if v == TextStyle::Field as u32 => {
                            (MONO, r.x, if r.height <= 38 { middle } else { r.y })
                        }
                        _ => (MONO, r.x, r.y),
                    };
                    c.unicode(font, face, x, y, text, color);
                }
            }
            k if k == CommandKind::Icon as u16 => {
                c.round(r, 5, color);
                c.round(inset(r, 3), 3, 0xffffff);
                c.round(inset(r, 5), 2, color);
            }
            _ => {}
        });
    }
}
