use super::system::{self, Owned};
use super::*;
use crate::rules::{self, ANCESTOR_LIMIT};
use std::time::{Duration, Instant};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        System::{Com::*, Ole::*},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
mod protocol;
mod tray;
type Element = IUIAutomationElement;
struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
pub struct Ui<'a> {
    api: IUIAutomation,
    _com: Com,
    input: &'a mut Input,
    owner: Option<&'a Owned>,
}
struct Selection {
    button: Element,
    context: Element,
}
fn sleep() {
    std::thread::sleep(Duration::from_millis(50));
}
fn visible(w: HWND) -> bool {
    unsafe { IsWindowVisible(w) }.as_bool()
}
fn bounds(e: &Element) -> Result<RECT> {
    Ok(unsafe { e.CurrentBoundingRectangle()? })
}
fn nonempty(b: RECT) -> bool {
    b.right > b.left && b.bottom > b.top
}
fn contains(b: RECT, p: POINT) -> bool {
    p.x >= b.left && p.x <= b.right && p.y >= b.top && p.y <= b.bottom
}
fn name(e: &Element) -> Result<String> {
    Ok(unsafe { e.CurrentName()? }.to_string())
}
fn kind(e: &Element) -> Result<UIA_CONTROLTYPE_ID> {
    Ok(unsafe { e.CurrentControlType()? })
}
fn available(e: &Element) -> Result<bool> {
    Ok(!unsafe { e.CurrentIsOffscreen()? }.as_bool() && unsafe { e.CurrentIsEnabled()? }.as_bool())
}
fn re(pattern: &str, text: &str) -> bool {
    regex::RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .unwrap()
        .is_match(text)
}
fn type_name(t: UIA_CONTROLTYPE_ID) -> &'static str {
    for (id, label) in [
        (UIA_ButtonControlTypeId, "ControlType.Button"),
        (UIA_MenuItemControlTypeId, "ControlType.MenuItem"),
        (UIA_CustomControlTypeId, "ControlType.Custom"),
        (UIA_ToolBarControlTypeId, "ControlType.ToolBar"),
        (UIA_DocumentControlTypeId, "ControlType.Document"),
        (UIA_EditControlTypeId, "ControlType.Edit"),
    ] {
        if t == id {
            return label;
        }
    }
    "ControlType.Other"
}

