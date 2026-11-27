use super::*;
use crate::process::SupervisorOwner;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    thread,
};

pub(super) fn connect(
    config: &Value,
    limit: usize,
    env: &BTreeMap<String, String>,
) -> Result<Transport, RuntimeError> {
    let mut command = Command::new(config["command"].as_str().ok_or(RuntimeError::Downstream)?);
    if let Some(args) = config["args"].as_array() {
        for arg in args {
            command.arg(arg.as_str().ok_or(RuntimeError::Downstream)?);
        }
    }
    command
        .env_clear()
        .envs(env)
        .current_dir(config["cwd"].as_str().ok_or(RuntimeError::Downstream)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(env) = config["env"].as_object() {
        for (key, value) in env {
            command.env(key, value.as_str().ok_or(RuntimeError::Downstream)?);
        }
    }
    SupervisorOwner::prepare(&mut command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000004);
    }
    let mut child = command.spawn().map_err(|_| RuntimeError::Downstream)?;
    let owner = Arc::new(match SupervisorOwner::attach(&child) {
        Ok(owner) => owner,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RuntimeError::Downstream);
        }
    });
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        // Assign the still-suspended process to its Job before any descendant can escape.
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtResumeProcess(process: windows_sys::Win32::Foundation::HANDLE) -> i32;
        }
        if unsafe { NtResumeProcess(child.as_raw_handle()) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RuntimeError::Downstream);
        }
    }
    let mut input = child.stdin.take().ok_or(RuntimeError::Downstream)?;
    let output = child.stdout.take().ok_or(RuntimeError::Downstream)?;
    let (send, mut outgoing) = mpsc::channel::<String>(128);
    let (incoming, inbound) = mpsc::channel(128);
    let stop = CancellationToken::new();
    let reader_stop = stop.clone();
    let reader_errors = incoming.clone();
    let reader = thread::spawn(move || {
        let mut reader = BufReader::new(output);
        loop {
            let mut frame = Vec::new();
            loop {
                let next = match reader.fill_buf() {
                    Ok(next) => next,
                    Err(_) => {
                        let _ = reader_errors.blocking_send(Err(RuntimeError::Downstream));
                        return;
                    }
                };
                if next.is_empty() {
                    let _ = reader_errors.blocking_send(Err(RuntimeError::Downstream));
                    return;
                }
                let count = next
                    .iter()
                    .position(|b| *b == b'\n')
                    .map(|n| n + 1)
                    .unwrap_or(next.len());
                if frame.len() + count > limit {
                    let _ = reader_errors.blocking_send(Err(RuntimeError::TooLarge));
                    return;
                }
                frame.extend_from_slice(&next[..count]);
                reader.consume(count);
                if frame.last() == Some(&b'\n') {
                    break;
                }
            }
            if reader_stop.is_cancelled() {
                return;
            }
            let frame = match String::from_utf8(frame) {
                Ok(frame) => frame,
                Err(_) => {
                    let _ = reader_errors.blocking_send(Err(RuntimeError::Downstream));
                    return;
                }
            };
            if frame.trim().is_empty() {
                continue;
            }
            if reader_errors.blocking_send(Ok(frame)).is_err() {
                return;
            }
        }
    });
    let writer_stop = stop.clone();
    let writer_errors = incoming;
    let acks = Arc::new(Acks::default());
    let writer_acks = acks.clone();
    let writer = thread::spawn(move || {
        while let Some(frame) = outgoing.blocking_recv() {
            if writer_stop.is_cancelled() || frame.is_empty() {
                break;
            }
            let failed = frame.len() > limit
                || input
                    .write_all(frame.as_bytes())
                    .and_then(|_| input.write_all(b"\n"))
                    .and_then(|_| input.flush())
                    .is_err();
            writer_acks.complete(
                &frame,
                if failed {
                    Err(RuntimeError::Downstream)
                } else {
                    Ok(())
                },
            );
            if failed {
                let _ = writer_errors.blocking_send(Err(RuntimeError::Downstream));
                break;
            }
        }
    });
    let worker_stop = stop.clone();
    let wake = send.clone();
    let worker_owner = owner.clone();
    let task = tokio::task::spawn_blocking(move || {
        let result = loop {
            match child.try_wait() {
                Ok(Some(_)) => break Ok(()),
                Err(_) => break Err(RuntimeError::Downstream),
                Ok(None) if worker_stop.is_cancelled() => {
                    break child
                        .kill()
                        .and_then(|_| child.wait())
                        .map(|_| ())
                        .map_err(|_| RuntimeError::Downstream);
                }
                _ => thread::sleep(Duration::from_millis(10)),
            }
        };
        worker_stop.cancel();
        let _ = wake.try_send(String::new());
        let drained = worker_owner
            .drain(Duration::ZERO)
            .map_err(|_| RuntimeError::Downstream);
        let writer = writer.join().map_err(|_| RuntimeError::Downstream);
        let reader = reader.join().map_err(|_| RuntimeError::Downstream);
        result.and(drained).and(writer).and(reader)
    });
    Ok(Transport {
        inbound,
        send,
        stop,
        task: Some(task),
        failure: None,
        owner: Some(owner),
        acks,
        version: Arc::new(RwLock::new(None)),
        tool_headers: Arc::new(RwLock::new(reqwest::header::HeaderMap::new())),
    })
}
