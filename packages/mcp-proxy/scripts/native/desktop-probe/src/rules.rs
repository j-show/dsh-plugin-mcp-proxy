pub const ANCESTOR_LIMIT: usize = 32;
pub fn brand(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    s.match_indices("mcp-proxy").any(|(at, _)| {
        let boundary = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        if s[..at].chars().next_back().is_some_and(boundary) {
            return false;
        }
        let mut end = at + 9;
        if s[end..].starts_with(".exe") {
            end += 4;
        }
        match s[end..].chars().next() {
            Some('.') => s[end + 1..].chars().next().is_none_or(char::is_whitespace),
            Some(c) => !boundary(c),
            None => true,
        }
    })
}
pub fn tray_label(s: &str) -> bool {
    ["mcp-proxy", "mcp-proxy.exe"]
        .iter()
        .any(|v| s.trim().eq_ignore_ascii_case(v))
}
pub fn open_label(text: &str) -> bool {
    let text = text.trim();
    let tail = if text.to_ascii_lowercase().starts_with("open") {
        &text[4..]
    } else if let Some(v) = text.strip_prefix("打开") {
        v
    } else {
        return false;
    };
    let tail = tail.trim_matches(|c: char| " \"“”「」?？".contains(c) || c.is_whitespace());
    tail.is_empty() || tray_label(tail)
}
pub fn authority(origin: &str) -> Result<String, String> {
    let u = url::Url::parse(origin).map_err(|_| "Invalid expected protocol origin")?;
    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.origin().ascii_serialization() != origin
    {
        return Err("Invalid expected protocol origin".into());
    }
    Ok(origin[8..].to_owned())
}
pub fn origin_in(text: &str, authority: &str) -> bool {
    let (text, authority) = (text.to_ascii_lowercase(), authority.to_ascii_lowercase());
    let word = |c: char| c.is_ascii_alphanumeric() || "_.:@-".contains(c);
    text.match_indices(&authority).any(|(i, _)| {
        text[..i].chars().next_back().is_none_or(|c| !word(c))
            && text[i + authority.len()..]
                .chars()
                .next()
                .is_none_or(|c| !word(c))
    })
}
pub fn sensitive(text: &str) -> bool {
    regex::Regex::new(r"(?i)token=|mcp-proxy://associate/|BEGIN .*PRIVATE KEY|[A-Za-z0-9_-]{43,}")
        .unwrap()
        .is_match(text)
}
pub fn tick_string(filetime: u64) -> String {
    (filetime + 504_911_232_000_000_000).to_string()
}
pub fn wait_alive(status: u32) -> Result<bool, String> {
    match status {
        0 => Ok(false),
        258 => Ok(true),
        _ => Err("Process wait failed; exit is unverified".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wait_failures_never_prove_exit() {
        assert_eq!(wait_alive(0).unwrap(), false);
        assert_eq!(wait_alive(258).unwrap(), true);
        assert!(wait_alive(u32::MAX).is_err());
        assert!(wait_alive(128).is_err());
    }
    #[test]
    fn exact_brand_boundaries() {
        for s in [
            "Open mcp-proxy?",
            "This site is trying to open mcp-proxy.exe.",
            "打开 mcp-proxy。",
            "mcp-proxy. Another sentence.",
        ] {
            assert!(brand(s), "{s}");
        }
        for s in [
            "not-mcp-proxy",
            "not.mcp-proxy",
            "prefixmcp-proxy",
            "mcp-proxy-evil",
            "mcp-proxy_foo",
            "mcp-proxy.foo",
            "mcp-proxy.exe.old",
            "mcp-proxy..bad",
        ] {
            assert!(!brand(s), "{s}");
        }
    }
    #[test]
    fn native_labels_and_authority() {
        assert!(open_label("打开 “mcp-proxy”？"));
        assert!(!open_label("Open mcp-proxy-evil"));
        assert_eq!(
            authority("https://localhost:3443").unwrap(),
            "localhost:3443"
        );
        for s in [
            "http://x",
            "https://u:p@x",
            "https://x/path",
            "https://x/",
            "https://x?q=1",
        ] {
            assert!(authority(s).is_err());
        }
        assert!(origin_in(
            "https://localhost:3443 wants to open",
            "localhost:3443"
        ));
        assert!(!origin_in("evil-localhost:3443", "localhost:3443"));
    }
    #[test]
    fn privacy_and_time_identity() {
        assert!(sensitive("token=secret"));
        assert!(sensitive(&"a".repeat(43)));
        assert!(!sensitive("mcp-proxy"));
        assert_eq!(tick_string(0), "504911232000000000");
    }
}
