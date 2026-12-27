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

    pub fn main() {
        if std::env::args().any(|a| a == "--list") {
            return;
        }
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(150));
            println!("PRAZO");
            for (_, s) in LOG.lock().unwrap().iter() {
                println!("    {s}");
            }
            std::process::exit(3);
        });
        println!("dpi={}", unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        });
        environment();
        register_class();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || hook_thread(tx, true));
        let tid = rx.recv().unwrap();
        println!(
            "ganchos: {:#x} {:#x}",
            KHOOK.load(SeqCst),
            MHOOK.load(SeqCst)
        );
        basic();
        println!("== SendInput na thread dos ganchos");
        for swallow in [false, true] {
            KEY_SWALLOW.store(swallow, SeqCst);
            MOUSE_SWALLOW.store(swallow, SeqCst);
            let t0 = Instant::now();
            on_hook_thread(tid, own_thread);
            dump(&format!("consumir={swallow}"), t0);
        }
        KEY_SWALLOW.store(false, SeqCst);
        MOUSE_SWALLOW.store(false, SeqCst);
        edges();
        swap();
        hotkeys(tid);
        on_hook_thread(tid, unhook_all);
        absolute();
        on_hook_thread(tid, hook_again);
        desktop_switch(tid);
        focused_window(tid);
        timeout(tid);
        println!("FIM DO RECONHECIMENTO");
        std::process::exit(1);
    }
}
