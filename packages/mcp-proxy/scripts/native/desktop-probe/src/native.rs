mod capture;
mod system;
mod trust;
mod ui;
use serde_json::{json, Value};
use std::fmt;
use windows::core::{PCWSTR, PWSTR};
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub enum Error {
    Message(String),
    Api(windows::core::Error),
    Io(std::io::Error),
    Count(usize, String),
}
impl From<windows::core::Error> for Error {
    fn from(v: windows::core::Error) -> Self {
        Self::Api(v)
    }
}
impl From<std::io::Error> for Error {
    fn from(v: std::io::Error) -> Self {
        Self::Io(v)
    }
}
impl From<String> for Error {
    fn from(v: String) -> Self {
        Self::Message(v)
    }
}
impl From<&str> for Error {
    fn from(v: &str) -> Self {
        Self::Message(v.into())
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message(v) => write!(f, "{v}"),
            Self::Api(e) => write!(f, "Native API error {:08x}", e.code().0),
            Self::Io(e) => write!(f, "Native filesystem error {:?}", e.kind()),
            Self::Count(n, s) => write!(f, "Expected one matching native control; found {n}; {s}"),
        }
    }
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn text(v: &[u16]) -> String {
    String::from_utf16_lossy(&v[..v.iter().position(|&c| c == 0).unwrap_or(v.len())])
}
pub fn fail<T>(s: &str) -> Result<T> {
    Err(s.into())
}
#[derive(Default)]
pub struct Input {
    pub attempted: bool,
    pub stage: &'static str,
}
impl Input {
    pub fn mark(&mut self, s: &'static str) {
        self.stage = s;
        self.attempted = true;
    }
}

fn dispatch(args: &[String], input: &mut Input) -> Result<Value> {
    let op = args
        .first()
        .ok_or("Missing native test operation")?
        .as_str();
    let arg = |i: usize| {
        args.get(i)
            .map(String::as_str)
            .ok_or_else(|| Error::from("Missing native test argument"))
    };
    match op {
        "preflight" => system::preflight(),
        "protect-state" => trust::protect(arg(1)?),
        "installer-info" => system::installer_info(),
        "identity" => system::identity_value(arg(1)?),
        "alive" => Ok(json!(system::alive(arg(1)?, arg(2)?)?)),
        "process-image-fixture" => system::suspended_fixture(arg(1)?),
        "uia-fixture" => ui::self_fixture(arg(1)?, input),
        "fixture-window" => ui::fixture_host(),
        "protocol-brand-fixture" => {
            let bytes = std::fs::read(arg(1)?)?;
            if bytes.len() > 4096 {
                return fail("Protocol text fixture too large");
            }
            let rows: Vec<String> = serde_json::from_slice(&bytes)
                .map_err(|_| Error::from("Invalid protocol fixture"))?;
            Ok(json!(rows
                .iter()
                .map(|s| crate::rules::brand(s))
                .collect::<Vec<_>>()))
        }
        "ca-add" | "ca-remove" => trust::certificate(op, arg(1)?),
        "certificate-fixture" => trust::fixture(arg(1)?),
        "gui" | "scope-processes" => system::scope(op, arg(1)?),
        "tray-info" | "tray-present" => ui::Ui::new(input, None)?.dispatch(op, &[]),
        _ => {
            let owned = system::Owned::open(arg(1)?, arg(2)?, op == "kill-owned")?;
            match op {
                "children" => system::children(&owned),
                "kill-owned" => {
                    owned.kill()?;
                    Ok(json!({"ok":true}))
                }
                _ => ui::Ui::new(input, Some(&owned))?.dispatch(op, &args[3..]),
            }
        }
    }
}
pub fn run() -> i32 {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware();
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut input = Input::default();
    match dispatch(&args, &mut input) {
        Ok(value) => {
            println!("{value}");
            0
        }
        Err(e) => {
            if input.attempted {
                eprintln!("Native desktop test: Exception: Native input result uncertain; refusing retry; stage={}",input.stage);
            } else {
                eprintln!("Native desktop test: {e}");
            }
            1
        }
    }
}
