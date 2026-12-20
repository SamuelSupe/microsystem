#![no_std]
#![no_main]

extern crate alloc;
mod desktop;
mod display_list;
mod files;
mod monitor;
mod mobile;
mod mobile_store;
mod paint;
mod terminal_view;

use desktop::{DOCK, MENU, Workspace, content};
use microsystem_gui::damage::{DirtyRegions, FULL_SCREEN};

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU64, Ordering};
use microsystem_abi::{
    CapHandle, Message, Rights, Status, boot_cap, filesystem, gui, protocol, script,
};
use microsystem_gui::{Desktop, WindowState, replace_display_list, validate_command_stream};

use microsystem_gui::composition;

const FRAMEBUFFER_VA: u64 = 0x0080_0000;
const FRAMEBUFFER_PAGES: u32 = gui::FRAMEBUFFER_PAGES;
const DISPLAY_LIST_VA: u64 = FRAMEBUFFER_VA + FRAMEBUFFER_PAGES as u64 * 4096;
const DISPLAY_LIST_ARENA_BYTES: usize =
    gui::MAX_DYNAMIC_CLIENTS * gui::MAX_CLIENT_WINDOWS * gui::COMMAND_BYTES;
const DISPLAY_LIST_PAGES: u32 =
    ((DISPLAY_LIST_ARENA_BYTES + gui::COMMAND_BYTES + composition::DICTIONARY_BYTES) / 4096) as u32;
const DISPLAY_LIST_STAGING_VA: u64 = DISPLAY_LIST_VA + DISPLAY_LIST_ARENA_BYTES as u64;
const DYNAMIC_SHARED_VA: u64 = if gui::MOBILE { 0x0100_0000 } else { 0x00e0_0000 };
const _: () = assert!(DISPLAY_LIST_VA + DISPLAY_LIST_PAGES as u64 * 4096 <= DYNAMIC_SHARED_VA);
const _: () = assert!(DYNAMIC_SHARED_VA + gui::MAX_DYNAMIC_CLIENTS as u64 * DYNAMIC_SHARED_STRIDE <= 0x0280_0000);
const DYNAMIC_SHARED_STRIDE: u64 = 0x0002_0000;
const FILESYSTEM_SHARED_VA: u64 = 0x005e_0000;
const TERMINAL_SHARED_VA: u64 = 0x0061_0000;
const UNIFONT_PATH: &[u8] = b"/.system/fonts/unifont-17.0.05.ufb";
const GLYPH_CACHE_SIZE: usize = 128;
const GLYPH_CACHE_WAYS: usize = 2;
const GLYPH_CACHE_SETS: usize = GLYPH_CACHE_SIZE / GLYPH_CACHE_WAYS;
const INLINE_TEXT_BYTES: usize = 40;
const TERMINAL_SHARED_BYTES: usize = 4096;
const TERMINAL_SHARED_MAGIC: u64 = 0x5445_524d_5348_4152;
const CLEAR_REPLY: u16 = 1;
const TERMINAL_BUFFER_BYTES: usize = 4096;
const TERMINAL_LINE_BYTES: usize = 512;
const IDLE_POLL_NS: u64 = 2_000_000;
const INPUT_BATCH_LIMIT: usize = 16;
const PENDING_EVENT_CAPACITY: usize = 16;
const EMPTY_RECT: gui::Rect = gui::Rect {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};
const COMPOSITION_RECT: gui::Rect = paint::rect(40, 580, 944, 95);

struct Clipboard {
    data: [u8; gui::CLIPBOARD_BYTES],
    length: usize,
}

impl Clipboard {
    const fn new() -> Self {
        Self {
            data: [0; gui::CLIPBOARD_BYTES],
            length: 0,
        }
    }

    fn set(&mut self, bytes: &[u8]) -> Status {
        if bytes.len() > self.data.len() || core::str::from_utf8(bytes).is_err() {
            return Status::Invalid;
        }
        self.data.fill(0);
        self.data[..bytes.len()].copy_from_slice(bytes);
        self.length = bytes.len();
        Status::Ok
    }

    fn bytes(&self) -> &[u8] {
        &self.data[..self.length]
    }
}

#[derive(Clone, Copy)]
struct WindowLayer {
    window: u32,
    display_bytes: usize,
    sequence: u64,
}

impl WindowLayer {
    const EMPTY: Self = Self {
        window: 0,
        display_bytes: 0,
        sequence: 0,
    };
}

#[derive(Clone, Copy)]
struct DynamicClient {
    active: bool,
    application: u16,
    token: u64,
    pid: u64,
    layers: [WindowLayer; gui::MAX_CLIENT_WINDOWS],
    commands: CapHandle,
    events: CapHandle,
    notification: CapHandle,
    pending_events: [Option<gui::Event>; PENDING_EVENT_CAPACITY],
    pending_event_count: usize,
}

impl DynamicClient {
    const EMPTY: Self = Self {
        active: false,
        application: 0,
        token: 0,
        pid: 0,
        layers: [WindowLayer::EMPTY; gui::MAX_CLIENT_WINDOWS],
        commands: CapHandle::INVALID,
        events: CapHandle::INVALID,
        notification: CapHandle::INVALID,
        pending_events: [None; PENDING_EVENT_CAPACITY],
        pending_event_count: 0,
    };

    fn layer(&self, requested: u64) -> Result<usize, Status> {
        self.layers
            .iter()
            .position(|layer| {
                layer.window != 0 && (requested == 0 || layer.window as u64 == requested)
            })
            .ok_or(Status::NotFound)
    }
}

static DESKTOP_LAUNCH_DEADLINES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

#[derive(Clone, Copy)]
struct CachedGlyph {
    codepoint: u32,
    width: u8,
    bitmap: [u8; 32],
    valid: bool,
}

impl CachedGlyph {
    const EMPTY: Self = Self {
        codepoint: 0,
        width: 0,
        bitmap: [0; 32],
        valid: false,
    };
}

struct FontCache {
    available: bool,
    next_way: [u8; GLYPH_CACHE_SETS],
    entries: [CachedGlyph; GLYPH_CACHE_SIZE],
}

impl FontCache {
    fn empty() -> Self {
        Self {
            available: false,
            next_way: [0; GLYPH_CACHE_SETS],
            entries: [CachedGlyph::EMPTY; GLYPH_CACHE_SIZE],
        }
    }

    fn load() -> Self {
        let mut cache = Self::empty();
        let mut header = [0u8; 16];
        let deadline = microsystem_user_rt::clock_now()
            .unwrap_or(0)
            .saturating_add(if gui::MOBILE { 1_000_000_000 } else { 120_000_000_000 });
        let loaded = loop {
            if read_font_range(0, &mut header).is_ok() {
                break true;
            }
            if microsystem_user_rt::clock_now().unwrap_or(deadline) >= deadline {
                break false;
            }
            let _ = microsystem_user_rt::yield_now();
        };
        cache.available = loaded
            && &header[..4] == b"UFB1"
            && u32::from_le_bytes(header[12..16].try_into().unwrap_or([0; 4])) == 36;
        let marker = if cache.available {
            b"[gui] unifont runtime loaded=true cache=128 fallback=ascii\n".as_slice()
        } else {
            b"[gui] unifont runtime loaded=false cache=128 fallback=ascii\n".as_slice()
        };
        let _ = microsystem_user_rt::debug_write(marker);
        cache
    }

    fn glyph(&mut self, codepoint: u32) -> Option<CachedGlyph> {
        if !self.available || codepoint > u16::MAX as u32 {
            return None;
        }
        let set = codepoint as usize & (GLYPH_CACHE_SETS - 1);
        let first = set * GLYPH_CACHE_WAYS;
        if let Some(glyph) = self.entries[first..first + GLYPH_CACHE_WAYS]
            .iter()
            .find(|glyph| glyph.valid && glyph.codepoint == codepoint)
        {
            return Some(*glyph);
        }
        let mut encoded_offset = [0u8; 4];
        read_font_range(16 + codepoint as u64 * 4, &mut encoded_offset).ok()?;
        let offset = u32::from_le_bytes(encoded_offset) as u64;
        if offset == 0 {
            return None;
        }
        let mut record = [0u8; 36];
        read_font_range(offset, &mut record).ok()?;
        if !matches!((record[0], record[1]), (8 | 16, 16)) {
            return None;
        }
        let mut bitmap = [0u8; 32];
        bitmap.copy_from_slice(&record[4..]);
        let glyph = CachedGlyph {
            codepoint,
            width: record[0],
            bitmap,
            valid: true,
        };
        let way = self.next_way[set] as usize;
        self.entries[first + way] = glyph;
        self.next_way[set] = ((way + 1) % GLYPH_CACHE_WAYS) as u8;
        Some(glyph)
    }
}

fn read_font_range(offset: u64, output: &mut [u8]) -> Result<(), Status> {
    if read_file_range(UNIFONT_PATH, offset, output)? < output.len() {
        return Err(Status::Io);
    }
    Ok(())
}