impl<'a> Ui<'a> {
    pub fn new(input: &'a mut Input, owner: Option<&'a Owned>) -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let com = Com;
            Ok(Self {
                api: CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?,
                _com: com,
                input,
                owner,
            })
        }
    }
    fn check(&self) -> Result<()> {
        if let Some(p) = self.owner {
            p.check()?;
        }
        Ok(())
    }
    fn equal(&self, a: &Element, b: &Element) -> Result<bool> {
        Ok(unsafe { self.api.CompareElements(a, b)? }.as_bool())
    }
    fn root(&self, w: HWND) -> Result<Element> {
        Ok(unsafe { self.api.ElementFromHandle(w)? })
    }
    fn parent(&self, e: &Element) -> Result<Option<Element>> {
        match unsafe { self.api.RawViewWalker()?.GetParentElement(e) } {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.code() == windows::core::HRESULT(0x80040201u32 as i32) => Err(e.into()),
            Err(e) if e.code() == windows::core::HRESULT(0x80004003u32 as i32) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn nodes(&self, e: &Element, subtree: bool) -> Result<Vec<Element>> {
        unsafe {
            let condition = self.api.CreateTrueCondition()?;
            let rows = e.FindAll(
                if subtree {
                    TreeScope_Subtree
                } else {
                    TreeScope_Descendants
                },
                &condition,
            )?;
            let n = rows.Length()?;
            if n > 100000 {
                return fail("UIA subtree exceeded limit");
            }
            let mut values = Vec::new();
            for i in 0..n {
                values.push(rows.GetElement(i)?);
            }
            Ok(values)
        }
    }
    fn buttons(
        &self,
        windows: &[HWND],
        pattern: &str,
        t: UIA_CONTROLTYPE_ID,
        require_bounds: bool,
    ) -> Result<Element> {
        let mut rows = Vec::new();
        for w in windows {
            for e in self.nodes(&self.root(*w)?, false)? {
                if kind(&e)? != t
                    || unsafe { e.CurrentIsOffscreen()? }.as_bool()
                    || !re(pattern, &name(&e)?)
                    || (require_bounds && !nonempty(bounds(&e)?))
                {
                    continue;
                }
                if !self.any_equal(&rows, &e)? {
                    rows.push(e);
                }
            }
        }
        if rows.len() != 1 {
            return Err(Error::Count(rows.len(), String::new()));
        }
        Ok(rows.remove(0))
    }
    fn any_equal(&self, rows: &[Element], e: &Element) -> Result<bool> {
        for v in rows {
            if self.equal(v, e)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn within(&self, child: &Element, ancestor: &Element, root: &Element) -> Result<bool> {
        let mut node = Some(child.clone());
        for _ in 0..ANCESTOR_LIMIT {
            let Some(e) = node else { break };
            if self.equal(&e, ancestor)? {
                return Ok(true);
            }
            if self.equal(&e, root)? {
                break;
            }
            node = self.parent(&e)?;
        }
        Ok(false)
    }
    fn target_window(&self, e: &Element, pid: u32) -> Result<HWND> {
        self.check()?;
        let mut node = Some(e.clone());
        for _ in 0..ANCESTOR_LIMIT {
            let Some(e) = node else { break };
            let handle = unsafe { e.CurrentNativeWindowHandle()? };
            if !handle.0.is_null() {
                let w = unsafe { GetAncestor(handle, GA_ROOT) };
                if w.0.is_null() || !visible(w) {
                    return fail("Target root window is unavailable");
                }
                if system::window_pid(w) != pid {
                    return fail("Target root window belongs to another process");
                }
                return Ok(w);
            }
            node = self.parent(&e)?;
        }
        fail("Target root window is unavailable")
    }
    fn focus(&self, e: &Element, pid: u32) -> Result<HWND> {
        let w = self.target_window(e, pid)?;
        unsafe {
            let _ = SetForegroundWindow(w);
        }
        for _ in 0..20 {
            if unsafe { GetForegroundWindow() } == w {
                return Ok(w);
            }
            sleep();
        }
        fail("Target root window could not become foreground")
    }
    fn send(&mut self, down: INPUT, up: INPUT, stage: &'static str) -> Result<()> {
        self.check()?;
        self.input.mark(stage);
        let sent = unsafe { SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32) };
        if sent != 2 {
            unsafe {
                let _ = SendInput(&[up], std::mem::size_of::<INPUT>() as i32);
            }
            return fail("Native input result uncertain; refusing retry");
        }
        Ok(())
    }
    fn mouse(&mut self, right: bool, stage: &'static str) -> Result<()> {
        let make = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        self.send(
            make(if right {
                MOUSEEVENTF_RIGHTDOWN
            } else {
                MOUSEEVENTF_LEFTDOWN
            }),
            make(if right {
                MOUSEEVENTF_RIGHTUP
            } else {
                MOUSEEVENTF_LEFTUP
            }),
            stage,
        )
    }
    fn click(&mut self, e: &Element) -> Result<()> {
        if !available(e)? {
            return fail("Native target unavailable");
        }
        if let Ok(invoke) =
            unsafe { e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
        {
            self.check()?;
            self.input.mark(if self.input.stage.is_empty() {
                "uia-invoke"
            } else {
                self.input.stage
            });
            unsafe {
                invoke.Invoke()?;
            }
            return Ok(());
        }
        let b = bounds(e)?;
        if !nonempty(b) {
            return fail("No native target bounds");
        }
        let mut points = Vec::new();
        let mut suggested = POINT::default();
        let valid = unsafe { e.GetClickablePoint(&mut suggested)? };
        if valid.as_bool() && contains(b, suggested) {
            points.push(suggested)
        }
        points.extend(points_for(b));
        let mut chosen = None;
        for p in points {
            let hit = unsafe { self.api.ElementFromPoint(p)? };
            if self.within(&hit, e, &unsafe { self.api.GetRootElement()? })? {
                chosen = Some(p);
                break;
            }
        }
        let p = chosen.ok_or("Native control is occluded")?;
        self.check()?;
        unsafe {
            SetCursorPos(p.x, p.y)?;
        }
        let hit = unsafe { self.api.ElementFromPoint(p)? };
        if !self.within(&hit, e, &unsafe { self.api.GetRootElement()? })? || bounds(e)? != b {
            return fail("Native target changed before input");
        }
        self.mouse(false, "native-pointer")
    }
    fn runtime_id(e: &Element) -> Result<Vec<i32>> {
        unsafe {
            let a = e.GetRuntimeId()?;
            let result = (|| {
                let low = SafeArrayGetLBound(a, 1)?;
                let high = SafeArrayGetUBound(a, 1)?;
                if high - low > 1024 {
                    return fail("Invalid UIA runtime identity");
                }
                let mut out = Vec::new();
                for i in low..=high {
                    let mut v = 0i32;
                    SafeArrayGetElement(a, &i, (&mut v as *mut i32).cast())?;
                    out.push(v);
                }
                Ok(out)
            })();
            SafeArrayDestroy(a)?;
            result
        }
    }
    fn dialog_info(&self, windows: &[HWND]) -> Result<Value> {
        let mut out = Vec::new();
        for w in windows {
            let mut buttons = Vec::new();
            for e in self.nodes(&self.root(*w)?, false)? {
                let t = kind(&e)?;
                if t != UIA_ButtonControlTypeId && t != UIA_MenuItemControlTypeId {
                    continue;
                }
                let label = name(&e)?.trim().replace('&', "");
                let k = if re("^(OK|确定)$", &label) {
                    "ok"
                } else if re("^(Yes|是)$", &label) {
                    "yes"
                } else if re("^(Cancel|取消)$", &label) {
                    "cancel"
                } else if re("^(Disconnect|断开)$", &label) {
                    "disconnect"
                } else if re("^(Exit|退出)$", &label) {
                    "exit"
                } else if rules::open_label(&label) {
                    "protocol-open"
                } else {
                    "other"
                };
                buttons.push(json!({"kind":k,"type":type_name(t),"enabled":unsafe{e.CurrentIsEnabled()?}.as_bool(),"offscreen":unsafe{e.CurrentIsOffscreen()?}.as_bool(),"runtimeId":Self::runtime_id(&e)?}));
            }
            out.push(
                json!({"windowClass":system::class(*w),"visible":visible(*w),"buttons":buttons}),
            );
        }
        Ok(json!(out))
    }
    pub fn dispatch(&mut self, op: &str, args: &[String]) -> Result<Value> {
        let arg = |i: usize| {
            args.get(i)
                .map(String::as_str)
                .ok_or_else(|| Error::from("Missing native test argument"))
        };
        if op == "tray-info" {
            return self.tray_info();
        }
        if op == "tray-present" {
            return Ok(json!(self.tray_present()?));
        }
        let owner = self.owner.ok_or("Owned process required")?;
        owner.check()?;
        let pid = owner.pid;
        let windows = system::windows(pid)?;
        let own = windows
            .iter()
            .copied()
            .filter(|w| system::title(*w) == "mcp-proxy")
            .collect::<Vec<_>>();
        let unique = || {
            if own.len() != 1 {
                Err(Error::from("GUI window is not unique"))
            } else {
                Ok(own[0])
            }
        };
        match op {
            "gui-owned" => {
                let mut out = Vec::new();
                for w in own {
                    out.push(owner.info(w)?);
                }
                return Ok(json!(out));
            }
            "window" => return owner.info(unique()?),
            "close-window" => unsafe {
                PostMessageW(Some(unique()?), WM_CLOSE, WPARAM(0), LPARAM(0))?;
            },
            "confirm-protocol" => {
                let sel = self.protocol(&windows, arg(0)?)?;
                self.confirm_protocol(&sel.button, pid)?;
            }
            "protocol-prompt" => {
                return match self.protocol(&windows, arg(0)?) {
                    Ok(_) => Ok(json!(true)),
                    Err(Error::Count(0, _)) => Ok(json!(false)),
                    Err(e) => Err(e),
                }
            }
            "protocol-document-guard" => {
                let e =
                    self.buttons(&windows, "^Open mcp-proxy$", UIA_ButtonControlTypeId, false)?;
                let mut node = Some(e);
                let mut depth = None;
                for i in 0..128 {
                    let Some(e) = node else { break };
                    if kind(&e)? == UIA_DocumentControlTypeId {
                        depth = Some(i);
                        break;
                    }
                    node = self.parent(&e)?;
                }
                let depth = depth
                    .filter(|v| *v > ANCESTOR_LIMIT)
                    .ok_or("HTML fixture did not exercise the ancestor depth limit")?;
                match self.protocol(&windows, arg(0)?) {
                    Err(Error::Count(0, _)) => {
                        return Ok(
                            json!({"rejected":true,"documentDepth":depth,"ancestorLimit":ANCESTOR_LIMIT}),
                        )
                    }
                    Err(e) => return Err(e),
                    Ok(_) => {
                        return fail("Protocol locator accepted a webpage confirmation fixture")
                    }
                }
            }
            "screenshot-protocol" => {
                self.safe_capture(&self.protocol(&windows, arg(0)?)?, pid, arg(1)?)?;
                return Ok(json!({"captured":true}));
            }
            "confirm-ca" => {
                let mut dialogs = Vec::new();
                for w in &windows {
                    if self.nodes(&self.root(*w)?, false)?.iter().any(|e| {
                        name(e).is_ok_and(|n| n.contains("MCP Proxy Project Development CA"))
                    }) {
                        dialogs.push(*w);
                    }
                }
                if dialogs.len() != 1 {
                    return fail("Owned test CA warning not found");
                }
                let e = self.buttons(
                    &dialogs,
                    r"^(Yes|是|是\(Y\)|是\(&Y\))$",
                    UIA_ButtonControlTypeId,
                    false,
                )?;
                self.focus(&e, pid)?;
                self.click(&e)?;
            }
            "disconnect" | "show-mcps" | "show-connections" => {
                let pattern = match op {
                    "disconnect" => "^(Disconnect|断开)$",
                    "show-mcps" => "^(Local MCPs|本地 MCP)$",
                    _ => "^(DSH connections|DSH 连接)$",
                };
                let e = self.buttons(&[unique()?], pattern, UIA_ButtonControlTypeId, false)?;
                self.focus(&e, pid)?;
                self.click(&e)?;
            }
            "gui-connected" => {
                let names = self
                    .nodes(&self.root(unique()?)?, false)?
                    .iter()
                    .map(name)
                    .collect::<Result<Vec<_>>>()?;
                return Ok(
                    json!({"originVisible":names.iter().any(|n|n.contains(arg(0).unwrap_or("\0"))),"serviceVisible":names.iter().any(|n|n=="files"),"connectedVisible":names.iter().any(|n|n=="Connected"||n=="已连接")}),
                );
            }
            "screenshot" => {
                let w = unique()?;
                if !visible(w) {
                    return fail("Owned GUI not visible");
                }
                super::capture::capture(w, arg(0)?, None)?;
                return Ok(json!({"captured":true}));
            }
            "confirm-disconnect" => {
                let e = self.buttons(&windows, "^(OK|确定)$", UIA_ButtonControlTypeId, false)?;
                self.input.stage = "disconnect-consent";
                self.click(&e)?;
            }
            "gui-dialog-info" => return self.dialog_info(&windows),
            "tray-hit-guard" => {
                let e = self.tray()?;
                self.occlusion_guard(&e)?;
                return Ok(json!({"occlusionRefused":true}));
            }
            "tray-click" => {
                let e = self.tray()?;
                self.click_notification(&e, false)?;
            }
            "tray-exit" => {
                let e = self.tray()?;
                self.click_notification(&e, true)?;
                self.input.stage = "exit-menu-discovery";
                let e = self.exit_menu(pid)?;
                self.input.stage = "exit-menu-selection";
                self.click(&e)?;
            }
            "focus-browser" => {
                let roots = windows
                    .iter()
                    .copied()
                    .filter(|w| visible(*w) && system::class(*w) == "Chrome_WidgetWin_1")
                    .collect::<Vec<_>>();
                if roots.len() != 1 {
                    return fail("Owned browser window is not unique");
                }
                self.focus(&self.root(roots[0])?, pid)?;
            }
            "close-browser" => {
                for w in windows {
                    owner.check()?;
                    unsafe {
                        PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0))?;
                    }
                }
            }
            _ => return fail("Unknown native test operation"),
        }
        Ok(json!({"ok":true}))
    }
}
fn points_for(b: RECT) -> Vec<POINT> {
    let mut out = Vec::new();
    for y in [0.5, 0.25, 0.75] {
        for x in [0.5, 0.25, 0.75] {
            out.push(POINT {
                x: (b.left as f64 + (b.right - b.left) as f64 * x).floor() as i32,
                y: (b.top as f64 + (b.bottom - b.top) as f64 * y).floor() as i32,
            });
        }
    }
    out
}
fn text_kind(s: &str) -> &'static str {
    if s.trim().is_empty() {
        "empty"
    } else if rules::tray_label(s) {
        "test-icon"
    } else if s.to_ascii_lowercase().contains("mcp-proxy") {
        "contains-brand"
    } else if s.trim().eq_ignore_ascii_case("Electron") {
        "electron"
    } else {
        "other"
    }
}

