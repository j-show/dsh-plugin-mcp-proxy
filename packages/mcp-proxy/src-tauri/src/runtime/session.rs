//! Enumerate live process groups inside an originally owned private Unix session.
use std::collections::BTreeSet;
#[cfg(target_os = "linux")]
pub(super) fn groups(session: i32) -> Result<BTreeSet<i32>, String> {
    let mut groups = BTreeSet::new();
    for entry in std::fs::read_dir("/proc").map_err(|_| "Cannot inspect owned session")? {
        let entry = entry.map_err(|_| "Cannot inspect owned session")?;
        if !entry
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let text = match std::fs::read_to_string(entry.path().join("stat")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("Cannot inspect owned session member".into()),
        };
        let fields = text
            .rsplit_once(") ")
            .ok_or("Invalid owned session member")?
            .1
            .split_whitespace()
            .collect::<Vec<_>>();
        if fields.get(3).and_then(|value| value.parse::<i32>().ok()) != Some(session)
            || fields.first() == Some(&"Z")
        {
            continue;
        }
        let group = fields
            .get(2)
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|group| *group > 1)
            .ok_or("Invalid owned session group")?;
        groups.insert(group);
        if groups.len() > 4096 {
            return Err("Owned session group limit exceeded".into());
        }
    }
    Ok(groups)
}
#[cfg(target_os = "macos")]
pub(super) fn groups(session: i32) -> Result<BTreeSet<i32>, String> {
    let bytes = unsafe { libc::proc_listpids(1, 0, std::ptr::null_mut(), 0) };
    if bytes <= 0 || bytes > 1048576 {
        return Err("Cannot enumerate owned session".into());
    }
    let mut pids = vec![0i32; bytes as usize / std::mem::size_of::<i32>() + 1024];
    let capacity = std::mem::size_of_val(pids.as_slice());
    let actual = unsafe { libc::proc_listpids(1, 0, pids.as_mut_ptr().cast(), capacity as i32) };
    if actual <= 0 || actual as usize >= capacity {
        return Err("Cannot enumerate complete owned session".into());
    }
    pids.truncate(actual as usize / std::mem::size_of::<i32>());
    let mut groups = BTreeSet::new();
    for pid in pids.into_iter().filter(|pid| *pid > 0) {
        let sid = unsafe { libc::getsid(pid) };
        if sid < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                continue;
            }
            return Err("Cannot inspect owned session identity".into());
        }
        if sid != session {
            continue;
        }
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let length = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                std::ptr::addr_of_mut!(info).cast(),
                std::mem::size_of_val(&info) as i32,
            )
        };
        if length != std::mem::size_of_val(&info) as i32 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                continue;
            }
            return Err("Cannot inspect owned session member".into());
        }
        if info.pbi_status != libc::SZOMB {
            let group = i32::try_from(info.pbi_pgid)
                .ok()
                .filter(|group| *group > 1)
                .ok_or("Invalid owned session group")?;
            groups.insert(group);
        }
        if groups.len() > 4096 {
            return Err("Owned session group limit exceeded".into());
        }
    }
    Ok(groups)
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn groups(_session: i32) -> Result<BTreeSet<i32>, String> {
    Err("Unsupported owned session host".into())
}