fn read_file_range(path: &[u8], offset: u64, output: &mut [u8]) -> Result<usize, Status> {
    unsafe {
        core::ptr::copy_nonoverlapping(path.as_ptr(), FILESYSTEM_SHARED_VA as *mut u8, path.len());
        microsystem_user_rt::fence();
    }
    let mut request = Message::new(
        protocol::FILESYSTEM,
        filesystem::Operation::ReadRange as u16,
    );
    request.words[0] = path.len() as u64;
    request.words[2] = offset;
    request.caps[0] = boot_cap::WINDOWD_FILESYSTEM_FRAME;
    let mut reply = Message::new(protocol::FILESYSTEM, 0);
    let deadline = microsystem_user_rt::clock_now()?.saturating_add(5_000_000_000);
    microsystem_user_rt::ipc_call(
        boot_cap::GUI_FILESYSTEM_ENDPOINT,
        &request,
        &mut reply,
        deadline,
    )?;
    if reply.words[5] as i64 != Status::Ok as i64 || reply.words[0] > 4096 {
        return Err(Status::Io);
    }
    let length = (reply.words[0] as usize).min(output.len());
    unsafe {
        microsystem_user_rt::fence();
        core::ptr::copy_nonoverlapping(
            FILESYSTEM_SHARED_VA as *const u8,
            output.as_mut_ptr(),
            length,
        );
    }
    Ok(length)
}

