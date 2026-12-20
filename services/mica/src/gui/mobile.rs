use super::{GuiHost, string_argument};
use alloc::vec;
use alloc::vec::Vec;
use microsystem_abi::{Message, filesystem::mobile::MAX_BYTES, gui, gui::mobile, protocol};
use microsystem_mica::{ErrorValue, Value};

const _: () = assert!(MAX_BYTES <= gui::COMMAND_PAYLOAD_BYTES);
const _: () =
    assert!(mobile::APP_DATA_BYTES + mobile::APP_VIEW_BYTES <= gui::COMMAND_PAYLOAD_BYTES);

impl GuiHost {
    // Only one exchange can own the command payload. In particular an app
    // cannot mix the note protocol and the managed package protocol.
    pub(super) fn mobile_call(
        &mut self,
        name: &str,
        arguments: &[Value],
    ) -> Result<Vec<Value>, ErrorValue> {
        match (self.note_sequence, name) {
            (None, "_gui_window") if self.windows.is_empty() => self.create_window(arguments),
            (None, "_gui_mobile_next") if !self.managed => self.next_edit(arguments),
            (Some(sequence), "_gui_mobile_reply") if !self.managed => {
                self.reply_edit(arguments, sequence)
            }
            (None, "_gui_app_next") if self.managed => self.next_app(arguments),
            (Some(sequence), "_gui_app_reply") if self.managed => {
                self.reply_app(arguments, sequence)
            }
            (None, "_gui_close") => self.close(arguments),
            _ => Err(ErrorValue::new("gui", "unexpected mobile GUI operation").operation(name)),
        }
    }

    fn next_exchange(&mut self, arguments: &[Value]) -> Result<Option<gui::Event>, ErrorValue> {
        self.require_window(arguments.first())?;
        loop {
            let event = self.wait_event()?;
            if event.window != self.current.id {
                continue;
            }
            if event.kind == gui::EventKind::CloseRequested as u16 {
                return Ok(None);
            }
            if event.kind == gui::EventKind::MobileEdit as u16 {
                if event.words[2] == 0 {
                    return Err(ErrorValue::new("gui", "missing mobile event sequence"));
                }
                self.note_sequence = Some(event.words[2]);
                return Ok(Some(event));
            }
        }
    }

    fn next_app(&mut self, arguments: &[Value]) -> Result<Vec<Value>, ErrorValue> {
        let Some(event) = self.next_exchange(arguments)? else {
            return Ok(vec![Value::String("close".into()), Value::Nil]);
        };
        let length = event.words[1] as usize;
        if length > mobile::APP_DATA_BYTES || event.words[3..] != [0; 3] {
            return Err(ErrorValue::new("limit", "invalid managed app payload"));
        }
        let action = match event.words[0] {
            mobile::APP_START => "start",
            mobile::APP_IMPORT => "import",
            mobile::APP_EXPORT if length == 0 => "export",
            _ => return Err(ErrorValue::new("gui", "unexpected managed app action")),
        };
        let payload = unsafe {
            core::slice::from_raw_parts(self.command_base.add(gui::COMMAND_HEADER_BYTES), length)
        };
        let text = core::str::from_utf8(payload)
            .map_err(|_| ErrorValue::new("argument", "invalid managed app text"))?;
        Ok(vec![
            Value::String(action.into()),
            Value::String(text.into()),
        ])
    }

    fn reply_app(&mut self, arguments: &[Value], sequence: u32) -> Result<Vec<Value>, ErrorValue> {
        self.require_window(arguments.first())?;
        let (data, view, result) = match arguments {
            [_, Value::String(data), Value::String(view)]
                if data.len() > mobile::APP_DATA_BYTES || view.len() > mobile::APP_VIEW_BYTES =>
            {
                ("", "", mobile::TOO_LONG)
            }
            [_, Value::String(data), Value::String(view)]
                if !data.contains('\0') && !view.contains('\0') =>
            {
                (data.as_str(), view.as_str(), mobile::OK)
            }
            [_, Value::Nil, Value::String(view)]
                if view.len() <= mobile::APP_VIEW_BYTES && !view.contains('\0') =>
            {
                ("", view.as_str(), mobile::INVALID)
            }
            _ => ("", "", mobile::INVALID),
        };
        unsafe {
            let payload = self.command_base.add(gui::COMMAND_HEADER_BYTES);
            core::ptr::copy_nonoverlapping(data.as_ptr(), payload, data.len());
            core::ptr::copy_nonoverlapping(view.as_ptr(), payload.add(data.len()), view.len());
        }
        microsystem_user_rt::fence();
        let mut request = Message::new(protocol::GUI, gui::Operation::MobileNote as u16);
        request.words = [
            self.current.id as u64,
            data.len() as u64,
            view.len() as u64,
            sequence as u64,
            result,
            0,
        ];
        self.call_endpoint("mobile.reply", &request)?;
        self.note_sequence = None;
        Ok(vec![Value::Bool(result == mobile::OK)])
    }