/// A real Win32/UIA fixture. It creates and captures only its own synthetic window;
/// it never dispatches consent, touches Explorer or changes certificate/URI state.
unsafe extern "system" fn fixture_proc(_w: HWND, m: u32, _a: WPARAM, _b: LPARAM) -> isize {
    if m == WM_INITDIALOG {
        1
    } else {
        0
    }
}
pub fn fixture_host() -> Result<Value> {
    use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _apartment = Com;
            let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
            let mut template = vec![0u32; 128];
            let header = DLGTEMPLATE {
                style: (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0,
                dwExtendedStyle: WS_EX_TOOLWINDOW.0,
                cdit: 0,
                x: 40,
                y: 40,
                cx: 270,
                cy: 120,
            };
            std::ptr::write_unaligned(template.as_mut_ptr().cast::<DLGTEMPLATE>(), header);
            let tail = [vec![0u16, 0u16], wide("mcp-proxy")].concat();
            std::ptr::copy_nonoverlapping(
                tail.as_ptr().cast::<u8>(),
                template
                    .as_mut_ptr()
                    .cast::<u8>()
                    .add(std::mem::size_of::<DLGTEMPLATE>()),
                tail.len() * 2,
            );
            let window = CreateDialogIndirectParamW(
                Some(instance.into()),
                template.as_ptr().cast(),
                None,
                Some(fixture_proc),
                LPARAM(0),
            )?;
            let made = (|| -> Result<()> {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("https://fixture.invalid wants to open mcp-proxy"),
                    WS_CHILD | WS_VISIBLE,
                    10,
                    30,
                    380,
                    25,
                    Some(window),
                    Some(HMENU(100usize as *mut _)),
                    None,
                    None,
                )?;
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("BUTTON"),
                    w!("Open mcp-proxy"),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    20,
                    80,
                    150,
                    35,
                    Some(window),
                    Some(HMENU(101usize as *mut _)),
                    None,
                    None,
                )?;
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("BUTTON"),
                    w!("Cancel"),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    190,
                    80,
                    120,
                    35,
                    Some(window),
                    Some(HMENU(102usize as *mut _)),
                    None,
                    None,
                )?;
                send.send((window.0 as usize, GetCurrentThreadId()))
                    .map_err(|_| Error::from("Fixture receiver closed"))?;
                let mut message = MSG::default();
                loop {
                    let code = GetMessageW(&mut message, None, 0, 0).0;
                    if code == 0 {
                        break;
                    }
                    if code < 0 {
                        return fail("Fixture message loop failed");
                    }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                Ok(())
            })();
            let destroyed = DestroyWindow(window);
            made?;
            destroyed?;
            Ok(())
        }
    });
    let (raw, tid) = receive
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| Error::from("Native fixture unavailable"))?;
    let w = HWND(raw as *mut _);
    let owned = Owned::query(unsafe { GetCurrentProcessId() }, false)?;
    println!("{}", owned.info(w)?);
    use std::io::Read;
    let mut stop = [0u8; 1];
    let stopped = std::io::stdin().read(&mut stop);
    unsafe {
        PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0))?;
    }
    worker
        .join()
        .map_err(|_| Error::from("Fixture thread failed"))??;
    stopped?;
    Ok(json!({"stopped":true}))
}