fn load_dictionary() -> &'static str {
    let bytes = unsafe {
        core::slice::from_raw_parts_mut(
            (DISPLAY_LIST_STAGING_VA as usize + gui::COMMAND_BYTES) as *mut u8,
            composition::DICTIONARY_BYTES,
        )
    };
    let mut length = 0;
    while length < bytes.len() {
        let end = (length + 4096).min(bytes.len());
        let Ok(count) = read_file_range(
            b"/.system/input/pinyin.tsv",
            length as u64,
            &mut bytes[length..end],
        ) else {
            return composition::DEFAULT_DICTIONARY;
        };
        length += count;
        if count < 4096 {
            return core::str::from_utf8(&bytes[..length])
                .unwrap_or(composition::DEFAULT_DICTIONARY);
        }
    }
    composition::DEFAULT_DICTIONARY
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let _ = microsystem_user_rt::debug_write(b"[user] windowd service ELF entered EL0\n");
    let rights = Rights(Rights::READ.0 | Rights::WRITE.0 | Rights::MAP.0 | Rights::MANAGE.0);
    let region = microsystem_user_rt::frame_region_create(
        boot_cap::GUI_MEMORY_POOL,
        FRAMEBUFFER_PAGES,
        rights,
    )
    .unwrap_or_else(|_| microsystem_user_rt::exit(2));
    microsystem_user_rt::frame_map(
        region,
        FRAMEBUFFER_VA,
        Rights(Rights::READ.0 | Rights::WRITE.0),
    )
    .unwrap_or_else(|_| microsystem_user_rt::exit(3));

    let display_region = microsystem_user_rt::frame_region_create(
        boot_cap::GUI_MEMORY_POOL,
        DISPLAY_LIST_PAGES,
        rights,
    )
    .unwrap_or_else(|_| microsystem_user_rt::exit(8));
    microsystem_user_rt::frame_map(
        display_region,
        DISPLAY_LIST_VA,
        Rights(Rights::READ.0 | Rights::WRITE.0),
    )
    .unwrap_or_else(|_| microsystem_user_rt::exit(9));

    let framebuffer = unsafe {
        core::slice::from_raw_parts_mut(
            FRAMEBUFFER_VA as *mut u32,
            (gui::WIDTH * gui::HEIGHT) as usize,
        )
    };
    let display_lists = unsafe {
        core::slice::from_raw_parts_mut(DISPLAY_LIST_VA as *mut u8, DISPLAY_LIST_ARENA_BYTES)
    };
    let display_staging = unsafe {
        core::slice::from_raw_parts_mut(DISPLAY_LIST_STAGING_VA as *mut u8, gui::COMMAND_BYTES)
    };
    if gui::MOBILE {
        mobile::run(region, framebuffer, display_lists, display_staging);
    }
    let mut desktop = Desktop::new();
    let mut dynamic_clients = [DynamicClient::EMPTY; gui::MAX_DYNAMIC_CLIENTS];
    let mut terminal = TerminalView::new();
    let mut clipboard = Clipboard::new();
    let mut font = FontCache::load();
    let mut composition = composition::Composition::new(load_dictionary());
    let clients = [
        (boot_cap::GUI_TERMINAL_ENDPOINT, 1u8, b"Terminal".as_slice()),
        (boot_cap::GUI_FILES_ENDPOINT, 2u8, b"Files".as_slice()),
        (boot_cap::GUI_MONITOR_ENDPOINT, 3u8, b"Monitor".as_slice()),
    ];
    for (endpoint, client, title) in clients {
        let mut request = Message::new(protocol::GUI, 0);
        if microsystem_user_rt::ipc_recv(endpoint, &mut request, 0).is_err()
            || request.protocol != protocol::GUI
            || request.opcode != gui::Operation::CreateWindow as u16
        {
            microsystem_user_rt::exit(4);
        }
        let rect = gui::Rect {
            x: request.words[0] as i32,
            y: request.words[1] as i32,
            width: request.words[2] as u32,
            height: request.words[3] as u32,
        };
        let id = desktop
            .create_window(client, rect, title)
            .unwrap_or_else(|_| microsystem_user_rt::exit(5));
        let mut reply = Message::new(protocol::GUI, gui::Operation::CreateWindow as u16);
        reply.words[0] = id as u64;
        reply.words[1] = gui::WIDTH as u64;
        reply.words[2] = gui::HEIGHT as u64;
        if microsystem_user_rt::ipc_reply(endpoint, &reply).is_err() {
            microsystem_user_rt::exit(6);
        }
    }
    if let Some(window) = desktop.window_for_client(1) {
        let _ = desktop.focus(window.id);
    }
    let mut pointer = (618, 421);
    let mut workspace = Workspace::new();
    let mut dirty = DirtyRegions::new();
    workspace.update(&desktop, &mut dirty);
    workspace.render(
        &desktop,
        &terminal,
        &dynamic_clients,
        display_lists,
        &mut font,
        framebuffer,
        FULL_SCREEN,
        pointer,
        &composition,
    );
    dirty.clear();
    if microsystem_user_rt::gui_present(region).is_err() {
        microsystem_user_rt::exit(7);
    }
    let _ = microsystem_user_rt::debug_write(
        b"[gui] windowd ready resolution=1024x768 format=XRGB8888 clients=3 renderer=commands\n",
    );
    let _ = microsystem_user_rt::debug_write(
        b"[gui] renderer damage-merge=true local-window-damage=true command-cull=true glyph-cache=2way input-batch=16\n",
    );
    let _ = microsystem_user_rt::debug_write(
        b"[gui] desktop windows=3 move=true resize=true minimize=true maximize=true alt-tab=true\n",
    );
    let _ = microsystem_user_rt::debug_write(
        b"[gui] desktop launcher icons=5 fixed-registry=true click-to-open=true\n",
    );
    let _ = microsystem_user_rt::service_online();
    let mut dragging: Option<(u32, i32, i32)> = None;
    let mut resizing: Option<(u32, (i32, i32), gui::Rect)> = None;
    let mut alt = false;
    let mut control = false;
    let mut shift = false;
    let mut unicode = UnicodeInput::new();
    let mut pending_composition: Option<([u8; 64], usize, u32)> = None;
    let mut input_reported = false;
    let mut next_frame = microsystem_user_rt::clock_now().unwrap_or(0);
    loop {
        let mut active = false;
        for (endpoint, client, title) in clients {
            if service_fixed_client(endpoint, client, title, &mut desktop, &mut terminal)
                .unwrap_or_else(|_| microsystem_user_rt::exit(12))
            {
                dirty.mark_full();
            }
        }
        if terminal.poll() {
            if let Some(window) = desktop.window_for_client(1) {
                dirty.push(window_paint_bounds(window.rect));
            }
        }
        match service_dynamic_config(&mut dynamic_clients, &mut desktop) {
            Ok(true) => {
                dirty.mark_full();
            }
            Ok(false) => {}
            Err(_) => microsystem_user_rt::exit(10),
        }
        for index in 0..dynamic_clients.len() {
            active |= service_dynamic_client(
                index,
                &mut dynamic_clients,
                &mut desktop,
                display_lists,
                display_staging,
                &mut clipboard,
                &mut dirty,
                None,
            )
            .unwrap_or_else(|_| microsystem_user_rt::exit(11));
        }
        if let Some((text, length, window)) = pending_composition {
            let result = dynamic_index_for_window(&desktop, Some(window))
                .ok_or(Status::NotFound)
                .and_then(|index| {
                    push_text_batch(
                        index,
                        &mut dynamic_clients,
                        window,
                        core::str::from_utf8(&text[..length]).unwrap_or(""),
                    )
                });
            if result != Err(Status::Busy) {
                pending_composition = None;
            }
        }
        let batch_pointer = pointer;
        let batch_hover = workspace.hover(&desktop, pointer);
        for _ in 0..INPUT_BATCH_LIMIT {
            let input_blocked = dynamic_clients
                .iter()
                .any(|client| client.pending_event_count != 0)
                || pending_composition.is_some();
            if input_blocked {
                break;
            }
            let mut event = gui::InputEvent::default();
            if microsystem_user_rt::gui_input(&mut event).is_err() {
                break;
            }
            active = true;
            let mut changed = false;
            let mut terminal_changed = false;
            let desktop_before =
                (event.event_type != 3 || dragging.is_some() || resizing.is_some())
                    .then(|| capture_desktop_visual(&desktop));
            let previous_focus = desktop.focused();
            let previous_pointer = pointer;
            let mut composition_changed = composition.focus(previous_focus.unwrap_or(0));
            if event.event_type == 1 && event.code < 0x100 {
                match event.code {
                    29 | 97 => control = event.value != 0,
                    42 | 54 => shift = event.value != 0,
                    56 | 100 => alt = event.value != 0,
                    _ => {}
                }
                match composition.key(
                    event.code,
                    event.value == 1,
                    control,
                    shift,
                    alt,
                    keycode_to_ascii(event.code, false),
                ) {
                    composition::Input::Pass => {}
                    input => {
                        if event.code == 57 && control {
                            unicode.reset();
                        }
                        if let composition::Input::Commit { text, length } = input {
                            let value = core::str::from_utf8(&text[..length]).unwrap_or("");
                            if terminal_focused(&desktop) {
                                terminal_changed = terminal.push_text(value);
                            } else if let Some(index) =
                                dynamic_index_for_window(&desktop, previous_focus)
                            {
                                if push_text_batch(
                                    index,
                                    &mut dynamic_clients,
                                    previous_focus.unwrap_or(0),
                                    value,
                                ) == Err(Status::Busy)
                                {
                                    pending_composition =
                                        Some((text, length, previous_focus.unwrap_or(0)));
                                }
                            }
                            let _ = microsystem_user_rt::debug_write(
                                b"[gui] composition committed=true\n",
                            );
                        }
                        if terminal_changed && let Some(window) = desktop.window_for_client(1) {
                            dirty.push(window_paint_bounds(window.rect));
                        }
                        dirty.push(COMPOSITION_RECT);
                        dirty.push(MENU);
                        continue;
                    }
                }
            }
            match (event.event_type, event.code) {
                (1, 56 | 100) => alt = event.value != 0,
                (1, 29 | 97) => control = event.value != 0,
                (1, 42 | 54) => shift = event.value != 0,
                (1, 15) if alt && event.value == 1 => {
                    changed = desktop.alt_tab().is_some();
                }
                (1, 62) if alt && event.value == 1 => {
                    if let Some(id) = desktop.focused() {
                        changed = request_close(id, &desktop, &mut dynamic_clients);
                        if !changed {
                            changed = desktop.action(id, gui::WindowAction::Close).is_ok();
                        }
                    }
                }
                (1, 67) if alt && event.value == 1 => {
                    if let Some(id) = desktop.focused() {
                        changed = desktop.action(id, gui::WindowAction::Minimize).is_ok();
                        if changed {
                            push_configure(id, &desktop, &mut dynamic_clients);
                        }
                    }
                }
                (1, 68) if alt && event.value == 1 => {
                    if let Some(id) = desktop.focused() {
                        let action = if desktop
                            .window(id)
                            .is_some_and(|window| window.state == WindowState::Maximized)
                        {
                            gui::WindowAction::Restore
                        } else {
                            gui::WindowAction::Maximize
                        };
                        changed = desktop.action(id, action).is_ok();
                        if changed {
                            push_configure(id, &desktop, &mut dynamic_clients);
                            push_expose(id, &desktop, &mut dynamic_clients);
                        }
                    }
                }
                (1, 0x110) if event.value == 1 => {
                    if pointer.1 < gui::MENU_HEIGHT as i32 {
                        if let Some((id, _)) = desktop::task_at(&desktop, pointer) {
                            let _ = desktop.activate(id);
                            push_configure(id, &desktop, &mut dynamic_clients);
                            push_expose(id, &desktop, &mut dynamic_clients);
                            changed = true;
                        }
                    } else if let Some(id) = desktop.hit_test(pointer.0, pointer.1) {
                        let _ = desktop.focus(id);
                        if let Some(window) = desktop.window(id).copied() {
                            if pointer.1 < window.rect.y + microsystem_gui::TITLE_BAR_HEIGHT {
                                if let Some(mut action) = window_control_at(window.rect, pointer.0)
                                {
                                    if action == gui::WindowAction::Maximize
                                        && window.state == WindowState::Maximized
                                    {
                                        action = gui::WindowAction::Restore;
                                    }
                                    if action == gui::WindowAction::Close {
                                        if !request_close(id, &desktop, &mut dynamic_clients) {
                                            let _ = desktop.action(id, action);
                                        }
                                    } else {
                                        let _ = desktop.action(id, action);
                                        push_configure(id, &desktop, &mut dynamic_clients);
                                        if action != gui::WindowAction::Minimize {
                                            push_expose(id, &desktop, &mut dynamic_clients);
                                        }
                                    }
                                } else {
                                    if window.state == WindowState::Normal {
                                        dragging = Some((
                                            id,
                                            pointer.0 - window.rect.x,
                                            pointer.1 - window.rect.y,
                                        ));
                                    }
                                }
                            } else if window.state == WindowState::Normal
                                && pointer.0 >= window.rect.x + window.rect.width as i32 - 14
                                && pointer.1 >= window.rect.y + window.rect.height as i32 - 14
                            {
                                resizing = Some((id, pointer, window.rect));
                            } else if window.client == 2
                                && workspace.files.click(content(window.rect), pointer)
                            {
                                dirty.push(content(window.rect));
                            }
                        }
                        changed = true;
                    } else if let Some(application) =
                        microsystem_gui::desktop_icon_at(pointer.0, pointer.1)
                    {
                        if application == gui::Application::Files {
                            workspace.files.refresh();
                            if let Some(w) = desktop.window_for_client(2) {
                                dirty.push(content(w.rect));
                            }
                        }
                        changed =
                            activate_application(application, &mut desktop, &mut dynamic_clients);
                    }
                }
                (1, 0x110) if event.value == 0 => {
                    dragging = None;
                    resizing = None;
                }
                (2, 8) => {
                    if let Some(w) = desktop
                        .hit_test(pointer.0, pointer.1)
                        .and_then(|id| desktop.window(id))
                        && w.client == 2
                        && workspace
                            .files
                            .scroll(content(w.rect), event.value.saturating_neg())
                    {
                        dirty.push(content(w.rect));
                        changed = true;
                    }
                }
                (1, code)
                    if event.value == 1
                        && !alt
                        && !control
                        && desktop
                            .focused()
                            .and_then(|id| desktop.window(id))
                            .is_some_and(|w| w.client == 2) =>
                {
                    if let Some(w) = desktop.window_for_client(2) {
                        changed = workspace.files.key(content(w.rect), code);
                        if changed {
                            dirty.push(content(w.rect));
                        }
                    }
                }
                (1, 14) if event.value == 1 && terminal_focused(&desktop) => {
                    changed = terminal.backspace();
                    terminal_changed = changed;
                }
                (1, 28) if event.value == 1 && terminal_focused(&desktop) => {
                    terminal.submit();
                    changed = true;
                    terminal_changed = true;
                }
                (1, 46) if event.value == 1 && control && shift && terminal_focused(&desktop) => {
                    let _ = clipboard.set(&terminal.line[..terminal.line_length]);
                }
                (1, 47) if event.value == 1 && control && shift && terminal_focused(&desktop) => {
                    if let Ok(text) = core::str::from_utf8(clipboard.bytes()) {
                        changed = terminal.push_text(text);
                        terminal_changed = changed;
                    }
                }
                (1, 46) if event.value == 1 && control && terminal_focused(&desktop) => {
                    changed = terminal.cancel();
                    terminal_changed = changed;
                }
                (1, code) if event.value == 1 && !alt && !control && terminal_focused(&desktop) => {
                    if let Some(byte) = keycode_to_ascii(code, shift) {
                        changed = terminal.push(byte);
                        terminal_changed = changed;
                    }
                }
                (3, axis @ (0 | 1)) => {
                    let value = event.value.clamp(0, 32767) as i64;
                    if axis == 0 {
                        pointer.0 = (value * (gui::WIDTH - 1) as i64 / 32767) as i32;
                    } else {
                        pointer.1 = (value * (gui::HEIGHT - 1) as i64 / 32767) as i32;
                    }
                    changed = pointer != previous_pointer;
                    if changed {
                        if let Some((id, dx, dy)) = dragging {
                            let _ = desktop.move_window(id, pointer.0 - dx, pointer.1 - dy);
                        }
                        if let Some((id, start, original)) = resizing {
                            let _ = desktop.drag_resize(id, original, start, pointer);
                        }
                    }
                }
                _ => {}
            }
            composition_changed |= composition.focus(desktop.focused().unwrap_or(0));
            if composition_changed {
                dirty.push(COMPOSITION_RECT);
            }
            route_dynamic_input(
                event,
                pointer,
                control,
                shift,
                alt,
                &mut unicode,
                previous_focus,
                &desktop,
                &mut dynamic_clients,
            );
            if changed {
                if let Some(id) = dragging
                    .map(|value| value.0)
                    .or_else(|| resizing.map(|value| value.0))
                {
                    push_configure(id, &desktop, &mut dynamic_clients);
                }
            }
            if changed {
                if let Some(before) = desktop_before {
                    let after = capture_desktop_visual(&desktop);
                    mark_desktop_visual_changes(&before, &after, &mut dirty);
                }
                if terminal_changed && let Some(w) = desktop.window_for_client(1) {
                    dirty.push(content(w.rect));
                }
                if !input_reported {
                    let _ = microsystem_user_rt::debug_write(
                        b"[gui] keyboard+tablet input routed focus=true drag=true alt-tab=true\n",
                    );
                    input_reported = true;
                }
            }
        }
        // X and Y arrive separately. No intermediate pointer in the batch
        // has reached the scanout, so it cannot leave pixels to erase.
        if pointer != batch_pointer {
            let hover = workspace.hover(&desktop, pointer);
            if batch_hover != hover {
                for area in [batch_hover, hover].into_iter().flatten() {
                    dirty.push(area);
                }
            }
            dirty.push(pointer_damage(batch_pointer));
            dirty.push(pointer_damage(pointer));
        }
        workspace.update(&desktop, &mut dirty);
        let now = microsystem_user_rt::clock_now().unwrap_or(next_frame);
        if !dirty.is_empty() && now >= next_frame {
            let mut submitted = true;
            for &present in dirty.for_present() {
                workspace.render(
                    &desktop,
                    &terminal,
                    &dynamic_clients,
                    display_lists,
                    &mut font,
                    framebuffer,
                    present,
                    pointer,
                    &composition,
                );
                if microsystem_user_rt::gui_present_rect(region, present).is_err() {
                    submitted = false;
                    break;
                }
            }
            if submitted {
                dirty.clear();
            }
            next_frame = now.saturating_add(if submitted { 16_666_667 } else { 100_000_000 });
        }
        if active {
            let _ = microsystem_user_rt::yield_now();
        } else {
            let _ = microsystem_user_rt::ipc_wait_until(now.saturating_add(IDLE_POLL_NS));
        }
    }
}