    fn next_edit(&mut self, arguments: &[Value]) -> Result<Vec<Value>, ErrorValue> {
        let text = string_argument(arguments, 1)?;
        let Some(event) = self.next_exchange(arguments)? else {
            return Ok(vec![Value::String("close".into()), Value::Nil]);
        };
        let arg = event.words[1] as usize;
        let (action, value) = match event.words[0] {
            mobile::LOAD | mobile::INSERT if arg > MAX_BYTES => ("too_long", Value::Nil),
            mobile::LOAD | mobile::INSERT => {
                // Popping the event acquires the producer's writes. Copy the
                // payload before handing the command buffer back to windowd.
                let bytes = unsafe {
                    core::slice::from_raw_parts(
                        self.command_base.add(gui::COMMAND_HEADER_BYTES),
                        arg,
                    )
                };
                match core::str::from_utf8(bytes) {
                    Ok(value) => {
                        let op = if event.words[0] == mobile::LOAD {
                            "load"
                        } else {
                            "insert"
                        };
                        (op, Value::String(value.into()))
                    }
                    Err(_) => ("invalid", Value::Nil),
                }
            }
            mobile::SEEK if text.is_char_boundary(arg) => {
                ("seek", Value::Integer(text[..arg].chars().count() as i64))
            }
            mobile::BACKSPACE => ("backspace", Value::Nil),
            mobile::LEFT => ("left", Value::Nil),
            mobile::RIGHT => ("right", Value::Nil),
            _ => ("invalid", Value::Nil),
        };
        let mut result = vec![Value::String(action.into()), value];
        if matches!(event.words[0], mobile::INSERT | mobile::BACKSPACE)
            && event.words[3] != event.words[4]
        {
            for offset in [event.words[3], event.words[4]] {
                let Some(prefix) = text.get(..offset as usize) else {
                    return Err(ErrorValue::new("argument", "invalid selection"));
                };
                result.push(Value::Integer(prefix.chars().count() as i64));
            }
        }
        Ok(result)
    }

    fn reply_edit(&mut self, arguments: &[Value], sequence: u32) -> Result<Vec<Value>, ErrorValue> {
        self.require_window(arguments.first())?;
        let [
            _,
            Value::String(text),
            Value::Integer(cursor),
            Value::Integer(result),
        ] = arguments
        else {
            return Err(ErrorValue::new(
                "type",
                "expected text, caret and edit result",
            ));
        };
        if text.len() > MAX_BYTES || !(0..=mobile::INVALID as i64).contains(result) {
            return Err(ErrorValue::new("limit", "invalid edit reply"));
        }
        // Mica strings use Unicode scalar indices. The IPC contract uses bytes.
        let caret = text
            .char_indices()
            .map(|(index, _)| index)
            .chain(core::iter::once(text.len()))
            .nth(*cursor as usize)
            .ok_or_else(|| ErrorValue::new("argument", "invalid note caret"))?;
        unsafe {
            core::ptr::copy_nonoverlapping(
                text.as_ptr(),
                self.command_base.add(gui::COMMAND_HEADER_BYTES),
                text.len(),
            );
        }
        microsystem_user_rt::fence();
        let mut request = Message::new(protocol::GUI, gui::Operation::MobileNote as u16);
        request.words = [
            self.current.id as u64,
            text.len() as u64,
            caret as u64,
            sequence as u64,
            *result as u64,
            0,
        ];
        self.call_endpoint("gui.mobile_note", &request)?;
        self.note_sequence = None;
        Ok(Vec::new())
    }
}
