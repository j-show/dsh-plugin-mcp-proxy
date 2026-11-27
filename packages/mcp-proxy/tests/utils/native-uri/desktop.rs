//! Standalone native argv/environment recorder; never shipped with the product.
#![cfg_attr(windows, windows_subsystem = "windows")]
fn quote(value: &str) -> String {
    let mut result=String::from("\"");
    for ch in value.chars(){match ch{'"'=>result.push_str("\\\""),'\\'=>result.push_str("\\\\"),ch if ch.is_control()=>{use std::fmt::Write;write!(result,"\\u{:04x}",ch as u32).unwrap();},ch=>result.push(ch)}}
    result.push('"');result
}
fn main(){
    let args=std::env::args().skip(1).collect::<Vec<_>>();let index=args.iter().position(|arg|arg=="--config").unwrap();
    let optional=|name|std::env::var(name).map(|value|quote(&value)).unwrap_or_else(|_|"null".into());
    let body=format!("{{\"args\":[{}],\"home\":{},\"localAppData\":{},\"nodeMode\":{}}}",args.iter().map(|arg|quote(arg)).collect::<Vec<_>>().join(","),optional("DSH_HOME"),optional("LOCALAPPDATA"),optional("ELECTRON_RUN_AS_NODE"));
    std::fs::write(&args[index+1],body).unwrap();
}