fn pointer_damage(pointer: (i32, i32)) -> gui::Rect {
    gui::Rect {
        x: pointer.0,
        y: pointer.1,
        width: 14,
        height: 20,
    }
}

#[derive(Clone, Copy)]
struct WindowVisual {
    id: u32,
    rect: gui::Rect,
    state: WindowState,
    z: u8,
}

impl WindowVisual {
    const EMPTY: Self = Self {
        id: 0,
        rect: EMPTY_RECT,
        state: WindowState::Closed,
        z: 0,
    };
}

struct DesktopVisual {
    windows: [WindowVisual; microsystem_gui::MAX_WINDOWS],
    count: usize,
    focused: Option<u32>,
}

fn capture_desktop_visual(desktop: &Desktop) -> DesktopVisual {
    let mut visual = DesktopVisual {
        windows: [WindowVisual::EMPTY; microsystem_gui::MAX_WINDOWS],
        count: 0,
        focused: desktop.focused(),
    };
    for (z, window) in desktop.z_order().enumerate() {
        visual.windows[visual.count] = WindowVisual {
            id: window.id,
            rect: window.rect,
            state: window.state,
            z: z as u8,
        };
        visual.count += 1;
    }
    visual
}

fn window_paint_bounds(rect: gui::Rect) -> gui::Rect {
    gui::Rect {
        x: rect.x - 14,
        y: rect.y - 12,
        width: rect.width + 28,
        height: rect.height + 29,
    }
}

fn mark_desktop_visual_changes(
    before: &DesktopVisual,
    after: &DesktopVisual,
    dirty: &mut DirtyRegions,
) -> bool {
    let mut changed = false;
    for window in before.windows[..before.count].iter() {
        let next = after.windows[..after.count]
            .iter()
            .find(|candidate| candidate.id == window.id);
        if next.is_none_or(|next| {
            next.rect != window.rect || next.state != window.state || next.z != window.z
        }) || before.focused != after.focused && before.focused == Some(window.id)
        {
            dirty.push(window_paint_bounds(window.rect));
            changed = true;
        }
    }
    for window in after.windows[..after.count].iter() {
        let previous = before.windows[..before.count]
            .iter()
            .find(|candidate| candidate.id == window.id);
        if previous.is_none_or(|previous| {
            previous.rect != window.rect || previous.state != window.state || previous.z != window.z
        }) || before.focused != after.focused && after.focused == Some(window.id)
        {
            dirty.push(window_paint_bounds(window.rect));
            changed = true;
        }
    }
    if before.focused != after.focused
        || before.count != after.count
        || before.windows[..before.count].iter().any(|old| {
            after.windows[..after.count]
                .iter()
                .any(|new| old.id == new.id && old.state != new.state)
        })
    {
        dirty.push(MENU);
        dirty.push(DOCK);
        changed = true;
    }
    changed
}

fn service_dynamic_config(
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    desktop: &mut Desktop,
) -> Result<bool, Status> {
    let Some(request) = poll_endpoint(boot_cap::GUI_CONFIG_ENDPOINT)? else {
        return Ok(false);
    };
    let mut reply = Message::new(protocol::GUI, request.opcode);
    let mut changed = false;
    let status = match request.opcode {
        value if value == gui::Operation::RegisterClient as u16 => {
            let _ = microsystem_user_rt::debug_write_u64(
                b"[gui] mica registration received endpoint=",
                request.words[0],
                b"\n",
            );
            let index = request.words[0] as usize;
            if request.protocol != protocol::GUI
                || index >= clients.len()
                || clients[index].active
                || request.words[1] == 0
                || request.words[2] == 0
                || (request.words[3] != 0 && gui::Application::from_u64(request.words[3]).is_none())
                || request.caps[..3].contains(&CapHandle::INVALID)
            {
                delete_message_caps(&request);
                Status::Invalid
            } else {
                let command_va = dynamic_command_va(index);
                let event_va = dynamic_event_va(index);
                let commands = request.caps[0];
                let events = request.caps[1];
                let notification = request.caps[2];
                match microsystem_user_rt::frame_map(
                    commands,
                    command_va,
                    Rights(Rights::READ.0 | Rights::WRITE.0),
                ) {
                    Err(status) => {
                        let _ = microsystem_user_rt::debug_write_u64(
                            b"[gui] mica command map failed status=",
                            (status as i64).unsigned_abs(),
                            b"\n",
                        );
                        delete_message_caps(&request);
                        status
                    }
                    Ok(()) => match microsystem_user_rt::frame_map(
                        events,
                        event_va,
                        Rights(Rights::READ.0 | Rights::WRITE.0),
                    ) {
                        Err(status) => {
                            let _ = microsystem_user_rt::debug_write_u64(
                                b"[gui] mica event map failed status=",
                                (status as i64).unsigned_abs(),
                                b"\n",
                            );
                            let _ = microsystem_user_rt::frame_unmap(commands, command_va);
                            delete_message_caps(&request);
                            status
                        }
                        Ok(()) => {
                            clear_desktop_launch_pending(request.words[3]);
                            clients[index] = DynamicClient {
                                active: true,
                                application: request.words[3] as u16,
                                token: request.words[2],
                                pid: request.words[1],
                                commands,
                                events,
                                notification,
                                ..DynamicClient::EMPTY
                            };
                            let _ = microsystem_user_rt::debug_write(
                                b"[gui] mica client registered command=65536 event=4096 endpoint-isolated=true\n",
                            );
                            Status::Ok
                        }
                    },
                }
            }
        }
        value if value == gui::Operation::UnregisterClient as u16 => {
            let index = request.words[0] as usize;
            if index >= clients.len()
                || !clients[index].active
                || clients[index].token != request.words[2]
            {
                Status::NotFound
            } else {
                release_dynamic_client(index, clients, desktop);
                changed = true;
                Status::Ok
            }
        }
        _ => {
            delete_message_caps(&request);
            Status::Invalid
        }
    };
    reply.words[5] = status as i64 as u64;
    microsystem_user_rt::ipc_reply(boot_cap::GUI_CONFIG_ENDPOINT, &reply)?;
    Ok(changed)
}

