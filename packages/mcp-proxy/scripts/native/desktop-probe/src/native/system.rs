use super::*;
use sha2::{Digest, Sha256};
use windows::Win32::{
    Foundation::*,
    System::{
        Diagnostics::ToolHelp::*, Registry::*, RemoteDesktop::*, StationsAndDesktops::*,
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};
pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
pub struct Owned {
    pub pid: u32,
    pub started: String,
    pub handle: Handle,
}
fn time(handle: HANDLE) -> Result<String> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe {
        GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user)?;
    }
    Ok(crate::rules::tick_string(
        ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64,
    ))
}
pub fn pid(s: &str) -> Result<u32> {
    s.parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| "Invalid process identity".into())
}
impl Owned {
    pub fn open(id: &str, started: &str, kill: bool) -> Result<Self> {
        let p = Self::query(pid(id)?, kill)?;
        if p.started != started {
            return fail("Process identity changed");
        }
        p.check()?;
        Ok(p)
    }
    pub fn query(pid: u32, kill: bool) -> Result<Self> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION
            | PROCESS_SYNCHRONIZE
            | if kill {
                PROCESS_TERMINATE
            } else {
                PROCESS_ACCESS_RIGHTS(0)
            };
        let handle = Handle(unsafe { OpenProcess(access, false, pid)? });
        let started = time(handle.0)?;
        Ok(Self {
            pid,
            started,
            handle,
        })
    }
    pub fn check(&self) -> Result<()> {
        if unsafe { WaitForSingleObject(self.handle.0, 0) } != WAIT_TIMEOUT {
            return fail("Owned process has exited");
        }
        if time(self.handle.0)? != self.started {
            return fail("Process identity changed");
        }
        Ok(())
    }
    pub fn image(&self) -> Result<String> {
        let mut buf = vec![0u16; 32768];
        let mut length = buf.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                self.handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut length,
            )?;
        }
        Ok(String::from_utf16_lossy(&buf[..length as usize]))
    }
    pub fn kill(&self) -> Result<()> {
        self.check()?;
        unsafe {
            TerminateProcess(self.handle.0, 1)?;
        }
        Ok(())
    }
    pub fn info(&self, w: HWND) -> Result<Value> {
        Ok(
            json!({"pid":self.pid,"started":self.started,"visible":unsafe{IsWindowVisible(w)}.as_bool(),"handle":(w.0 as usize).to_string(),"image":self.image()?,"owned":true}),
        )
    }
}
pub fn identity_value(s: &str) -> Result<Value> {
    match Owned::query(pid(s)?, false) {
        Ok(p) => match p.image() {
            Ok(image) => Ok(json!({"pid":p.pid,"started":p.started,"image":image})),
            Err(_) => Ok(Value::Null),
        },
        Err(Error::Api(e))
            if e.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) =>
        {
            Ok(Value::Null)
        }
        Err(e) => Err(e),
    }
}
pub fn alive(id: &str, started: &str) -> Result<bool> {
    match Owned::query(pid(id)?, false) {
        Ok(p) => {
            if p.started != started {
                return Ok(false);
            }
            crate::rules::wait_alive(unsafe { WaitForSingleObject(p.handle.0, 0) }.0)
                .map_err(Error::from)
        }
        Err(Error::Api(e))
            if e.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}
pub fn title(w: HWND) -> String {
    let mut b = vec![0u16; 1024];
    unsafe {
        GetWindowTextW(w, &mut b);
    }
    text(&b)
}
pub fn class(w: HWND) -> String {
    let mut b = vec![0u16; 256];
    unsafe {
        GetClassNameW(w, &mut b);
    }
    text(&b)
}
pub fn window_pid(w: HWND) -> u32 {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(w, Some(&mut id));
    }
    id
}
unsafe extern "system" fn enumerator(w: HWND, param: LPARAM) -> windows::core::BOOL {
    (*(param.0 as *mut Vec<HWND>)).push(w);
    windows::core::BOOL(1)
}
pub fn all_windows() -> Result<Vec<HWND>> {
    let mut rows = Vec::new();
    unsafe {
        EnumWindows(Some(enumerator), LPARAM(&mut rows as *mut _ as isize))?;
    }
    Ok(rows)
}
pub fn windows(pid: u32) -> Result<Vec<HWND>> {
    Ok(all_windows()?
        .into_iter()
        .filter(|w| window_pid(*w) == pid)
        .collect())
}
pub fn processes() -> Result<Vec<(u32, u32)>> {
    let snap = Handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? });
    let mut row = PROCESSENTRY32W::default();
    row.dwSize = std::mem::size_of_val(&row) as u32;
    let mut rows = Vec::new();
    unsafe {
        Process32FirstW(snap.0, &mut row)?;
        loop {
            rows.push((row.th32ProcessID, row.th32ParentProcessID));
            if Process32NextW(snap.0, &mut row).is_err() {
                break;
            }
        }
    }
    Ok(rows)
}
pub fn children(parent: &Owned) -> Result<Value> {
    parent.check()?;
    let rows = processes()?;
    let mut ids = std::collections::BTreeSet::from([parent.pid]);
    loop {
        let n = ids.len();
        for (id, pid) in &rows {
            if ids.contains(pid) {
                ids.insert(*id);
            }
        }
        if n == ids.len() {
            break;
        }
    }
    let mut found = Vec::new();
    for id in ids {
        match Owned::query(id, false) {
            Ok(p) => {
                if p.started >= parent.started {
                    found.push(json!({"pid":id,"started":p.started}));
                }
            }
            Err(Error::Api(e))
                if e.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(json!(found))
}
pub fn scope(op: &str, root: &str) -> Result<Value> {
    let root = std::path::absolute(root)?
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
        + "\\";
    let mut found = Vec::new();
    for (id, _) in processes()? {
        let Ok(p) = Owned::query(id, false) else {
            continue;
        };
        let Ok(image) = p.image() else { continue };
        if !image.to_ascii_lowercase().starts_with(&root) {
            continue;
        }
        if op == "scope-processes" {
            found.push(json!({"pid":id,"started":p.started}));
        } else if std::path::Path::new(&image)
            .file_name()
            .is_some_and(|v| v.eq_ignore_ascii_case("mcp-proxy.exe"))
        {
            for w in windows(id)? {
                if title(w) == "mcp-proxy" {
                    found.push(p.info(w)?);
                }
            }
        }
    }
    Ok(json!(found))
}
pub fn suspended_fixture(path: &str) -> Result<Value> {
    let path = std::path::absolute(path)?;
    if path.file_name().is_none_or(|v| v != "mcp-proxy.exe") {
        return fail("Invalid process-image fixture");
    }
    let path_w = wide(&path.to_string_lossy());
    let dir = wide(
        &path
            .parent()
            .ok_or("Invalid fixture directory")?
            .to_string_lossy(),
    );
    let mut startup = STARTUPINFOW::default();
    startup.cb = std::mem::size_of_val(&startup) as u32;
    let mut made = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PCWSTR(path_w.as_ptr()),
            None,
            None,
            None,
            false,
            CREATE_NO_WINDOW | CREATE_SUSPENDED,
            None,
            PCWSTR(dir.as_ptr()),
            &startup,
            &mut made,
        )?;
    }
    let process = Handle(made.hProcess);
    let _thread = Handle(made.hThread);
    let result = (|| {
        let p = Owned::query(made.dwProcessId, false)?;
        // Native module enumeration of a suspended loader is the fixture analogue,
        // never a source of process ownership or image paths.
        let modules = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, made.dwProcessId) };
        let missing = match modules {
            Ok(h) => {
                let _h = Handle(h);
                let mut m = MODULEENTRY32W::default();
                m.dwSize = std::mem::size_of_val(&m) as u32;
                unsafe { Module32FirstW(_h.0, &mut m) }.is_err()
            }
            Err(e) if e.code() == windows::core::HRESULT::from_win32(ERROR_PARTIAL_COPY.0) => true,
            Err(e) => return Err(e.into()),
        };
        Ok(
            json!({"pid":p.pid,"started":p.started,"mainModuleUnavailable":missing,"image":p.image()?}),
        )
    })();
    unsafe {
        TerminateProcess(process.0, 0)?;
        if WaitForSingleObject(process.0, 5000) != WAIT_OBJECT_0 {
            return fail("Suspended fixture did not stop");
        }
    }
    result
}

