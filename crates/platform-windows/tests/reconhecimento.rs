//! Reconhecimento do runner. Temporário: some antes da revisão.
#![allow(
    clippy::all,
    clippy::undocumented_unsafe_blocks,
    unsafe_op_in_unsafe_fn,
    dead_code
)]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    recon::main();
}

#[cfg(windows)]
mod recon {
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Power::RegisterSuspendResumeNotification;
    use windows_sys::Win32::System::RemoteDesktop::*;
    use windows_sys::Win32::System::StationsAndDesktops::*;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::Accessibility::*;
    use windows_sys::Win32::UI::HiDpi::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    use windows_sys::Win32::UI::Input::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static TICK: Mutex<Option<Instant>> = Mutex::new(None);
    static TICK_MAX: AtomicU64 = AtomicU64::new(0);
    static TICKS: AtomicU64 = AtomicU64::new(0);
    static LOG: Mutex<Vec<(Instant, String)>> = Mutex::new(Vec::new());
    static KEY_SWALLOW: AtomicBool = AtomicBool::new(false);
    static MOUSE_SWALLOW: AtomicBool = AtomicBool::new(false);
    static BUFFER_IN_HOOK: AtomicBool = AtomicBool::new(false);
    static SLEEP_MS: AtomicU64 = AtomicU64::new(0);
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static HWND_MSG: AtomicIsize = AtomicIsize::new(0);
    static KHOOK: AtomicIsize = AtomicIsize::new(0);
    static MHOOK: AtomicIsize = AtomicIsize::new(0);

    fn log(s: String) {
        LOG.lock().unwrap().push((Instant::now(), s));
    }