fn service_dynamic_client(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    desktop: &mut Desktop,
    display_lists: &mut [u8],
    display_staging: &mut [u8],
    clipboard: &mut Clipboard,
    dirty: &mut DirtyRegions,
    mobile_shell: Option<&mut mobile::Shell>,
) -> Result<bool, Status> {
    if !clients[index].active {
        return Ok(false);
    }
    if clients[index].pid == 0 || clients[index].token == 0 {
        return Err(Status::Fault);
    }
    retry_pending_event(index, clients)?;
    let endpoint = boot_cap::gui_dynamic_endpoint(index);
    let Some(request) = poll_endpoint(endpoint)? else {
        return Ok(false);
    };
    let mut reply = Message::new(protocol::GUI, request.opcode);
    let before = (request.opcode == gui::Operation::CreateWindow as u16
        || request.opcode == gui::Operation::WindowAction as u16)
        .then(|| capture_desktop_visual(desktop));
    let status = if request.protocol != protocol::GUI {
        Status::Invalid
    } else if gui::MOBILE && (microsystem_user_rt::ipc_peer() != Ok(clients[index].pid)
        || !matches!(gui::Application::from_u64(clients[index].application as u64),
            Some(gui::Application::Editor | gui::Application::Reader | gui::Application::Capture | gui::Application::Review))
        || !matches!(request.opcode, value if value == gui::Operation::MobileNote as u16
            || value == gui::Operation::CreateWindow as u16
            || value == gui::Operation::WindowAction as u16 && request.words[0] == gui::WindowAction::Close as u64)) {
        Status::AccessDenied
    } else {
        match request.opcode {
            value if value == gui::Operation::MobileNote as u16 => {
                mobile_shell.map_or(Status::NotSupported, |s| s.receive(index, &clients[index], &request))
            }
            value if value == gui::Operation::CreateWindow as u16 => {
                if (gui::MOBILE && clients[index].layers[0].window != 0)
                    || clients[index].layers.iter().all(|layer| layer.window != 0) {
                    Status::Busy
                } else {
                    let header = dynamic_present_header(index);
                    let title_bytes = header.title_bytes as usize;
                    if header.magic != gui::PRESENT_MAGIC
                        || header.version != gui::VERSION
                        || title_bytes > header.title.len()
                        || core::str::from_utf8(&header.title[..title_bytes]).is_err()
                    {
                        Status::Invalid
                    } else {
                        let rect = gui::Rect {
                            x: request.words[0] as i32,
                            y: request.words[1] as i32,
                            width: request.words[2] as u32,
                            height: request.words[3] as u32,
                        };
                        let previous_focus = desktop.focused();
                        match desktop.create_window(
                            4 + index as u8,
                            rect,
                            &header.title[..title_bytes],
                        ) {
                            Ok(window) => {
                                let slot = clients[index]
                                    .layers
                                    .iter()
                                    .position(|layer| layer.window == 0)
                                    .unwrap();
                                clients[index].layers[slot] = WindowLayer {
                                    window,
                                    ..WindowLayer::EMPTY
                                };
                                clear_close_request(index);
                                reply.words[0] = window as u64;
                                reply.words[1] = gui::LOGICAL_WIDTH as u64;
                                reply.words[2] = gui::LOGICAL_HEIGHT as u64;
                                push_configure(window, desktop, clients);
                                push_focus_change(previous_focus, desktop, clients);
                                push_expose(window, desktop, clients);
                                Status::Ok
                            }
                            Err(status) => status,
                        }
                    }
                }
            }
            value if value == gui::Operation::Present as u16 => {
                match snapshot_display_list(
                    index,
                    request.words[0],
                    clients,
                    desktop,
                    display_lists,
                    display_staging,
                    dirty,
                ) {
                    Ok(()) => Status::Ok,
                    Err(status) => status,
                }
            }
            value if value == gui::Operation::SetTitle as u16 => {
                let header = dynamic_present_header(index);
                let title_bytes = header.title_bytes as usize;
                if title_bytes > header.title.len() {
                    Status::Invalid
                } else {
                    match clients[index].layer(request.words[0]).and_then(|slot| {
                        let id = clients[index].layers[slot].window;
                        let window = desktop.window(id).ok_or(Status::NotFound)?;
                        let title = &header.title[..title_bytes];
                        if window.title[..window.title_len as usize] != *title {
                            let bar = gui::Rect {
                                height: gui::TITLE_HEIGHT,
                                ..window.rect
                            };
                            desktop.set_title(id, title)?;
                            dirty.push(bar);
                            dirty.push(MENU);
                        }
                        Ok(())
                    }) {
                        Ok(()) => Status::Ok,
                        Err(status) => status,
                    }
                }
            }
            value if value == gui::Operation::QueryGeometry as u16 => {
                match clients[index]
                    .layer(request.words[0])
                    .ok()
                    .and_then(|slot| desktop.window(clients[index].layers[slot].window))
                {
                    Some(window) => {
                        reply.words[0] = window.rect.x as u64;
                        reply.words[1] = window.rect.y as u64;
                        reply.words[2] = window.rect.width as u64;
                        reply.words[3] = window.rect.height as u64;
                        Status::Ok
                    }
                    None => Status::NotFound,
                }
            }
            value if value == gui::Operation::WindowAction as u16 => {
                let previous_focus = desktop.focused();
                let slot = clients[index].layer(request.words[1]).ok();
                let window = slot
                    .map(|slot| clients[index].layers[slot].window)
                    .unwrap_or(0);
                let action = match request.words[0] as u16 {
                    1 => Some(gui::WindowAction::Minimize),
                    2 => Some(gui::WindowAction::Maximize),
                    3 => Some(gui::WindowAction::Restore),
                    4 => Some(gui::WindowAction::Close),
                    _ => None,
                };
                match action {
                    Some(action) => match if action == gui::WindowAction::Close {
                        desktop.remove_window(window)
                    } else {
                        desktop.action(window, action)
                    } {
                        Ok(()) => {
                            if action == gui::WindowAction::Close {
                                clients[index].layers[slot.unwrap()] = WindowLayer::EMPTY;
                                clear_close_request(index);
                            } else {
                                push_configure(window, desktop, clients);
                                if action != gui::WindowAction::Minimize {
                                    push_expose(window, desktop, clients);
                                }
                            }
                            push_focus_change(previous_focus, desktop, clients);
                            Status::Ok
                        }
                        Err(status) => status,
                    },
                    None => Status::Invalid,
                }
            }
            value if value == gui::Operation::EventConsumed as u16 => {
                acknowledge_event(index, request.words[0] as u32)
            }
            value if value == gui::Operation::ClipboardWrite as u16 => {
                let length = request.words[0] as usize;
                if length > gui::CLIPBOARD_BYTES {
                    Status::Invalid
                } else {
                    let source = unsafe {
                        core::slice::from_raw_parts(
                            (dynamic_command_va(index) as usize + gui::COMMAND_HEADER_BYTES)
                                as *const u8,
                            length,
                        )
                    };
                    display_staging[..length].copy_from_slice(source);
                    clipboard.set(&display_staging[..length])
                }
            }
            value if value == gui::Operation::ClipboardRead as u16 => {
                let target = unsafe {
                    core::slice::from_raw_parts_mut(
                        (dynamic_command_va(index) as usize + gui::COMMAND_HEADER_BYTES) as *mut u8,
                        clipboard.length,
                    )
                };
                target.copy_from_slice(clipboard.bytes());
                microsystem_user_rt::fence();
                reply.words[0] = clipboard.length as u64;
                Status::Ok
            }
            _ => Status::Invalid,
        }
    };
    reply.words[5] = status as i64 as u64;
    microsystem_user_rt::ipc_reply(endpoint, &reply)?;
    if status == Status::Ok
        && let Some(before) = before
    {
        mark_desktop_visual_changes(&before, &capture_desktop_visual(desktop), dirty);
    }
    Ok(true)
}

fn service_fixed_client(
    endpoint: CapHandle,
    client: u8,
    title: &[u8],
    desktop: &mut Desktop,
    terminal: &mut TerminalView,
) -> Result<bool, Status> {
    let Some(request) = poll_endpoint(endpoint)? else {
        return Ok(false);
    };
    let mut reply = Message::new(protocol::GUI, request.opcode);
    let valid =
        request.protocol == protocol::GUI && request.opcode == gui::Operation::CreateWindow as u16;
    if valid {
        let id = if let Some(window) = desktop.window_for_client(client) {
            window.id
        } else {
            desktop.create_window(
                client,
                gui::Rect {
                    x: request.words[0] as i32,
                    y: request.words[1] as i32,
                    width: request.words[2] as u32,
                    height: request.words[3] as u32,
                },
                title,
            )?
        };
        if desktop
            .window(id)
            .is_some_and(|w| w.state == WindowState::Closed)
        {
            desktop.activate(id)?;
        }
        if client == 1 {
            let mut abandoned = Message::new(0, 0);
            let _ = microsystem_user_rt::ipc_poll_reply(&mut abandoned);
            terminal.reset();
        }
        reply.words[..3].copy_from_slice(&[id as u64, gui::WIDTH as u64, gui::HEIGHT as u64]);
        let _ = microsystem_user_rt::debug_write_u64(
            b"[gui] fixed client reconnected client=",
            client as u64,
            b"\n",
        );
    } else {
        delete_message_caps(&request);
        reply.words[5] = Status::Invalid as i64 as u64;
    }
    microsystem_user_rt::ipc_reply(endpoint, &reply)?;
    Ok(valid)
}

fn poll_endpoint(endpoint: CapHandle) -> Result<Option<Message>, Status> {
    let mut request = Message::new(0, 0);
    match microsystem_user_rt::ipc_try_recv(endpoint, &mut request) {
        Ok(()) => Ok(Some(request)),
        Err(Status::Busy) => Ok(None),
        Err(status) => Err(status),
    }
}

fn delete_message_caps(message: &Message) {
    for capability in message.caps.iter().copied() {
        if capability != CapHandle::INVALID {
            let _ = microsystem_user_rt::cap_delete(capability);
        }
    }
}