pub struct Key(pub HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
pub fn key(root: HKEY, name: &str, view: REG_SAM_FLAGS) -> Result<Option<Key>> {
    let mut k = HKEY::default();
    let result = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(wide(name).as_ptr()),
            None,
            KEY_READ | view,
            &mut k,
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    result.ok()?;
    Ok(Some(Key(k)))
}
pub fn value(k: &Key, name: &str) -> Result<Option<String>> {
    let n = wide(name);
    let mut bytes = 0;
    let result = unsafe {
        RegGetValueW(
            k.0,
            PCWSTR::null(),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    result.ok()?;
    if bytes > 65536 {
        return fail("Registry value too large");
    }
    let mut buf = vec![0u16; (bytes as usize + 1) / 2];
    unsafe {
        RegGetValueW(
            k.0,
            PCWSTR::null(),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()?;
    }
    Ok(Some(text(&buf)))
}
pub fn subkeys(k: &Key) -> Result<Vec<String>> {
    let mut rows = Vec::new();
    for i in 0..100000 {
        let mut b = vec![0u16; 16384];
        let mut n = b.len() as u32;
        let result = unsafe {
            RegEnumKeyExW(
                k.0,
                i,
                Some(PWSTR(b.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            )
        };
        if result == ERROR_NO_MORE_ITEMS {
            return Ok(rows);
        }
        result.ok()?;
        rows.push(String::from_utf16_lossy(&b[..n as usize]));
    }
    fail("Registry enumeration exceeded limit")
}
pub fn installer_info() -> Result<Value> {
    let mut rows = Vec::new();
    for (hive, scope) in [
        (HKEY_CURRENT_USER, "CurrentUser"),
        (HKEY_LOCAL_MACHINE, "LocalMachine"),
    ] {
        for (flag, view) in [
            (KEY_WOW64_32KEY, "Registry32"),
            (KEY_WOW64_64KEY, "Registry64"),
        ] {
            // 64-bit hosts use both registry views. On x86 Windows Registry64 is unavailable.
            if view == "Registry64"
                && cfg!(target_arch = "x86")
                && std::env::var_os("PROCESSOR_ARCHITEW6432").is_none()
            {
                continue;
            }
            if let Some(parent) = key(
                hive,
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
                flag,
            )? {
                for name in subkeys(&parent)? {
                    if let Some(k) = key(parent.0, &name, flag)? {
                        if !name.eq_ignore_ascii_case("mcp-proxy")
                            && !value(&k, "DisplayName")?
                                .is_some_and(|s| s.eq_ignore_ascii_case("mcp-proxy"))
                        {
                            continue;
                        }
                        rows.push(json!({"scope":scope,"view":view,"location":value(&k,"InstallLocation")?.unwrap_or_default(),"uninstall":value(&k,"UninstallString")?.unwrap_or_default()}));
                    }
                }
            }
        }
    }
    let run = match key(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Run",
        REG_SAM_FLAGS(0),
    )? {
        Some(k) => value(&k, "mcp-proxy")?.is_some(),
        None => false,
    };
    let app = key(
        HKEY_CURRENT_USER,
        r"Software\Classes\AppUserModelId\io.github.jshow.mcp-proxy",
        REG_SAM_FLAGS(0),
    )?
    .is_some();
    let command = match key(
        HKEY_CLASSES_ROOT,
        r"mcp-proxy\shell\open\command",
        REG_SAM_FLAGS(0),
    )? {
        Some(k) => value(&k, "")?.unwrap_or_default(),
        None => String::new(),
    };
    Ok(
        json!({"installations":rows,"run":run,"appId":app,"uriDigest":format!("{:X}",Sha256::digest(command.as_bytes()))}),
    )
}
fn desktop_name(d: HDESK) -> String {
    let mut b = vec![0u16; 128];
    let mut needed = 0;
    if unsafe {
        GetUserObjectInformationW(
            HANDLE(d.0),
            UOI_NAME,
            Some(b.as_mut_ptr().cast()),
            (b.len() * 2) as u32,
            Some(&mut needed),
        )
    }
    .is_ok()
    {
        text(&b)
    } else {
        "unavailable".into()
    }
}
pub fn preflight() -> Result<Value> {
    let d = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) };
    let input = match d {
        Ok(d) => {
            let name = desktop_name(d);
            unsafe {
                let _ = CloseDesktop(d);
            }
            name
        }
        Err(_) => "unavailable".into(),
    };
    let thread = desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId())? });
    let mut session = 0;
    unsafe {
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session)?;
    }
    let mut data = PWSTR::null();
    let mut bytes = 0;
    let state = if unsafe {
        WTSQuerySessionInformationW(None, session, WTSConnectState, &mut data, &mut bytes)
    }
    .is_ok()
    {
        let v = if bytes >= 4 {
            unsafe { *(data.0 as *const i32) }
        } else {
            -1
        };
        unsafe {
            WTSFreeMemory(data.0.cast());
        }
        match v {
            0 => "active".into(),
            4 => "disconnected".into(),
            -1 => "unavailable".into(),
            n => format!("state-{n}"),
        }
    } else {
        "unavailable".into()
    };
    let station = unsafe { GetProcessWindowStation()? };
    let mut flags = USEROBJECTFLAGS::default();
    let mut needed = 0;
    unsafe {
        GetUserObjectInformationW(
            HANDLE(station.0),
            UOI_FLAGS,
            Some((&mut flags as *mut USEROBJECTFLAGS).cast()),
            std::mem::size_of_val(&flags) as u32,
            Some(&mut needed),
        )?;
    }
    let station_visible = flags.dwFlags & 1 != 0;
    Ok(
        json!({"platform":"win32","interactive":station_visible&&session!=0&&state=="active"&&input!="unavailable"&&input==thread,
        "sessionState":state,"inputDesktop":input,"processDesktop":thread,"tray":unsafe{FindWindowW(windows::core::w!("Shell_TrayWnd"),PCWSTR::null())}.is_ok(),
        "uriOccupied":key(HKEY_CLASSES_ROOT,"mcp-proxy",REG_SAM_FLAGS(0))?.is_some()}),
    )
}