    fn dump(title: &str, t0: Instant) {
        std::thread::sleep(Duration::from_millis(60));
        println!("  [{title}]");
        for (t, s) in LOG.lock().unwrap().drain(..) {
            println!(
                "    {:>7}us {s}",
                t.saturating_duration_since(t0).as_micros()
            );
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn key(vk: u16, sc: u16, flags: u32, extra: usize) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: sc,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: extra,
                },
            },
        }
    }

    fn mouse(dx: i32, dy: i32, data: i32, flags: u32, extra: usize) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data as u32,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: extra,
                },
            },
        }
    }

    fn send(inputs: &[INPUT]) -> (u32, u32) {
        unsafe {
            SetLastError(0);
            let n = SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
            (n, GetLastError())
        }
    }

    fn cursor() -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    fn describe_raw(raw: &RAWINPUT) -> String {
        unsafe {
            if raw.header.dwType == RIM_TYPEMOUSE {
                let m = raw.data.mouse;
                format!(
                    "rato fl={:#x} bt={:#x} data={} dx={} dy={} ex={:#x} dev={:?}",
                    m.usFlags,
                    m.Anonymous.Anonymous.usButtonFlags,
                    m.Anonymous.Anonymous.usButtonData as i16,
                    m.lLastX,
                    m.lLastY,
                    m.ulExtraInformation,
                    raw.header.hDevice
                )
            } else {
                let k = raw.data.keyboard;
                format!(
                    "tecla mk={:#x} fl={:#x} vk={:#x} msg={:#x} ex={:#x} dev={:?}",
                    k.MakeCode, k.Flags, k.VKey, k.Message, k.ExtraInformation, raw.header.hDevice
                )
            }
        }
    }

    fn buffered() -> Vec<String> {
        #[repr(align(8))]
        struct Buf([u8; 4096]);
        let mut out = Vec::new();
        let mut buf = Buf([0; 4096]);
        loop {
            let mut size = 4096u32;
            let n = unsafe {
                GetRawInputBuffer(
                    buf.0.as_mut_ptr().cast(),
                    &mut size,
                    size_of::<RAWINPUTHEADER>() as u32,
                )
            };
            if n == 0 {
                break;
            }
            if n == u32::MAX {
                out.push(format!("erro {}", unsafe { GetLastError() }));
                break;
            }
            let mut p = buf.0.as_ptr();
            for _ in 0..n {
                let raw = unsafe { &*p.cast::<RAWINPUT>() };
                out.push(describe_raw(raw));
                p = unsafe { p.add((raw.header.dwSize as usize + 7) & !7) };
            }
        }
        out
    }

    unsafe extern "system" fn key_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code == 0 {
            let k = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
            CALLS.fetch_add(1, SeqCst);
            let queued = if BUFFER_IN_HOOK.load(SeqCst) {
                format!(" | na fila: {:?}", buffered())
            } else {
                String::new()
            };
            log(format!(
                "gancho tecla msg={w:#x} vk={:#x} sc={:#x} fl={:#x} ex={:#x} async={:#x}{queued}",
                k.vkCode,
                k.scanCode,
                k.flags,
                k.dwExtraInfo,
                unsafe { GetAsyncKeyState(k.vkCode as i32) } as u16,
            ));
            let ms = SLEEP_MS.load(SeqCst);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
            if KEY_SWALLOW.load(SeqCst) {
                return 1;
            }
        }
        unsafe { CallNextHookEx(null_mut(), code, w, l) }
    }

    unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code == 0 {
            let m = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
            CALLS.fetch_add(1, SeqCst);
            let queued = if BUFFER_IN_HOOK.load(SeqCst) {
                format!(" | na fila: {:?}", buffered())
            } else {
                String::new()
            };
            log(format!(
                "gancho rato msg={w:#x} pt=({},{}) cursor={:?} data={:#x} fl={:#x} ex={:#x}{queued}",
                m.pt.x,
                m.pt.y,
                cursor(),
                m.mouseData,
                m.flags,
                m.dwExtraInfo
            ));
            let ms = SLEEP_MS.load(SeqCst);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
            if MOUSE_SWALLOW.load(SeqCst) {
                return 1;
            }
        }
        unsafe { CallNextHookEx(null_mut(), code, w, l) }
    }

    unsafe extern "system" fn win_event(
        _: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        obj: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        log(format!("winevent {event:#x} hwnd={hwnd:?} obj={obj}"));
    }

    unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match m {
            WM_WTSSESSION_CHANGE => log(format!("WTS {w} sessao={l}")),
            WM_POWERBROADCAST => log(format!("energia {w:#x}")),
            WM_HOTKEY => log(format!("WM_HOTKEY id={w:#x} l={l:#x}")),
            WM_MOUSEMOVE | WM_XBUTTONDOWN | WM_XBUTTONUP | WM_MOUSEWHEEL => {
                log(format!("janela rato msg={m:#x} w={w:#x}"))
            }
            WM_TIMER => {
                let now = Instant::now();
                let gap = TICK
                    .lock()
                    .unwrap()
                    .replace(now)
                    .map_or(0, |t| (now - t).as_millis() as u64);
                TICK_MAX.fetch_max(gap, SeqCst);
                TICKS.fetch_add(1, SeqCst);
            }
            WM_DISPLAYCHANGE => log("WM_DISPLAYCHANGE".into()),
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                log(format!("janela msg={m:#x} vk={w:#x} l={l:#x}"))
            }
            _ => {}
        }
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    fn register_class() {
        let name = wide("kkvm-recon");
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: unsafe { GetModuleHandleW(null()) },
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        unsafe { RegisterClassExW(&class) };
    }

    const WM_RUN: u32 = WM_APP + 1;

    fn hook_thread(ready: std::sync::mpsc::Sender<u32>, raw_keyboard: bool) {
        unsafe {
            let mut msg = MSG::default();
            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            let name = wide("kkvm-recon");
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            HWND_MSG.store(hwnd as isize, SeqCst);
            raw(hwnd, 2, RIDEV_INPUTSINK);
            if raw_keyboard {
                raw(hwnd, 6, RIDEV_INPUTSINK);
            }
            KHOOK.store(
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), GetModuleHandleW(null()), 0)
                    as isize,
                SeqCst,
            );
            MHOOK.store(
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), GetModuleHandleW(null()), 0)
                    as isize,
                SeqCst,
            );
            ready.send(GetCurrentThreadId()).unwrap();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_INPUT {
                    let mut raw = RAWINPUT::default();
                    let mut size = size_of::<RAWINPUT>() as u32;
                    let n = GetRawInputData(
                        msg.lParam as HRAWINPUT,
                        RID_INPUT,
                        (&raw mut raw).cast(),
                        &mut size,
                        size_of::<RAWINPUTHEADER>() as u32,
                    );
                    log(format!(
                        "WM_INPUT w={} n={} {}",
                        msg.wParam,
                        n as i32,
                        describe_raw(&raw)
                    ));
                } else if msg.message == WM_RUN {
                    let f: fn() = std::mem::transmute(msg.wParam);
                    f();
                    continue;
                }
                DispatchMessageW(&msg);
            }
        }
    }

    unsafe fn raw(hwnd: HWND, usage: u16, flags: u32) {
        let d = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: usage,
            dwFlags: flags,
            hwndTarget: if flags & RIDEV_REMOVE != 0 {
                null_mut()
            } else {
                hwnd
            },
        };
        let ok = unsafe { RegisterRawInputDevices(&d, 1, size_of::<RAWINPUTDEVICE>() as u32) };
        if ok == 0 {
            println!(
                "  RegisterRawInputDevices uso={usage} fl={flags:#x} falhou {}",
                unsafe { GetLastError() }
            );
        }
    }

    fn on_hook_thread(tid: u32, f: fn()) {
        unsafe { PostThreadMessageW(tid, WM_RUN, f as usize, 0) };
        std::thread::sleep(Duration::from_millis(80));
    }

    fn object_name(h: HANDLE) -> String {
        let mut buf = [0u16; 128];
        let mut need = 0;
        let ok = unsafe {
            GetUserObjectInformationW(h, UOI_NAME, buf.as_mut_ptr().cast(), 256, &mut need)
        };
        if ok == 0 {
            return format!("erro {}", unsafe { GetLastError() });
        }
        String::from_utf16_lossy(&buf[..(need as usize / 2).saturating_sub(1)])
    }

    fn integrity(process: HANDLE) -> Result<u32, u32> {
        unsafe {
            let mut token = null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(GetLastError());
            }
            let mut buf = [0u64; 16];
            let mut size = 0;
            let ok = GetTokenInformation(
                token,
                TokenIntegrityLevel,
                buf.as_mut_ptr().cast(),
                128,
                &mut size,
            );
            let err = GetLastError();
            CloseHandle(token);
            if ok == 0 {
                return Err(err);
            }
            let label = &*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
            let n = *GetSidSubAuthorityCount(label.Label.Sid);
            Ok(*GetSidSubAuthority(label.Label.Sid, u32::from(n) - 1))
        }
    }

    fn foreground() -> String {
        unsafe {
            let h = GetForegroundWindow();
            let mut class = [0u16; 128];
            let n = GetClassNameW(h, class.as_mut_ptr(), 128);
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            let il = if p.is_null() {
                Err(GetLastError())
            } else {
                integrity(p)
            };
            if !p.is_null() {
                CloseHandle(p);
            }
            format!(
                "{h:?} classe={} pid_proprio={} integridade={il:x?}",
                String::from_utf16_lossy(&class[..n as usize]),
                pid == std::process::id()
            )
        }
    }

    unsafe extern "system" fn each_monitor(m: HMONITOR, _: HDC, _: *mut RECT, _: LPARAM) -> i32 {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut x, mut y) = (0, 0);
        unsafe {
            GetMonitorInfoW(m, &mut info);
            GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        }
        let r = info.rcMonitor;
        println!(
            "  monitor ({},{})-({},{}) principal={} dpi={x}",
            r.left,
            r.top,
            r.right,
            r.bottom,
            info.dwFlags & 1
        );
        1
    }

    fn environment() {
        println!("== ambiente");
        unsafe {
            let ws = GetProcessWindowStation();
            let mut flags = USEROBJECTFLAGS::default();
            let mut need = 0;
            GetUserObjectInformationW(
                ws.cast(),
                UOI_FLAGS,
                (&raw mut flags).cast(),
                size_of::<USEROBJECTFLAGS>() as u32,
                &mut need,
            );
            println!(
                "  estacao={} visivel={} mesa={}",
                object_name(ws.cast()),
                flags.dwFlags & 1,
                object_name(GetThreadDesktop(GetCurrentThreadId()).cast())
            );
            let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS | DESKTOP_SWITCHDESKTOP);
            println!(
                "  mesa de entrada={} err={}",
                if input.is_null() {
                    "nula".into()
                } else {
                    object_name(input.cast())
                },
                GetLastError()
            );
            let mut session = 0;
            ProcessIdToSessionId(std::process::id(), &mut session);
            println!(
                "  sessao={session} console={} remota={}",
                WTSGetActiveConsoleSessionId(),
                GetSystemMetrics(SM_REMOTESESSION)
            );
            println!("  integridade={:x?}", integrity(GetCurrentProcess()));
            println!(
                "  ratos presentes={} trocados={}",
                GetSystemMetrics(SM_MOUSEPRESENT),
                GetSystemMetrics(SM_SWAPBUTTON)
            );
            println!(
                "  virtual=({},{}) {}x{} monitores={}",
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
                GetSystemMetrics(SM_CMONITORS)
            );
            EnumDisplayMonitors(null_mut(), null(), Some(each_monitor), 0);
            println!("  mouse={:?} velocidade={}", mouse_params(), mouse_speed());
            let (mut delay, mut speed) = (0u32, 0u32);
            SystemParametersInfoW(SPI_GETKEYBOARDDELAY, 0, (&raw mut delay).cast(), 0);
            SystemParametersInfoW(SPI_GETKEYBOARDSPEED, 0, (&raw mut speed).cast(), 0);
            println!("  repeticao atraso={delay} velocidade={speed}");
            println!("  layout={:?}", GetKeyboardLayout(0));
            println!("  na frente: {}", foreground());
            let mut n = 0;
            GetRawInputDeviceList(null_mut(), &mut n, size_of::<RAWINPUTDEVICELIST>() as u32);
            let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize];
            GetRawInputDeviceList(
                list.as_mut_ptr(),
                &mut n,
                size_of::<RAWINPUTDEVICELIST>() as u32,
            );
            println!(
                "  dispositivos crus: {:?}",
                list.iter().map(|d| d.dwType).collect::<Vec<_>>()
            );
            println!(
                "  F8 async={:#x} numlock={}",
                GetAsyncKeyState(0x77) as u16,
                GetKeyState(0x90)
            );
        }
        for args in [
            vec!["/c", "ver"],
            vec![
                "/c",
                "reg query \"HKCU\\Control Panel\\Desktop\" /v LowLevelHooksTimeout",
            ],
        ] {
            let out = std::process::Command::new("cmd")
                .args(&args)
                .output()
                .unwrap();
            println!("  {}", String::from_utf8_lossy(&out.stdout).trim());
        }
    }

    fn mouse_params() -> [i32; 3] {
        let mut m = [0i32; 3];
        unsafe { SystemParametersInfoW(SPI_GETMOUSE, 0, m.as_mut_ptr().cast(), 0) };
        m
    }

    fn mouse_speed() -> i32 {
        let mut s = 0i32;
        unsafe { SystemParametersInfoW(SPI_GETMOUSESPEED, 0, (&raw mut s).cast(), 0) };
        s
    }

    fn basic() {
        println!("== ordem entre gancho e Raw Input (do outro lado: outra thread)");
        for buffered in [false, true] {
            BUFFER_IN_HOOK.store(buffered, SeqCst);
            for swallow in [false, true] {
                KEY_SWALLOW.store(swallow, SeqCst);
                MOUSE_SWALLOW.store(swallow, SeqCst);
                let tag = format!("consumir={swallow} fila_no_gancho={buffered}");
                for (name, input) in [
                    ("F13 desce", key(0x7C, 0x64, 0, 0x11)),
                    ("F13 sobe", key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x12)),
                    ("E8 sobe", key(0xE8, 0, KEYEVENTF_KEYUP, 0x13)),
                    ("move 10,5", mouse(10, 5, 0, MOUSEEVENTF_MOVE, 0x21)),
                    ("move 0,0", mouse(0, 0, 0, MOUSEEVENTF_MOVE, 0x22)),
                    ("X2 desce", mouse(0, 0, 2, MOUSEEVENTF_XDOWN, 0x23)),
                    ("X2 sobe", mouse(0, 0, 2, MOUSEEVENTF_XUP, 0x24)),
                    (
                        "move+X2 desce",
                        mouse(3, 4, 2, MOUSEEVENTF_XDOWN | MOUSEEVENTF_MOVE, 0x25),
                    ),
                    ("X2 sobe", mouse(0, 0, 2, MOUSEEVENTF_XUP, 0x26)),
                    ("roda 30", mouse(0, 0, 30, MOUSEEVENTF_WHEEL, 0x27)),
                    ("roda h -30", mouse(0, 0, -30, MOUSEEVENTF_HWHEEL, 0x28)),
                ] {
                    let before = cursor();
                    let t0 = Instant::now();
                    let r = send(&[input]);
                    let took = t0.elapsed().as_micros();
                    dump(
                        &format!(
                            "{tag}: {name} -> {r:?} em {took}us cursor {before:?} -> {:?}",
                            cursor()
                        ),
                        t0,
                    );
                }
            }
        }
        BUFFER_IN_HOOK.store(false, SeqCst);
        KEY_SWALLOW.store(false, SeqCst);
        MOUSE_SWALLOW.store(false, SeqCst);
    }

    fn own_thread() {
        let t0 = Instant::now();
        for (name, input) in [
            ("F13 sobe", key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x31)),
            ("E8 sobe", key(0xE8, 0, KEYEVENTF_KEYUP, 0x32)),
            ("move 0,0", mouse(0, 0, 0, MOUSEEVENTF_MOVE, 0x33)),
            ("move 1,0", mouse(1, 0, 0, MOUSEEVENTF_MOVE, 0x34)),
        ] {
            let calls = CALLS.load(SeqCst);
            let r = send(&[input]);
            log(format!(
                "{name}: SendInput voltou {r:?}, chamadas durante={}",
                CALLS.load(SeqCst) - calls
            ));
        }
        log(format!("fim em {}us", t0.elapsed().as_micros()));
    }

    fn edges() {
        println!("== borda e aceleração (consumindo movimento)");
        MOUSE_SWALLOW.store(true, SeqCst);
        let (w, h) = unsafe {
            (
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let t0 = Instant::now();
        for (at, d) in [
            ((0, 0), (-50, -30)),
            ((w - 1, h - 1), (50, 30)),
            ((0, 0), (-1, 0)),
            ((w / 2, h / 2), (3000, 0)),
        ] {
            unsafe { SetCursorPos(at.0, at.1) };
            LOG.lock().unwrap().clear();
            send(&[mouse(d.0, d.1, 0, MOUSEEVENTF_MOVE, 0x41)]);
            dump(&format!("em {at:?} mover {d:?} cursor={:?}", cursor()), t0);
        }
        for params in [None, Some([0i32, 0, 0])] {
            let saved = mouse_params();
            if let Some(mut p) = params {
                unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, p.as_mut_ptr().cast(), 0) };
            }
            println!(
                "  parametros {:?} velocidade {}",
                mouse_params(),
                mouse_speed()
            );
            unsafe { SetCursorPos(w / 2, h / 2) };
            for d in [1, 1, 1, 1, 1, 2, 5, 10, 25, 50, 100, 200] {
                LOG.lock().unwrap().clear();
                send(&[mouse(d, 0, 0, MOUSEEVENTF_MOVE, 0x42)]);
                std::thread::sleep(Duration::from_millis(8));
                let line = LOG
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|l| l.1.clone())
                    .collect::<Vec<_>>();
                println!("    {d}: {line:?}");
            }
            unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, saved.as_ptr() as *mut _, 0) };
        }
        MOUSE_SWALLOW.store(false, SeqCst);
        LOG.lock().unwrap().clear();
    }

    fn swap() {
        println!("== botões trocados");
        MOUSE_SWALLOW.store(true, SeqCst);
        for swapped in [0, 1] {
            unsafe { SwapMouseButton(swapped) };
            let t0 = Instant::now();
            send(&[mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN, 0x51)]);
            send(&[mouse(0, 0, 0, MOUSEEVENTF_LEFTUP, 0x52)]);
            dump(
                &format!("troca={swapped} metrica={}", unsafe {
                    GetSystemMetrics(SM_SWAPBUTTON)
                }),
                t0,
            );
        }
        unsafe { SwapMouseButton(0) };
        MOUSE_SWALLOW.store(false, SeqCst);
    }

    static HOTKEYS: AtomicU32 = AtomicU32::new(0);

    fn hotkeys_on() {
        let h = HWND_MSG.load(SeqCst) as HWND;
        for m in 0..16u32 {
            unsafe {
                if RegisterHotKey(h, m as i32, m | MOD_NOREPEAT, 0x77) == 0 {
                    log(format!("F8 com {m:#x}: erro {}", GetLastError()));
                }
            }
        }
        for vk in [0x7B, 0x13, 0x91, 0x7C, 0x2C, 0x90] {
            unsafe {
                let ok = RegisterHotKey(h, 0x100 + vk, MOD_NOREPEAT, vk as u32);
                log(format!("vk {vk:#x}: ok={ok} erro {}", GetLastError()));
                UnregisterHotKey(h, 0x100 + vk);
            }
        }
    }

    fn hotkeys_off() {
        let h = HWND_MSG.load(SeqCst) as HWND;
        for m in 0..16 {
            unsafe { UnregisterHotKey(h, m) };
        }
    }

    fn hotkeys(tid: u32) {
        println!("== tecla de saída por RegisterHotKey");
        on_hook_thread(tid, hotkeys_on);
        dump("registro", Instant::now());
        for swallow in [false, true] {
            KEY_SWALLOW.store(swallow, SeqCst);
            for modifier in [0u16, 0xA0, 0xA2, 0xA4] {
                let t0 = Instant::now();
                KEY_SWALLOW.store(false, SeqCst);
                if modifier != 0 {
                    send(&[key(modifier, 0, 0, 0)]);
                }
                KEY_SWALLOW.store(swallow, SeqCst);
                for _ in 0..3 {
                    send(&[key(0x77, 0x42, 0, 0x61)]);
                }
                send(&[key(0x77, 0x42, KEYEVENTF_KEYUP, 0x62)]);
                KEY_SWALLOW.store(false, SeqCst);
                if modifier != 0 {
                    send(&[key(modifier, 0, KEYEVENTF_KEYUP, 0)]);
                }
                dump(&format!("consumir={swallow} mod={modifier:#x}"), t0);
            }
        }
        KEY_SWALLOW.store(false, SeqCst);
        on_hook_thread(tid, hotkeys_off);
    }

    fn unhook_all() {
        unsafe {
            for h in [&KHOOK, &MHOOK] {
                let r = UnhookWindowsHookEx(h.load(SeqCst) as HHOOK);
                log(format!("Unhook -> {r} err {}", GetLastError()));
            }
        }
    }

    fn hook_again() {
        unsafe {
            KHOOK.store(
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), GetModuleHandleW(null()), 0)
                    as isize,
                SeqCst,
            );
            MHOOK.store(
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), GetModuleHandleW(null()), 0)
                    as isize,
                SeqCst,
            );
        }
    }

    fn timeout(tid: u32) {
        println!("== callback lento");
        for swallow in [false, true] {
            for ms in [150u64, 1500] {
                SLEEP_MS.store(ms, SeqCst);
                KEY_SWALLOW.store(swallow, SeqCst);
                for i in 0..14 {
                    let calls = CALLS.load(SeqCst);
                    let t0 = Instant::now();
                    let r = send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x70 + i)]);
                    let took = t0.elapsed().as_millis();
                    // Espera o callback atrasado terminar antes do próximo.
                    std::thread::sleep(Duration::from_millis(ms + 30));
                    println!(
                        "    consumir={swallow} dormir={ms} n={i}: {r:?} em {took}ms chamadas={}",
                        CALLS.load(SeqCst) - calls
                    );
                    if CALLS.load(SeqCst) == calls {
                        break;
                    }
                }
                SLEEP_MS.store(0, SeqCst);
                KEY_SWALLOW.store(false, SeqCst);
                LOG.lock().unwrap().clear();
                let t0 = Instant::now();
                send(&[
                    key(0x7C, 0x64, 0, 0x80),
                    key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x81),
                    mouse(1, 0, 0, MOUSEEVENTF_MOVE, 0x82),
                ]);
                dump("depois", t0);
                on_hook_thread(tid, unhook_all);
                dump("desinstalar", t0);
                on_hook_thread(tid, hook_again);
            }
        }
    }

    fn absolute() {
        println!("== posição absoluta");
        let (x0, y0, w, h) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let fl = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        type F = fn(i64, i64) -> i64;
        let forms: [(&str, F); 4] = [
            ("centro", |p, n| ((2 * p + 1) * 32768) / n),
            ("piso", |p, n| p * 65536 / n),
            ("teto", |p, n| (p * 65536 + n - 1) / n),
            ("65535/(n-1)", |p, n| (p * 65535 + (n - 1) / 2) / (n - 1)),
        ];
        for (name, f) in forms {
            let mut wrong = 0;
            let mut first = None;
            let t0 = Instant::now();
            for p in 0..w {
                send(&[mouse(f(p as i64, w as i64) as i32, 0, 0, fl, 0x91)]);
                let got = cursor().0 - x0;
                if got != p {
                    wrong += 1;
                    first.get_or_insert((p, got));
                }
            }
            for p in 0..h {
                send(&[mouse(0, f(p as i64, h as i64) as i32, 0, fl, 0x91)]);
                let got = cursor().1 - y0;
                if got != p {
                    wrong += 1;
                    first.get_or_insert((p, got));
                }
            }
            println!(
                "  {name}: errados={wrong} primeiro={first:?} em {}ms para {}",
                t0.elapsed().as_millis(),
                w + h
            );
        }
        for c in [0, 1, 32767, 65534, 65535, 65536, 70000, -5] {
            send(&[mouse(c, c, 0, fl, 0x92)]);
            println!("  coordenada {c} -> {:?}", cursor());
        }
        LOG.lock().unwrap().clear();
    }

    fn desktop_events() {
        unsafe {
            let h = HWND_MSG.load(SeqCst) as HWND;
            let a = SetWinEventHook(
                EVENT_SYSTEM_DESKTOPSWITCH,
                EVENT_SYSTEM_DESKTOPSWITCH,
                null_mut(),
                Some(win_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            let b = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(win_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            let c = WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION);
            let ce = GetLastError();
            let d = RegisterSuspendResumeNotification(h.cast(), DEVICE_NOTIFY_WINDOW_HANDLE);
            log(format!(
                "troca de mesa={a:?} frente={b:?} WTS={c} err={ce} energia={d:#x} err={}",
                GetLastError()
            ));
        }
    }

    fn desktop_switch(tid: u32) {
        println!("== troca de área de trabalho");
        on_hook_thread(tid, desktop_events);
        unsafe {
            let here = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS | DESKTOP_SWITCHDESKTOP);
            let name = wide("kkvm-ensaio");
            let access = DESKTOP_CREATEWINDOW
                | DESKTOP_READOBJECTS
                | DESKTOP_WRITEOBJECTS
                | DESKTOP_SWITCHDESKTOP;
            let other = CreateDesktopW(name.as_ptr(), null(), null(), 0, access, null());
            println!("  aqui={here:?} outra={other:?} err={}", GetLastError());
            let t0 = Instant::now();
            let r = SwitchDesktop(other);
            log(format!("SwitchDesktop -> {r} err {}", GetLastError()));
            std::thread::sleep(Duration::from_millis(250));
            let now = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
            log(format!(
                "mesa de entrada={} err={}",
                if now.is_null() {
                    "nula".into()
                } else {
                    object_name(now.cast())
                },
                GetLastError()
            ));
            log(format!(
                "SendInput na outra mesa: {:?} frente={}",
                send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0xA1)]),
                foreground()
            ));
            let p = cursor();
            log(format!(
                "mover na outra mesa: {:?} {p:?} -> {:?}",
                send(&[mouse(5, 5, 0, MOUSEEVENTF_MOVE, 0xA2)]),
                cursor()
            ));
            std::thread::sleep(Duration::from_millis(50));
            let r = SwitchDesktop(here);
            log(format!("de volta -> {r}"));
            std::thread::sleep(Duration::from_millis(250));
            log(format!(
                "SendInput de volta: {:?}",
                send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0xA3)])
            ));
            dump("eventos", t0);
            CloseDesktop(other);
        }
    }

    fn focused_window(tid: u32) {
        println!("== janela do próprio processo com o foco");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let name = wide("kkvm-recon");
            let h = CreateWindowExW(
                WS_EX_TOPMOST,
                name.as_ptr(),
                name.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                400,
                300,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            // Um evento sintético libera a troca de primeiro plano.
            send(&[key(0, 0, 0, 0), key(0, 0, KEYEVENTF_KEYUP, 0)]);
            let r = SetForegroundWindow(h);
            tx.send((h as isize, r)).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_RUN {
                    let f: fn() = std::mem::transmute(msg.wParam);
                    f();
                    continue;
                }
                DispatchMessageW(&msg);
            }
        });
        let (h, r) = rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        LOG.lock().unwrap().clear();
        println!("  SetForegroundWindow={r} na frente: {}", foreground());
        let test = |title: &str| {
            let t0 = Instant::now();
            send(&[key(0x7C, 0x64, 0, 0xB1)]);
            send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0xB2)]);
            send(&[mouse(2, 0, 0, MOUSEEVENTF_MOVE, 0xB3)]);
            dump(title, t0);
        };
        test("com Raw Input de teclado em segundo plano no mesmo processo");
        on_hook_thread(tid, || unsafe { raw(null_mut(), 6, RIDEV_REMOVE) });
        test("sem Raw Input de teclado");
        on_hook_thread(tid, || unsafe {
            raw(HWND_MSG.load(SeqCst) as HWND, 6, RIDEV_INPUTSINK)
        });
        // AltGr e numérico com Shift, com o layout ABNT2 na janela em foco.
        let window_tid = unsafe { GetWindowThreadProcessId(h as HWND, null_mut()) };
        unsafe {
            PostThreadMessageW(window_tid, WM_RUN, abnt2 as fn() as usize, 0);
        }
        std::thread::sleep(Duration::from_millis(300));
        for swallow in [false, true] {
            KEY_SWALLOW.store(swallow, SeqCst);
            let t0 = Instant::now();
            for (sc, fl) in [
                (0x38u16, KEYEVENTF_EXTENDEDKEY),
                (0x10, 0),
                (0x10, 2),
                (0x38, 3),
                (0x2A, 0),
                (0x4B, 0),
                (0x4B, 2),
                (0x2A, 2),
                (0x73, 0),
                (0x73, 2),
                (0x7E, 0),
                (0x7E, 2),
                (0x45, 0),
                (0x45, 2),
                (0x45, 1),
                (0x45, 3),
                (0x36, 0),
                (0x36, 2),
                (0x36, 1),
                (0x36, 3),
                (0x54, 0),
                (0x54, 2),
                (0x37, 1),
                (0x37, 3),
                (0x46, 1),
                (0x46, 3),
                (0x30, 1),
                (0x30, 3),
                (0x64, 0),
                (0x64, 2),
                (0x76, 0),
                (0x76, 2),
            ] {
                send(&[key(0, sc, fl | KEYEVENTF_SCANCODE, 0xC0)]);
            }
            for (vk, sc, fl) in [
                (0x13u16, 0x45u16, 0u32),
                (0x13, 0x45, 2),
                (0x90, 0x45, 0),
                (0x90, 0x45, 2),
                (0xAF, 0, 0),
                (0xAF, 0, 2),
                (0x41, 0, 0),
                (0x41, 0, 2),
            ] {
                send(&[key(vk, sc, fl, 0xC1)]);
            }
            send(&[
                key(0, 0xE7, KEYEVENTF_UNICODE, 0xC2),
                key(0, 0xE7, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, 0xC2),
            ]);
            dump(&format!("layout ABNT2 consumir={swallow}"), t0);
        }
        KEY_SWALLOW.store(false, SeqCst);
        unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
    }

    fn abnt2() {
        unsafe {
            let id = wide("00010416");
            let l = LoadKeyboardLayoutW(id.as_ptr(), KLF_ACTIVATE);
            log(format!(
                "layout carregado {l:?} err {} atual {:?}",
                GetLastError(),
                GetKeyboardLayout(0)
            ));
        }
    }

    fn window_in_front(topmost: bool) -> isize {
        window_at(topmost, 100)
    }

    fn window_at(topmost: bool, left: i32) -> isize {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let name = wide("kkvm-recon");
            let h = CreateWindowExW(
                if topmost { WS_EX_TOPMOST } else { 0 },
                name.as_ptr(),
                name.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                left,
                100,
                400,
                300,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            tx.send(h as isize).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_RUN {
                    let f: fn() = std::mem::transmute(msg.wParam);
                    f();
                    continue;
                }
                DispatchMessageW(&msg);
            }
        });
        let h = rx.recv().unwrap();
        front(h as HWND);
        h
    }

    fn front(h: HWND) {
        unsafe {
            send(&[key(0, 0, 0, 0), key(0, 0, KEYEVENTF_KEYUP, 0)]);
            let r = SetForegroundWindow(h);
            std::thread::sleep(Duration::from_millis(250));
            println!(
                "  frente pedida={r} obtida={} {}",
                GetForegroundWindow() == h,
                foreground()
            );
        }
    }

    struct Child {
        process: HANDLE,
        input: std::io::PipeWriter,
        output: std::io::BufReader<std::io::PipeReader>,
    }

    impl Child {
        fn new(level: Option<i32>) -> Self {
            use std::os::windows::io::AsRawHandle;
            let (child_in, input) = std::io::pipe().unwrap();
            let (output, child_out) = std::io::pipe().unwrap();
            let exe = std::env::current_exe().unwrap();
            let mut line = wide(&format!("\"{}\" filho", exe.display()));
            unsafe {
                for h in [child_in.as_raw_handle(), child_out.as_raw_handle()] {
                    SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                }
                let mut token = null_mut();
                OpenProcessToken(
                    GetCurrentProcess(),
                    TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
                    &mut token,
                );
                let mut own = null_mut();
                let d = DuplicateTokenEx(
                    token,
                    0,
                    null(),
                    SecurityImpersonation,
                    TokenPrimary,
                    &mut own,
                );
                if let Some(kind) = level {
                    let mut sid = [0u32; 17];
                    let mut size = 68;
                    let c =
                        CreateWellKnownSid(kind, null_mut(), sid.as_mut_ptr().cast(), &mut size);
                    let label = TOKEN_MANDATORY_LABEL {
                        Label: SID_AND_ATTRIBUTES {
                            Sid: sid.as_mut_ptr().cast(),
                            Attributes: 0x20,
                        },
                    };
                    let s = SetTokenInformation(
                        own,
                        TokenIntegrityLevel,
                        (&raw const label).cast(),
                        size_of::<TOKEN_MANDATORY_LABEL>() as u32 + size,
                    );
                    println!(
                        "  ficha: duplicar={d} sid={c} rebaixar={s} err={}",
                        GetLastError()
                    );
                }
                let start = STARTUPINFOW {
                    cb: size_of::<STARTUPINFOW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    hStdInput: child_in.as_raw_handle(),
                    hStdOutput: child_out.as_raw_handle(),
                    hStdError: child_out.as_raw_handle(),
                    ..Default::default()
                };
                let mut info = PROCESS_INFORMATION::default();
                let ok = CreateProcessAsUserW(
                    own,
                    null(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    0,
                    null(),
                    null(),
                    &start,
                    &mut info,
                );
                if ok == 0 {
                    println!("  CreateProcessAsUserW falhou {}", GetLastError());
                }
                Self {
                    process: info.hProcess,
                    input,
                    output: std::io::BufReader::new(output),
                }
            }
        }

        fn ask(&mut self, command: &str) {
            use std::io::{BufRead, Write};
            println!("  > {command}");
            writeln!(self.input, "{command}").unwrap();
            loop {
                let mut line = String::new();
                if self.output.read_line(&mut line).unwrap_or(0) == 0 {
                    println!("    (fim do filho)");
                    return;
                }
                if line.trim_end() == "." {
                    return;
                }
                println!("    filho: {}", line.trim_end());
            }
        }

        fn kill(self) {
            unsafe {
                TerminateProcess(self.process, 9);
                println!("  morto: {}", WaitForSingleObject(self.process, 3000));
            }
        }
    }

    fn under_cursor() -> String {
        unsafe {
            let (x, y) = cursor();
            let h = WindowFromPoint(POINT { x, y });
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            let il = if p.is_null() {
                Err(GetLastError())
            } else {
                integrity(p)
            };
            format!("cursor=({x},{y}) janela={h:?} integridade={il:x?}")
        }
    }

    fn child() {
        register_class();
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { return };
            let t0 = Instant::now();
            match line.as_str() {
                "eu" => println!(
                    "integridade={:x?} {}",
                    integrity(unsafe { GetCurrentProcess() }),
                    foreground()
                ),
                "gancho" => {
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || hook_thread(tx, false));
                    rx.recv().unwrap();
                    println!(
                        "ganchos {:#x} {:#x}",
                        KHOOK.load(SeqCst),
                        MHOOK.load(SeqCst)
                    );
                }
                "consumir" => {
                    KEY_SWALLOW.store(true, SeqCst);
                    MOUSE_SWALLOW.store(true, SeqCst);
                }
                "passar" => {
                    KEY_SWALLOW.store(false, SeqCst);
                    MOUSE_SWALLOW.store(false, SeqCst);
                }
                "log" => dump("log do filho", t0),
                "tecla" => {
                    let r = send(&[key(0x7C, 0x64, 0, 0xF1)]);
                    let a = unsafe { GetAsyncKeyState(0x7C) } as u16;
                    println!(
                        "{r:?} async={a:#x} {:?} {}",
                        send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0xF2)]),
                        foreground()
                    );
                }
                "mover" => {
                    let a = cursor();
                    let r = send(&[mouse(7, 0, 0, MOUSEEVENTF_MOVE, 0xF3)]);
                    let b = cursor();
                    let fl = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
                    let r2 = send(&[mouse(20000, 20000, 0, fl, 0xF4)]);
                    println!(
                        "{r:?} {a:?} -> {b:?}; absoluto {r2:?} -> {:?} {}",
                        cursor(),
                        under_cursor()
                    );
                }
                "clique" => println!(
                    "{:?} {:?} {:?} {}",
                    send(&[mouse(0, 0, 2, MOUSEEVENTF_XDOWN, 0xF5)]),
                    send(&[mouse(0, 0, 2, MOUSEEVENTF_XUP, 0xF6)]),
                    send(&[mouse(0, 0, 120, MOUSEEVENTF_WHEEL, 0xF7)]),
                    under_cursor()
                ),
                "centro" => println!("{:?} {}", unsafe { SetCursorPos(300, 250) }, under_cursor()),
                "canto" => println!("{:?} {}", unsafe { SetCursorPos(900, 700) }, under_cursor()),
                "tecla-registrada" => unsafe {
                    let tid = GetWindowThreadProcessId(HWND_MSG.load(SeqCst) as HWND, null_mut());
                    on_hook_thread(tid, hotkeys_on);
                    println!("registrada");
                },
                "sonda-rato" => {
                    let (x, y) = cursor();
                    let (w, h) = unsafe {
                        (
                            GetSystemMetrics(SM_CXVIRTUALSCREEN),
                            GetSystemMetrics(SM_CYVIRTUALSCREEN),
                        )
                    };
                    let fl = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
                    let calls = CALLS.load(SeqCst);
                    let r = send(&[mouse(
                        (2 * x + 1) * 32768 / w,
                        (2 * y + 1) * 32768 / h,
                        0,
                        fl,
                        0xFA,
                    )]);
                    println!(
                        "{r:?} chamadas={} {}",
                        CALLS.load(SeqCst) - calls,
                        under_cursor()
                    );
                }
                "janela-direita" => {
                    window_at(true, 560);
                }
                "ultima" => println!("última entrada={}", last_input()),
                "janela" => {
                    window_in_front(true);
                }
                "segura" => println!(
                    "{:?} async={:#x}",
                    send(&[key(0xA0, 0x2A, 0, 0xF8)]),
                    unsafe { GetAsyncKeyState(0xA0) } as u16
                ),
                "sonda" => println!("{:?}", send(&[key(0xE8, 0, KEYEVENTF_KEYUP, 0xF9)])),
                _ => {}
            }
            println!(".");
        }
    }

    fn last_input() -> u32 {
        let mut info = LASTINPUTINFO {
            cbSize: 8,
            dwTime: 0,
        };
        unsafe { GetLastInputInfo(&mut info) };
        info.dwTime
    }

    fn probes() {
        println!("== sondas do rato e última entrada");
        for swallow in [true, false] {
            MOUSE_SWALLOW.store(swallow, SeqCst);
            KEY_SWALLOW.store(swallow, SeqCst);
            unsafe { SetCursorPos(200, 200) };
            let (w, h) = unsafe {
                (
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let fl = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
            for (name, input) in [
                ("roda 0", mouse(0, 0, 0, MOUSEEVENTF_WHEEL, 1)),
                ("roda h 0", mouse(0, 0, 0, MOUSEEVENTF_HWHEEL, 2)),
                (
                    "absoluto no mesmo lugar",
                    mouse(401 * 32768 / w, 401 * 32768 / h, 0, fl, 3),
                ),
                ("X sem botão", mouse(0, 0, 0, MOUSEEVENTF_XUP, 4)),
                ("X2 sobe sem descer", mouse(0, 0, 2, MOUSEEVENTF_XUP, 5)),
                (
                    "meio sobe sem descer",
                    mouse(0, 0, 0, MOUSEEVENTF_MIDDLEUP, 6),
                ),
                ("nada", mouse(0, 0, 0, 0, 7)),
                ("E8 sobe", key(0xE8, 0, KEYEVENTF_KEYUP, 8)),
                ("vk 0 sobe", key(0, 0, KEYEVENTF_KEYUP, 9)),
                ("vk FF sobe", key(0xFF, 0, KEYEVENTF_KEYUP, 10)),
                ("move 1,0", mouse(1, 0, 0, MOUSEEVENTF_MOVE, 11)),
            ] {
                std::thread::sleep(Duration::from_millis(40));
                let t0 = Instant::now();
                let before = last_input();
                let r = send(&[input]);
                let after = last_input();
                dump(
                    &format!(
                        "consumir={swallow} {name}: {r:?} última entrada avançou {} cursor {:?}",
                        after.wrapping_sub(before),
                        cursor()
                    ),
                    t0,
                );
            }
        }
        MOUSE_SWALLOW.store(false, SeqCst);
        KEY_SWALLOW.store(false, SeqCst);
    }

    fn vk_to_scan() {
        println!("== VK para scan code");
        for vk in [
            0x5B, 0x5C, 0x5D, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x10, 0x11, 0x12, 0x13, 0x03,
            0x2C, 0x90, 0x91, 0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x6F,
            0x6A, 0x0D, 0x60, 0x6E, 0x6C, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xAB, 0xAC, 0xAD, 0xAE,
            0xAF, 0xB0, 0xB1, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0x41, 0x7C, 0x87, 0xC1, 0xC2,
            0xE8, 0xFF,
        ] {
            let ex = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) };
            let plain = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) };
            print!(" {vk:#x}:{ex:#x}/{plain:#x}");
        }
        println!();
    }

    fn strokes(swallow: bool) {
        KEY_SWALLOW.store(swallow, SeqCst);
        for (sc, fl) in [
            (0x38u16, KEYEVENTF_EXTENDEDKEY),
            (0x38, KEYEVENTF_EXTENDEDKEY),
            (0x10, 0),
            (0x10, 2),
            (0x38, 3),
            (0x2A, 0),
            (0x4B, 0),
            (0x4B, 2),
            (0x2A, 2),
            (0x45, 0),
            (0x45, 2),
            (0x2A, 0),
            (0x4B, 0),
            (0x4B, 2),
            (0x4B, 1),
            (0x4B, 3),
            (0x2A, 2),
            (0x45, 0),
            (0x45, 2),
            (0x73, 0),
            (0x73, 2),
            (0x7E, 0),
            (0x7E, 2),
            (0x36, 0),
            (0x36, 2),
            (0x36, 1),
            (0x36, 3),
            (0x54, 0),
            (0x54, 2),
            (0x37, 1),
            (0x37, 3),
            (0x46, 0),
            (0x46, 2),
            (0x46, 1),
            (0x46, 3),
            (0x30, 1),
            (0x30, 3),
            (0x1C, 1),
            (0x1C, 3),
        ] {
            let t0 = Instant::now();
            send(&[key(0, sc, fl | KEYEVENTF_SCANCODE, 0xC0)]);
            dump(&format!("scan {sc:#x} fl={fl} consumir={swallow}"), t0);
        }
        for (vk, sc, fl) in [
            (0x13u16, 0x45u16, 0u32),
            (0x13, 0x45, 2),
            (0x90, 0x45, 1),
            (0x90, 0x45, 3),
            (0xAF, 0, 0),
            (0xAF, 0, 2),
        ] {
            let t0 = Instant::now();
            send(&[key(vk, sc, fl, 0xC1)]);
            dump(&format!("vk {vk:#x} {sc:#x} fl={fl}"), t0);
        }
        let t0 = Instant::now();
        send(&[
            key(0, 0xE7, KEYEVENTF_UNICODE, 0xC2),
            key(0, 0xE7, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, 0xC2),
        ]);
        dump("unicode", t0);
        KEY_SWALLOW.store(false, SeqCst);
    }

    fn shortcuts() {
        println!("== atalhos do sistema");
        for swallow in [true, false] {
            for (name, keys) in [
                ("Win", vec![(0x5Bu16, 1u32)]),
                ("Alt+Tab", vec![(0x38, 0), (0x0F, 0)]),
                ("Ctrl+Esc", vec![(0x1D, 0), (0x01, 0)]),
                ("Win+D", vec![(0x5B, 1), (0x20, 0)]),
            ] {
                KEY_SWALLOW.store(swallow, SeqCst);
                let before = unsafe { GetForegroundWindow() };
                for &(sc, fl) in &keys {
                    send(&[key(0, sc, fl | KEYEVENTF_SCANCODE, 0xD0)]);
                }
                for &(sc, fl) in keys.iter().rev() {
                    send(&[key(0, sc, fl | KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP, 0xD0)]);
                }
                std::thread::sleep(Duration::from_millis(700));
                let same = unsafe { GetForegroundWindow() } == before;
                println!(
                    "  consumir={swallow} {name}: frente igual={same} {}",
                    foreground()
                );
                KEY_SWALLOW.store(false, SeqCst);
                if !same {
                    send(&[key(0x1B, 1, 0, 0), key(0x1B, 1, KEYEVENTF_KEYUP, 0)]);
                    std::thread::sleep(Duration::from_millis(300));
                    front(before);
                }
            }
        }
        LOG.lock().unwrap().clear();
    }

    fn removal(tid: u32) {
        println!("== remoção do gancho com a thread parada");
        SLEEP_MS.store(9000, SeqCst);
        for i in 0..24 {
            let calls = CALLS.load(SeqCst);
            let t0 = Instant::now();
            let r = send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x70)]);
            println!(
                "    n={i}: {r:?} em {}ms chamadas={}",
                t0.elapsed().as_millis(),
                CALLS.load(SeqCst) - calls
            );
            SLEEP_MS.store(0, SeqCst);
        }
        std::thread::sleep(Duration::from_millis(9500));
        dump("fila depois", Instant::now());
        let t0 = Instant::now();
        send(&[
            key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x81),
            mouse(1, 0, 0, MOUSEEVENTF_MOVE, 0x82),
        ]);
        dump("depois", t0);
        on_hook_thread(tid, unhook_all);
        dump("desinstalar", t0);
        on_hook_thread(tid, hook_again);
        println!("== muitos estouros seguidos");
        SLEEP_MS.store(320, SeqCst);
        let mut dead = None;
        for i in 0..60 {
            let calls = CALLS.load(SeqCst);
            send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x70)]);
            std::thread::sleep(Duration::from_millis(30));
            if CALLS.load(SeqCst) == calls {
                dead = Some(i);
                break;
            }
        }
        SLEEP_MS.store(0, SeqCst);
        println!("  parou de ser chamado em {dead:?}");
        std::thread::sleep(Duration::from_millis(400));
        LOG.lock().unwrap().clear();
        let t0 = Instant::now();
        send(&[
            key(0x7C, 0x64, KEYEVENTF_KEYUP, 0x81),
            mouse(1, 0, 0, MOUSEEVENTF_MOVE, 0x82),
        ]);
        dump("depois", t0);
        on_hook_thread(tid, unhook_all);
        dump("desinstalar", t0);
        on_hook_thread(tid, hook_again);
    }

    fn lab_window(tid: u32) {
        println!("== janela winit na frente (Raw Input de teclado em outro processo)");
        let cargo = env!("CARGO");
        let t0 = Instant::now();
        let built = std::process::Command::new(cargo)
            .args(["build", "-p", "kkvm-lab-window", "--locked"])
            .output()
            .unwrap();
        println!("  build {} em {}ms", built.status, t0.elapsed().as_millis());
        let mut exe = std::env::current_exe().unwrap();
        exe.pop();
        exe.pop();
        exe.push("kkvm-lab-window.exe");
        let mut lab = std::process::Command::new(&exe)
            .args(["--segundos", "12"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let out = lab.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                log(format!("LAB {line}"));
            }
        });
        std::thread::sleep(Duration::from_millis(1500));
        dump("abertura", t0);
        let title = wide("Kluser KVM · janela de ensaio");
        let h = unsafe { FindWindowW(null(), title.as_ptr()) };
        front(h);
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r) };
        unsafe { SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2) };
        for swallow in [false, true] {
            KEY_SWALLOW.store(swallow, SeqCst);
            MOUSE_SWALLOW.store(swallow, SeqCst);
            let t0 = Instant::now();
            for i in [
                key(0, 0x1E, KEYEVENTF_SCANCODE, 0xE1),
                key(0, 0x1E, KEYEVENTF_SCANCODE, 0xE1),
                key(0, 0x1E, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP, 0xE2),
                mouse(5, 5, 0, MOUSEEVENTF_MOVE, 0xE3),
                mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN, 0xE4),
                mouse(0, 0, 0, MOUSEEVENTF_LEFTUP, 0xE5),
                mouse(0, 0, 30, MOUSEEVENTF_WHEEL, 0xE6),
            ] {
                send(&[i]);
            }
            std::thread::sleep(Duration::from_millis(100));
            dump(&format!("consumir={swallow}"), t0);
        }
        KEY_SWALLOW.store(false, SeqCst);
        MOUSE_SWALLOW.store(false, SeqCst);
        unsafe {
            let id = wide("00010416");
            let l = LoadKeyboardLayoutW(id.as_ptr(), 0);
            println!(
                "  layout {l:?} pedido={}",
                PostMessageW(h, WM_INPUTLANGCHANGEREQUEST, 0, l as LPARAM)
            );
        }
        std::thread::sleep(Duration::from_millis(300));
        let t0 = Instant::now();
        for (sc, fl) in [(0x27u16, 0u32), (0x73, 0), (0x7E, 0), (0x28, 0), (0x1E, 0)] {
            send(&[key(0, sc, fl | KEYEVENTF_SCANCODE, 0xE7)]);
            send(&[key(0, sc, fl | KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP, 0xE7)]);
        }
        send(&[key(0, 0x38, 1 | KEYEVENTF_SCANCODE, 0xE8)]);
        send(&[key(0, 0x10, KEYEVENTF_SCANCODE, 0xE8)]);
        send(&[key(0, 0x10, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP, 0xE8)]);
        send(&[key(0, 0x38, 3 | KEYEVENTF_SCANCODE, 0xE8)]);
        std::thread::sleep(Duration::from_millis(100));
        dump("ABNT2 na janela", t0);
        let _ = tid;
        let _ = lab.kill();
        let _ = lab.wait();
        let _ = reader.join();
        LOG.lock().unwrap().clear();
    }

    fn rates() {
        println!("== ritmo");
        MOUSE_SWALLOW.store(true, SeqCst);
        for hz in [125u32, 1000, 0] {
            LOG.lock().unwrap().clear();
            let calls = CALLS.load(SeqCst);
            let t0 = Instant::now();
            let n = 1000u32;
            let mut took = Vec::new();
            for i in 0..n {
                let a = Instant::now();
                send(&[mouse(3, -2, 0, MOUSEEVENTF_MOVE, 0x99)]);
                took.push(a.elapsed().as_micros() as u64);
                if hz > 0 {
                    let next =
                        t0 + Duration::from_micros(u64::from(i + 1) * 1_000_000 / u64::from(hz));
                    while Instant::now() < next {
                        std::hint::spin_loop();
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(200));
            took.sort();
            let raw: Vec<String> = LOG
                .lock()
                .unwrap()
                .drain(..)
                .map(|l| l.1)
                .filter(|l| l.starts_with("WM_INPUT"))
                .collect();
            let sum: i64 = raw
                .iter()
                .map(|l| {
                    l.split("dx=")
                        .nth(1)
                        .unwrap()
                        .split(' ')
                        .next()
                        .unwrap()
                        .parse::<i64>()
                        .unwrap()
                })
                .sum();
            println!(
                "  {hz}Hz: chamadas={} cruas={} soma={sum} p50={}us p99={}us max={}us",
                CALLS.load(SeqCst) - calls,
                raw.len(),
                took[500],
                took[990],
                took[999]
            );
        }
        MOUSE_SWALLOW.store(false, SeqCst);
    }

    /// Totais do gancho (posição menos cursor) e do Raw Input a partir do registro.
    fn totals(lines: &[String]) -> ((i64, i64), (i64, i64), usize, usize) {
        let num = |s: &str, tag: &str| -> i64 {
            s.split(tag)
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        let pair = |s: &str, tag: &str| -> (i64, i64) {
            let t = s.split(tag).nth(1).unwrap().split(')').next().unwrap();
            let mut n = t.split(',').map(|v| v.trim().parse::<i64>().unwrap());
            (n.next().unwrap(), n.next().unwrap())
        };
        let (mut hook, mut raw, mut nh, mut nr) = ((0, 0), (0, 0), 0, 0);
        for l in lines {
            if l.starts_with("gancho rato msg=0x200") {
                let (p, c) = (pair(l, "pt=("), pair(l, "cursor=("));
                hook.0 += p.0 - c.0;
                hook.1 += p.1 - c.1;
                nh += 1;
            } else if l.contains("rato fl=0x0") {
                raw.0 += num(l, "dx=");
                raw.1 += num(l, "dy=");
                nr += 1;
            }
        }
        (hook, raw, nh, nr)
    }

    fn paced(n: u32, hz: u32, mut f: impl FnMut(u32)) {
        let t0 = Instant::now();
        for i in 0..n {
            f(i);
            let next = t0 + Duration::from_micros(u64::from(i + 1) * 1_000_000 / u64::from(hz));
            while Instant::now() < next {
                std::hint::spin_loop();
            }
        }
    }

    fn click_order() {
        println!("== movimento pendente no Raw Input na hora do clique");
        MOUSE_SWALLOW.store(true, SeqCst);
        for buffered in [false, true] {
            BUFFER_IN_HOOK.store(buffered, SeqCst);
            for round in 0..4 {
                LOG.lock().unwrap().clear();
                paced(103 + round, 1000, |_| {
                    send(&[mouse(3, -2, 0, MOUSEEVENTF_MOVE, 0x99)]);
                });
                send(&[mouse(0, 0, 2, MOUSEEVENTF_XDOWN, 0x9A)]);
                let at_click: Vec<String> =
                    LOG.lock().unwrap().iter().map(|l| l.1.clone()).collect();
                send(&[mouse(0, 0, 2, MOUSEEVENTF_XUP, 0x9B)]);
                std::thread::sleep(Duration::from_millis(60));
                let after: Vec<String> = LOG.lock().unwrap().drain(..).map(|l| l.1).collect();
                let (h, r, nh, nr) = totals(&at_click);
                let (_, r2, _, nr2) = totals(&after);
                println!(
                    "  fila_no_gancho={buffered}: enviado x={} | no clique: gancho {nh} eventos {h:?}, cru {nr} avisos {r:?} | depois: cru {nr2} avisos {r2:?}",
                    3 * (103 + round)
                );
            }
        }
        BUFFER_IN_HOOK.store(false, SeqCst);
        MOUSE_SWALLOW.store(false, SeqCst);
    }

    fn same_as_local() {
        println!("== soma do gancho comparada com o deslocamento que o ponteiro teria aqui");
        let steps = |i: u32| -> (i32, i32) {
            let k = (i / 25) % 4;
            let v = 1 + (i % 9) as i32;
            match k {
                0 => (v, 1),
                1 => (-v, 2),
                2 => (v, -1),
                _ => (-v, -2),
            }
        };
        for hz in [125u32, 1000] {
            let mut seen = Vec::new();
            for swallow in [false, true] {
                MOUSE_SWALLOW.store(swallow, SeqCst);
                unsafe { SetCursorPos(512, 384) };
                std::thread::sleep(Duration::from_millis(300));
                LOG.lock().unwrap().clear();
                let mut path = (0i64, 0i64);
                let mut last = cursor();
                paced(400, hz, |i| {
                    let (dx, dy) = steps(i);
                    send(&[mouse(dx, dy, 0, MOUSEEVENTF_MOVE, 0x99)]);
                    let c = cursor();
                    path.0 += i64::from((c.0 - last.0).abs());
                    path.1 += i64::from((c.1 - last.1).abs());
                    last = c;
                });
                std::thread::sleep(Duration::from_millis(60));
                let lines: Vec<String> = LOG.lock().unwrap().drain(..).map(|l| l.1).collect();
                let (h, r, nh, nr) = totals(&lines);
                let end = cursor();
                println!(
                    "  {hz}Hz consumir={swallow}: gancho {nh} eventos soma {h:?}; cru {nr} avisos soma {r:?}; ponteiro andou ({},{}) caminho {path:?}",
                    end.0 - 512,
                    end.1 - 384
                );
                seen.push(h);
            }
        }
        MOUSE_SWALLOW.store(false, SeqCst);
    }

    fn touch() {
        use windows_sys::Win32::UI::Input::Pointer::*;
        println!("== toque injetado");
        let t0 = Instant::now();
        unsafe {
            println!(
                "  iniciar={} err={}",
                InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE),
                GetLastError()
            );
            let mut c = POINTER_TOUCH_INFO::default();
            c.pointerInfo.pointerType = PT_TOUCH;
            c.pointerInfo.ptPixelLocation = POINT { x: 700, y: 500 };
            c.pressure = 512;
            c.touchMask = TOUCH_MASK_CONTACTAREA | TOUCH_MASK_PRESSURE;
            c.rcContact = RECT {
                left: 698,
                top: 498,
                right: 702,
                bottom: 502,
            };
            for fl in [
                POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
                POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
                POINTER_FLAG_UP,
            ] {
                c.pointerInfo.pointerFlags = fl;
                let r = InjectTouchInput(1, &c);
                println!("  toque fl={fl:#x} -> {r} err={}", GetLastError());
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        dump("toque", t0);
    }

    fn win_l(tid: u32) {
        println!("== Win+L");
        on_hook_thread(tid, desktop_events);
        for swallow in [true, false] {
            LOG.lock().unwrap().clear();
            KEY_SWALLOW.store(swallow, SeqCst);
            let t0 = Instant::now();
            for (sc, fl) in [(0x5Bu16, 1u32), (0x26, 0), (0x26, 2), (0x5B, 3)] {
                send(&[key(0, sc, fl | KEYEVENTF_SCANCODE, 0xD1)]);
            }
            std::thread::sleep(Duration::from_millis(2000));
            log(format!(
                "depois: {:?} {}",
                send(&[key(0xE8, 0, KEYEVENTF_KEYUP, 0)]),
                foreground()
            ));
            dump(&format!("consumir={swallow}"), t0);
            KEY_SWALLOW.store(false, SeqCst);
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--list") {
            return;
        }
        if args.iter().any(|a| a == "filho") {
            return child();
        }
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(120));
            println!("PRAZO");
            for (_, s) in LOG.lock().unwrap().iter() {
                println!("    {s}");
            }
            std::process::exit(3);
        });
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        register_class();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || hook_thread(tx, false));
        let tid = rx.recv().unwrap();
        println!("  {}", foreground());
        click_order();
        println!("== relógio de 250 ms sob 1000 Hz");
        on_hook_thread(tid, || unsafe {
            SetTimer(HWND_MSG.load(SeqCst) as HWND, 1, 250, None);
        });
        MOUSE_SWALLOW.store(true, SeqCst);
        paced(3000, 1000, |_| {
            send(&[mouse(1, 0, 0, MOUSEEVENTF_MOVE, 0x99)]);
        });
        println!(
            "  batidas={} maior intervalo={}ms",
            TICKS.load(SeqCst),
            TICK_MAX.load(SeqCst)
        );
        MOUSE_SWALLOW.store(false, SeqCst);
        LOG.lock().unwrap().clear();
        println!("== travas com Ctrl");
        for (name, seq) in [
            (
                "Ctrl+NumLock com E0",
                [(0x1Du16, 0u32), (0x45, 1), (0x45, 3), (0x1D, 2)],
            ),
            (
                "Ctrl+NumLock sem E0",
                [(0x1D, 0), (0x45, 0), (0x45, 2), (0x1D, 2)],
            ),
            (
                "Ctrl+ScrollLock",
                [(0x1D, 0), (0x46, 0), (0x46, 2), (0x1D, 2)],
            ),
            (
                "Alt+PrintScreen",
                [(0x38, 0), (0x37, 1), (0x37, 3), (0x38, 2)],
            ),
        ] {
            KEY_SWALLOW.store(true, SeqCst);
            let t0 = Instant::now();
            for (sc, fl) in seq {
                send(&[key(0, sc, fl | KEYEVENTF_SCANCODE, 0xC0)]);
            }
            dump(name, t0);
            KEY_SWALLOW.store(false, SeqCst);
        }
        println!("== desinstalar de outra thread");
        unhook_all();
        dump("resultado", Instant::now());
        send(&[
            key(0x7C, 0x64, KEYEVENTF_KEYUP, 1),
            mouse(1, 0, 0, MOUSEEVENTF_MOVE, 2),
        ]);
        dump("depois de desinstalar", Instant::now());
        println!("== janela média na frente, ponteiro sobre janela alta");
        window_in_front(true);
        let mut medium = Child::new(Some(WinMediumLabelSid));
        medium.ask("gancho");
        medium.ask("janela-direita");
        medium.ask("eu");
        medium.ask("log");
        LOG.lock().unwrap().clear();
        for (name, x, y) in [
            ("sobre a janela média", 700, 250),
            ("sobre a janela alta", 200, 250),
        ] {
            println!("  -- {name}");
            unsafe { SetCursorPos(x, y) };
            medium.ask("ultima");
            medium.ask("sonda-rato");
            println!("  filho aplica");
            medium.ask("clique");
            medium.ask("log");
            dump("janela alta", Instant::now());
            println!("  {}", foreground());
            for swallow in ["passar", "consumir"] {
                unsafe { SetCursorPos(x, y) };
                medium.ask(swallow);
                medium.ask("log");
                println!("  pai move, clica e rola ({swallow})");
                send(&[mouse(1, 0, 0, MOUSEEVENTF_MOVE, 0xB1)]);
                send(&[mouse(0, 0, 2, MOUSEEVENTF_XDOWN, 0xB2)]);
                send(&[mouse(0, 0, 2, MOUSEEVENTF_XUP, 0xB3)]);
                send(&[mouse(0, 0, 120, MOUSEEVENTF_WHEEL, 0xB4)]);
                send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0xB5)]);
                std::thread::sleep(Duration::from_millis(80));
                medium.ask("log");
                dump("janela alta", Instant::now());
                println!("  {}", foreground());
            }
            medium.ask("passar");
        }
        println!("== última entrada vista por processo médio com janela alta na frente");
        let h = window_in_front(true);
        let _ = h;
        medium.ask("ultima");
        std::thread::sleep(Duration::from_millis(100));
        send(&[key(0x7C, 0x64, KEYEVENTF_KEYUP, 0xB5)]);
        medium.ask("ultima");
        medium.kill();
        println!("FIM DO RECONHECIMENTO");
        std::process::exit(1);
    }
}