fn release_dynamic_client(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    desktop: &mut Desktop,
) {
    let previous_focus = desktop.focused();
    let client = clients[index];
    for layer in client.layers {
        if layer.window != 0 {
            let _ = desktop.remove_window(layer.window);
        }
    }
    let _ = microsystem_user_rt::frame_unmap(client.commands, dynamic_command_va(index));
    let _ = microsystem_user_rt::frame_unmap(client.events, dynamic_event_va(index));
    let _ = microsystem_user_rt::cap_delete(client.notification);
    let _ = microsystem_user_rt::cap_delete(client.events);
    let _ = microsystem_user_rt::cap_delete(client.commands);
    clients[index] = DynamicClient::EMPTY;
    push_focus_change(previous_focus, desktop, clients);
    let _ = microsystem_user_rt::debug_write_u64(
        b"[gui] mica client unregistered endpoint=",
        index as u64,
        b" resources-reclaimed=true\n",
    );
}

fn snapshot_display_list(
    index: usize,
    requested: u64,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    desktop: &Desktop,
    display_lists: &mut [u8],
    display_staging: &mut [u8],
    dirty: &mut DirtyRegions,
) -> Result<(), Status> {
    let slot = clients[index].layer(requested)?;
    let first = dynamic_present_header(index);
    if first.magic != gui::PRESENT_MAGIC
        || first.version != gui::VERSION
        || first.flags != 0
        || first.command_bytes as usize > gui::COMMAND_PAYLOAD_BYTES
        || first.damage_count as usize > gui::MAX_DAMAGE_RECTS
        || first.sequence <= clients[index].layers[slot].sequence
    {
        return Err(Status::Invalid);
    }
    let bytes = first.command_bytes as usize;
    let source = unsafe {
        core::slice::from_raw_parts(
            (dynamic_command_va(index) as usize + gui::COMMAND_HEADER_BYTES) as *const u8,
            bytes,
        )
    };
    let snapshot = &mut display_staging[..bytes];
    snapshot.copy_from_slice(source);
    microsystem_user_rt::fence();
    let second = dynamic_present_header(index);
    if first != second || display_hash(snapshot) != first.payload_hash {
        return Err(Status::Busy);
    }
    validate_command_stream(snapshot)?;
    let window = desktop
        .window(clients[index].layers[slot].window)
        .ok_or(Status::NotFound)?;
    let client_bounds = gui::Rect {
        x: 0,
        y: 0,
        width: window.rect.width.saturating_sub(4),
        height: window
            .rect
            .height
            .saturating_sub(microsystem_gui::TITLE_BAR_HEIGHT as u32 + 2),
    };
    for damage in first.damage.iter().take(first.damage_count as usize) {
        if damage.width == 0
            || damage.height == 0
            || damage.x < 0
            || damage.y < 0
            || damage
                .x
                .checked_add(damage.width as i32)
                .is_none_or(|right| right > client_bounds.width as i32)
            || damage
                .y
                .checked_add(damage.height as i32)
                .is_none_or(|bottom| bottom > client_bounds.height as i32)
        {
            return Err(Status::Invalid);
        }
    }
    validate_client_bounds(snapshot, window.rect)?;
    let start = (index * gui::MAX_CLIENT_WINDOWS + slot) * gui::COMMAND_BYTES;
    replace_display_list(
        &mut display_lists[start..start + gui::COMMAND_BYTES],
        snapshot,
    )?;
    clients[index].layers[slot].display_bytes = bytes;
    clients[index].layers[slot].sequence = first.sequence;
    let area = content(window.rect);
    for damage in first.damage.iter().take(first.damage_count as usize) {
        dirty.push(gui::Rect {
            x: area.x.saturating_add(damage.x),
            y: area.y.saturating_add(damage.y),
            ..*damage
        });
    }
    Ok(())
}

fn validate_client_bounds(bytes: &[u8], window: gui::Rect) -> Result<(), Status> {
    let client_width = window.width.saturating_sub(4);
    let client_height = window
        .height
        .saturating_sub(microsystem_gui::TITLE_BAR_HEIGHT as u32 + 2);
    let mut offset = 0usize;
    while offset < bytes.len() {
        let command = unsafe {
            core::ptr::read_unaligned(bytes.as_ptr().add(offset).cast::<gui::DrawCommand>())
        };
        let right = command.rect.x.checked_add(command.rect.width as i32);
        let bottom = command.rect.y.checked_add(command.rect.height as i32);
        if command.rect.x < 0
            || command.rect.y < 0
            || right.is_none_or(|value| value > client_width as i32)
            || bottom.is_none_or(|value| value > client_height as i32)
        {
            return Err(Status::Invalid);
        }
        offset += command.header.bytes as usize;
    }
    Ok(())
}

fn display_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ *byte as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn dynamic_present_header(index: usize) -> gui::PresentHeaderV1 {
    unsafe { core::ptr::read_volatile(dynamic_command_va(index) as *const gui::PresentHeaderV1) }
}

fn dynamic_command_va(index: usize) -> u64 {
    DYNAMIC_SHARED_VA + index as u64 * DYNAMIC_SHARED_STRIDE
}

fn dynamic_event_va(index: usize) -> u64 {
    dynamic_command_va(index) + gui::COMMAND_BYTES as u64
}

fn event_ring(index: usize) -> microsystem_user_rt::gui_events::EventRing {
    // Only the event loop registers and unmaps pages. Each view is used
    // synchronously while the corresponding client remains registered.
    unsafe {
        microsystem_user_rt::gui_events::EventRing::from_page(dynamic_event_va(index) as *mut u8)
    }
}

fn acknowledge_event(index: usize, tail: u32) -> Status {
    event_ring(index)
        .acknowledge(tail)
        .err()
        .unwrap_or(Status::Ok)
}

fn clear_close_request(index: usize) {
    let header = dynamic_event_va(index) as *mut gui::EventRingHeaderV1;
    unsafe {
        (*header).flags &= !gui::EVENT_RING_FLAG_CLOSE_REQUESTED;
    }
}

fn retry_pending_event(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) -> Result<(), Status> {
    let Some(event) = clients[index].pending_events[0] else {
        return Ok(());
    };
    if write_event(index, clients, event).is_ok() {
        clients[index].pending_events.rotate_left(1);
        clients[index].pending_events[PENDING_EVENT_CAPACITY - 1] = None;
        clients[index].pending_event_count -= 1;
    }
    Ok(())
}

fn push_event(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    event: gui::Event,
) -> Result<(), Status> {
    let result = if clients[index].pending_event_count != 0 {
        Err(Status::Busy)
    } else {
        write_event(index, clients, event)
    };
    match result {
        Err(Status::Busy) => {
            let client = &mut clients[index];
            if client.pending_event_count == client.pending_events.len() {
                return Err(Status::Busy);
            }
            client.pending_events[client.pending_event_count] = Some(event);
            client.pending_event_count += 1;
            Err(Status::Busy)
        }
        result => result,
    }
}

fn push_text_batch(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    window: u32,
    text: &str,
) -> Result<(), Status> {
    clients[index].layer(window as u64)?;
    let free = event_ring(index).available()?;
    let available = PENDING_EVENT_CAPACITY - clients[index].pending_event_count
        + if clients[index].pending_event_count == 0 {
            free
        } else {
            0
        };
    if text.chars().count() > available {
        return Err(Status::Busy);
    }
    for character in text.chars() {
        let _ = push_text_event(index, clients, window, character as u32);
    }
    Ok(())
}

fn write_event(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    event: gui::Event,
) -> Result<(), Status> {
    if !clients[index].active {
        return Err(Status::NotFound);
    }
    match event_ring(index).push(event) {
        Ok(()) => {
            microsystem_user_rt::notification_signal(clients[index].notification, script::EVENT_GUI)
        }
        Err(Status::Busy) if event.kind == gui::EventKind::PointerMove as u16 => {
            // The consumer may already be reading the newest published slot.
            // A lossy move must never overwrite it mid-read.
            let header = dynamic_event_va(index) as *mut gui::EventRingHeaderV1;
            unsafe {
                let dropped = core::ptr::addr_of_mut!((*header).dropped_pointer_moves);
                dropped.write_volatile(dropped.read_volatile().saturating_add(1));
            }
            Ok(())
        }
        Err(status) => Err(status),
    }
}

fn dynamic_index_for_window(desktop: &Desktop, window: Option<u32>) -> Option<usize> {
    let client = desktop.window(window?)?.client;
    client
        .checked_sub(4)
        .map(usize::from)
        .filter(|index| *index < gui::MAX_DYNAMIC_CLIENTS)
}

fn push_focus_change(
    previous: Option<u32>,
    desktop: &Desktop,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) {
    let current = desktop.focused();
    if previous == current {
        return;
    }
    for (window, focused) in [(previous, 0), (current, 1)] {
        if let Some(index) = dynamic_index_for_window(desktop, window) {
            let _ = push_event(
                index,
                clients,
                event_word(gui::EventKind::Focus, window.unwrap_or(0), focused),
            );
        }
    }
}

fn request_close(
    window: u32,
    desktop: &Desktop,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) -> bool {
    let Some(index) = dynamic_index_for_window(desktop, Some(window)) else {
        return false;
    };
    let header = dynamic_event_va(index) as *mut gui::EventRingHeaderV1;
    if clients[index]
        .layers
        .iter()
        .filter(|layer| layer.window != 0)
        .count()
        == 1
    {
        unsafe {
            (*header).flags |= gui::EVENT_RING_FLAG_CLOSE_REQUESTED;
        }
    }
    let _ = push_event(
        index,
        clients,
        gui::Event {
            kind: gui::EventKind::CloseRequested as u16,
            window,
            ..gui::Event::default()
        },
    );
    true
}