/// Cross-process UIA fixture, matching the real browser/helper topology.
pub fn self_fixture(filename: &str, input: &mut Input) -> Result<Value> {
    use std::{
        io::BufRead,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let mut child = Command::new(std::env::current_exe()?)
        .arg("fixture-window")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()?;
    let mut output = child.stdout.take().map(std::io::BufReader::new);
    let result = (|| {
        let mut line = String::new();
        output
            .as_mut()
            .ok_or("Fixture output unavailable")?
            .read_line(&mut line)?;
        let info: Value =
            serde_json::from_str(&line).map_err(|_| Error::from("Invalid fixture identity"))?;
        if info["pid"].as_u64() != Some(child.id() as u64) {
            return fail("Fixture PID mismatch");
        }
        let owned = Owned::open(
            &child.id().to_string(),
            info["started"]
                .as_str()
                .ok_or("Missing fixture creation identity")?,
            false,
        )?;
        let raw = info["handle"]
            .as_str()
            .ok_or("Fixture handle unavailable")?
            .parse::<usize>()
            .map_err(|_| Error::from("Invalid fixture handle"))?;
        let w = HWND(raw as *mut _);
        let ui = Ui::new(input, Some(&owned))?;
        let selection = ui.protocol(&[w], "https://fixture.invalid")?;
        if ui.target_window(&selection.button, owned.pid)? != w {
            return fail("Fixture ownership mismatch");
        }
        match ui.safe_capture(&selection, owned.pid, filename) {
            Err(Error::Message(message)) if message == "Refusing entire browser screenshot" => {}
            _ => return fail("Full-window protocol screenshot guard failed"),
        }
        super::capture::capture(w, filename, None)?;
        Ok(
            json!({"nativeProtocolFound":true,"ownedRoot":true,"fullWindowCaptureRefused":true,"captured":true,"inputDispatched":false}),
        )
    })();
    drop(child.stdin.take());
    let deadline = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return fail("Fixture host failed");
            }
            break;
        }
        if deadline.elapsed() > Duration::from_secs(5) {
            child.kill()?;
            child.wait()?;
            return fail("Fixture did not stop cleanly");
        }
        sleep();
    }
    result
}