fn activate_application(
    application: gui::Application,
    desktop: &mut Desktop,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) -> bool {
    let client = match application {
        gui::Application::Terminal => Some(1),
        gui::Application::Files => Some(2),
        gui::Application::Monitor => Some(3),
        gui::Application::Reader | gui::Application::Editor
        | gui::Application::Capture | gui::Application::Review => None,
    };
    let dynamic_active = clients
        .iter()
        .any(|client| client.active && client.application == application as u16);
    let window = client
        .and_then(|client| desktop.window_for_client(client).map(|window| window.id))
        .or_else(|| {
            clients
                .iter()
                .find(|client| client.active && client.application == application as u16)
                .and_then(|client| {
                    client
                        .layers
                        .iter()
                        .find(|layer| layer.window != 0)
                        .map(|layer| layer.window)
                })
        });
    if let Some(window) = window {
        let _ = desktop.activate(window);
        push_configure(window, desktop, clients);
        push_expose(window, desktop, clients);
        return true;
    }
    if !matches!(
        application,
        gui::Application::Reader | gui::Application::Editor
        | gui::Application::Capture | gui::Application::Review
    ) {
        return false;
    }
    if dynamic_active {
        return true;
    }
    let Some(pending_index) = desktop_launch_index(application) else {
        return false;
    };
    let now = microsystem_user_rt::clock_now().unwrap_or(0);
    if DESKTOP_LAUNCH_DEADLINES[pending_index].load(Ordering::Acquire) > now {
        return true;
    }
    let mut request = Message::new(protocol::GUI, gui::Operation::LaunchApplication as u16);
    request.words[0] = application as u64;
    let mut reply = Message::new(protocol::GUI, 0);
    if microsystem_user_rt::ipc_call(
        boot_cap::GUI_LAUNCH_ENDPOINT,
        &request,
        &mut reply,
        now.saturating_add(500_000_000),
    )
    .is_err()
        || reply.words[5] as i64 != Status::Ok as i64
    {
        return false;
    }
    DESKTOP_LAUNCH_DEADLINES[pending_index]
        .store(now.saturating_add(5_000_000_000), Ordering::Release);
    let _ = microsystem_user_rt::debug_write_u64(
        b"[gui] desktop icon clicked application=",
        application as u64,
        b" launch-requested=true\n",
    );
    true
}

fn desktop_launch_index(application: gui::Application) -> Option<usize> {
    match application {
        gui::Application::Reader => Some(0),
        gui::Application::Editor => Some(1),
        gui::Application::Capture if gui::MOBILE => Some(2),
        gui::Application::Review if gui::MOBILE => Some(3),
        _ => None,
    }
}

fn clear_desktop_launch_pending(application: u64) {
    let Some(application) = gui::Application::from_u64(application) else {
        return;
    };
    if let Some(index) = desktop_launch_index(application) {
        DESKTOP_LAUNCH_DEADLINES[index].store(0, Ordering::Release);
    }
}

fn window_control_at(rect: gui::Rect, x: i32) -> Option<gui::WindowAction> {
    let offset = x - (rect.x + 10);
    if !(0..48).contains(&offset) {
        return None;
    }
    match offset / 16 {
        0 => Some(gui::WindowAction::Close),
        1 => Some(gui::WindowAction::Minimize),
        2 => Some(gui::WindowAction::Maximize),
        _ => None,
    }
}

struct UnicodeInput {
    active: bool,
    value: u32,
    digits: u8,
}

impl UnicodeInput {
    const fn new() -> Self {
        Self {
            active: false,
            value: 0,
            digits: 0,
        }
    }

    fn reset(&mut self) {
        self.active = false;
        self.value = 0;
        self.digits = 0;
    }
}

#[allow(clippy::too_many_arguments)]
fn route_dynamic_input(
    input: gui::InputEvent,
    pointer: (i32, i32),
    control: bool,
    shift: bool,
    alt: bool,
    unicode: &mut UnicodeInput,
    previous_focus: Option<u32>,
    desktop: &Desktop,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) {
    let current_focus = desktop.focused();
    if previous_focus != current_focus {
        unicode.reset();
    }
    push_focus_change(previous_focus, desktop, clients);
    let Some(index) = dynamic_index_for_window(desktop, current_focus) else {
        unicode.reset();
        return;
    };
    let window = current_focus.unwrap_or(0);
    let Some(target) = desktop.window(window) else {
        return;
    };
    let area = content(target.rect);
    let local_x = pointer.0.saturating_sub(area.x).max(0) as u32;
    let local_y = pointer.1.saturating_sub(area.y).max(0) as u32;
    if input.event_type == 2 || (input.event_type == 1 && input.code >= 0x100 && input.value != 0) {
        let over_handle = target.state == WindowState::Normal
            && pointer.0 >= target.rect.x + target.rect.width as i32 - 14
            && pointer.1 >= target.rect.y + target.rect.height as i32 - 14;
        if !paint::contains(area, pointer)
            || desktop.hit_test(pointer.0, pointer.1) != Some(window)
            || over_handle
        {
            return;
        }
    }
    match input.event_type {
        1 => {
            if input.code >= 0x100 {
                // Pointer buttons share the Linux input event type with keys.
            } else {
                if control && shift && input.code == 22 && input.value == 1 {
                    unicode.active = true;
                    unicode.value = 0;
                    unicode.digits = 0;
                    let _ =
                        microsystem_user_rt::debug_write(b"[gui] unicode text input active=true\n");
                    return;
                }
                if unicode.active {
                    if matches!(input.code, 29 | 42 | 54 | 97) || input.value != 1 {
                        return;
                    }
                    if input.code == 1 {
                        unicode.reset();
                        return;
                    }
                    if input.code == 14 {
                        unicode.value >>= 4;
                        unicode.digits = unicode.digits.saturating_sub(1);
                        return;
                    }
                    if matches!(input.code, 28 | 57) && unicode.digits != 0 {
                        if char::from_u32(unicode.value).is_some() {
                            let delivered =
                                push_text_event(index, clients, window, unicode.value).is_ok();
                            let _ = microsystem_user_rt::debug_write_u64(
                                b"[gui] unicode text input codepoint=",
                                unicode.value as u64,
                                if delivered {
                                    b" delivered=true\n"
                                } else {
                                    b" delivered=false\n"
                                },
                            );
                        }
                        unicode.reset();
                        return;
                    }
                    if let Some(nibble) = keycode_to_hex(input.code) {
                        if unicode.digits < 6 {
                            unicode.value = (unicode.value << 4) | nibble;
                            unicode.digits += 1;
                            let _ = microsystem_user_rt::debug_write_u64(
                                b"[gui] unicode text input accumulated=",
                                unicode.value as u64,
                                b"\n",
                            );
                        }
                    }
                    return;
                }
                let mut event = gui::Event {
                    kind: gui::EventKind::Key as u16,
                    window,
                    ..gui::Event::default()
                };
                event.words[0] = input.code as u32;
                event.words[1] = input.value.max(0) as u32;
                event.words[2] = (control as u32) | ((shift as u32) << 1) | ((alt as u32) << 2);
                let _ = push_event(index, clients, event);
                if input.value != 1 || alt || control {
                    return;
                }
                if let Some(byte) = keycode_to_ascii(input.code, shift) {
                    let _ = push_text_event(index, clients, window, byte as u32);
                }
            }
        }
        3 => {
            let mut event = gui::Event {
                kind: gui::EventKind::PointerMove as u16,
                window,
                ..gui::Event::default()
            };
            event.words[0] = local_x;
            event.words[1] = local_y;
            let _ = push_event(index, clients, event);
        }
        2 => {
            let mut event = gui::Event {
                kind: gui::EventKind::PointerWheel as u16,
                window,
                ..gui::Event::default()
            };
            event.words[0] = input.value as u32;
            event.words[1] = local_x;
            event.words[2] = local_y;
            let _ = push_event(index, clients, event);
        }
        _ => {}
    }
    if input.event_type == 1 && input.code == 0x110 {
        let mut event = gui::Event {
            kind: gui::EventKind::PointerButton as u16,
            window,
            ..gui::Event::default()
        };
        event.words[0] = input.code as u32;
        event.words[1] = input.value.max(0) as u32;
        event.words[2] = local_x;
        event.words[3] = local_y;
        let _ = push_event(index, clients, event);
    }
}

fn push_configure(
    window: u32,
    desktop: &Desktop,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) {
    let Some(index) = dynamic_index_for_window(desktop, Some(window)) else {
        return;
    };
    let Some(value) = desktop.window(window) else {
        return;
    };
    let mut event = gui::Event {
        kind: gui::EventKind::Configure as u16,
        window,
        ..gui::Event::default()
    };
    event.words[0] = value.rect.x.max(0) as u32;
    event.words[1] = value.rect.y.max(0) as u32;
    event.words[2] = value.rect.width;
    event.words[3] = value.rect.height;
    let _ = push_event(index, clients, event);
}

fn push_expose(
    window: u32,
    desktop: &Desktop,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
) {
    let Some(index) = dynamic_index_for_window(desktop, Some(window)) else {
        return;
    };
    let _ = push_event(
        index,
        clients,
        event_word(gui::EventKind::Expose, window, 1),
    );
}

fn event_word(kind: gui::EventKind, window: u32, value: u32) -> gui::Event {
    let mut event = gui::Event {
        kind: kind as u16,
        window,
        ..gui::Event::default()
    };
    event.words[0] = value;
    event
}

fn push_text_event(
    index: usize,
    clients: &mut [DynamicClient; gui::MAX_DYNAMIC_CLIENTS],
    window: u32,
    codepoint: u32,
) -> Result<(), Status> {
    push_event(
        index,
        clients,
        event_word(gui::EventKind::TextInput, window, codepoint),
    )
}

fn keycode_to_hex(code: u16) -> Option<u32> {
    match code {
        2..=11 => Some(((code - 1) % 10) as u32),
        30 => Some(10),
        48 => Some(11),
        46 => Some(12),
        32 => Some(13),
        18 => Some(14),
        33 => Some(15),
        _ => None,
    }
}

fn terminal_focused(desktop: &Desktop) -> bool {
    desktop
        .focused()
        .and_then(|id| desktop.window(id))
        .is_some_and(|window| window.client == 1 && window.state != WindowState::Closed)
}

fn keycode_to_ascii(code: u16, shift: bool) -> Option<u8> {
    let byte = match code {
        2..=11 => {
            const NORMAL: &[u8; 10] = b"1234567890";
            const SHIFTED: &[u8; 10] = b"!@#$%^&*()";
            if shift {
                SHIFTED[(code - 2) as usize]
            } else {
                NORMAL[(code - 2) as usize]
            }
        }
        12 => {
            if shift {
                b'_'
            } else {
                b'-'
            }
        }
        13 => {
            if shift {
                b'+'
            } else {
                b'='
            }
        }
        16..=25 => b"qwertyuiop"[(code - 16) as usize],
        30..=38 => b"asdfghjkl"[(code - 30) as usize],
        44..=50 => b"zxcvbnm"[(code - 44) as usize],
        39 => {
            if shift {
                b':'
            } else {
                b';'
            }
        }
        40 => {
            if shift {
                b'\"'
            } else {
                b'\''
            }
        }
        43 => {
            if shift {
                b'|'
            } else {
                b'\\'
            }
        }
        51 => {
            if shift {
                b'<'
            } else {
                b','
            }
        }
        52 => {
            if shift {
                b'>'
            } else {
                b'.'
            }
        }
        53 => {
            if shift {
                b'?'
            } else {
                b'/'
            }
        }
        57 => b' ',
        _ => return None,
    };
    Some(if shift && byte.is_ascii_lowercase() {
        byte.to_ascii_uppercase()
    } else {
        byte
    })
}

struct TerminalView {
    welcome: bool,
    bytes: [u8; TERMINAL_BUFFER_BYTES],
    length: usize,
    line: [u8; TERMINAL_LINE_BYTES],
    line_length: usize,
    pending: bool,
    accepted: bool,
    cancel_bit: u64,
}

impl TerminalView {
    fn new() -> Self {
        let mut terminal = Self {
            welcome: true,
            bytes: [0; TERMINAL_BUFFER_BYTES],
            length: 0,
            line: [0; TERMINAL_LINE_BYTES],
            line_length: 0,
            pending: false,
            accepted: false,
            cancel_bit: 0,
        };
        terminal.append(b"micro> ");
        terminal
    }

    fn reset(&mut self) {
        self.length = 0;
        self.line_length = 0;
        self.pending = false;
        self.accepted = false;
        self.welcome = false;
        self.append(b"micro> ");
    }

    fn push(&mut self, byte: u8) -> bool {
        if self.pending || self.line_length == self.line.len() {
            return false;
        }
        self.welcome = false;
        self.line[self.line_length] = byte;
        self.line_length += 1;
        self.append(&[byte]);
        true
    }

    fn push_text(&mut self, text: &str) -> bool {
        if self.pending
            || text.len() > self.line.len() - self.line_length
            || text.contains(['\n', '\r', '\0'])
        {
            return false;
        }
        self.welcome = false;
        self.line[self.line_length..self.line_length + text.len()].copy_from_slice(text.as_bytes());
        self.line_length += text.len();
        self.append(text.as_bytes());
        !text.is_empty()
    }

    fn backspace(&mut self) -> bool {
        if self.pending || self.line_length == 0 {
            return false;
        }
        let previous = self.line_length;
        self.line_length -= 1;
        while self.line_length != 0 && self.line[self.line_length] & 0xc0 == 0x80 {
            self.line_length -= 1;
        }
        self.length = self.length.saturating_sub(previous - self.line_length);
        true
    }

    fn submit(&mut self) {
        if self.pending {
            return;
        }
        self.welcome = false;
        self.append(b"\n");
        self.pending = true;
        self.accepted = false;
        self.cancel_bit = (self.cancel_bit << 1) & i64::MAX as u64;
        if self.cancel_bit == 0 {
            self.cancel_bit = 1;
        }
    }

    fn cancel(&mut self) -> bool {
        if !self.pending {
            self.welcome = false;
            self.append(b"^C\n");
            self.line_length = 0;
            self.append(b"micro> ");
            return true;
        }
        if !self.accepted {
            self.append(b"cancelled\n");
            self.finish_command();
            return true;
        }
        let _ = microsystem_user_rt::notification_signal(
            boot_cap::GUI_TERMINAL_NOTIFICATION,
            self.cancel_bit,
        );
        false
    }

    fn poll(&mut self) -> bool {
        if !self.pending {
            return false;
        }
        if !self.accepted {
            let mut command = [0u8; TERMINAL_LINE_BYTES];
            command[..self.line_length].copy_from_slice(&self.line[..self.line_length]);
            let mut request = Message::new(protocol::GUI, gui::Operation::TerminalCommand as u16);
            pack_terminal_text(&mut request, &command[..self.line_length]);
            request.words[5] = self.cancel_bit;
            match microsystem_user_rt::ipc_try_call(boot_cap::GUI_TERMINAL_EVENTS, &request) {
                Ok(()) => self.accepted = true,
                Err(Status::Busy) => return false,
                Err(_) => {
                    self.append(b"terminal service unavailable\n");
                    self.finish_command();
                    return true;
                }
            }
        }
        let mut reply = Message::new(protocol::GUI, 0);
        match microsystem_user_rt::ipc_poll_reply(&mut reply) {
            Err(Status::Busy) => return false,
            Err(_) => {
                self.append(b"terminal service unavailable\n");
                self.finish_command();
                return true;
            }
            Ok(()) => {}
        }
        if reply.protocol == protocol::GUI && reply.opcode == gui::Operation::TerminalCommand as u16
        {
            if reply.flags & CLEAR_REPLY != 0 {
                self.reset();
                return true;
            }
            if let Some(text) = unpack_terminal_text(&reply) {
                self.append(text);
                if !text.is_empty() && !text.ends_with(b"\n") {
                    self.append(b"\n");
                }
            }
        } else {
            self.append(b"terminal service unavailable\n");
        }
        self.finish_command();
        true
    }

    fn finish_command(&mut self) {
        self.pending = false;
        self.accepted = false;
        self.line_length = 0;
        self.append(b"micro> ");
        let _ = microsystem_user_rt::debug_write(
            b"[gui] terminal command completed asynchronous=true\n",
        );
    }

    fn append(&mut self, text: &[u8]) {
        for byte in text.iter().copied() {
            if self.length == self.bytes.len() {
                let mut start = self.bytes.len() / 2;
                while start < self.length && self.bytes[start] & 0xc0 == 0x80 {
                    start += 1;
                }
                let keep = self.length - start;
                self.bytes.copy_within(start..self.length, 0);
                self.length = keep;
            }
            self.bytes[self.length] = byte;
            self.length += 1;
        }
    }
}

fn pack_terminal_text(message: &mut Message, text: &[u8]) {
    let length = text.len().min(TERMINAL_SHARED_BYTES);
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), TERMINAL_SHARED_VA as *mut u8, length);
        microsystem_user_rt::fence();
    }
    message.words[0] = length as u64;
    message.words[4] = TERMINAL_SHARED_MAGIC;
}

fn unpack_terminal_text(message: &Message) -> Option<&[u8]> {
    let length = usize::try_from(message.words[0]).ok()?;
    if message.words[4] == TERMINAL_SHARED_MAGIC {
        if length > TERMINAL_SHARED_BYTES {
            return None;
        }
        microsystem_user_rt::fence();
        return Some(unsafe {
            core::slice::from_raw_parts(TERMINAL_SHARED_VA as *const u8, length)
        });
    }
    if length > INLINE_TEXT_BYTES {
        return None;
    }
    let bytes = unsafe {
        core::slice::from_raw_parts(message.words[1..].as_ptr().cast::<u8>(), INLINE_TEXT_BYTES)
    };
    Some(&bytes[..length])
}

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    microsystem_user_rt::exit(1)
}
