use super::*;
impl<'a> Ui<'a> {
    pub(super) fn tray_windows(&self) -> Result<Vec<HWND>> {
        let shell = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())? };
        let pid = system::window_pid(shell);
        if pid == 0 {
            return fail("Notification area unavailable");
        }
        Ok(system::all_windows()?
            .into_iter()
            .filter(|w| {
                let c = system::class(*w);
                system::window_pid(*w) == pid
                    && visible(*w)
                    && (*w == shell
                        || c == "Shell_SecondaryTrayWnd"
                        || c == "NotifyIconOverflowWindow"
                        || c.contains("Overflow")
                        || c == "Xaml_WindowedPopupClass")
            })
            .collect())
    }
    pub(super) fn tray_icons(&self) -> Result<Vec<Element>> {
        let mut rows = Vec::new();
        for w in self.tray_windows()? {
            let generic = system::class(w) == "Xaml_WindowedPopupClass";
            for e in self.nodes(&self.root(w)?, false)? {
                if kind(&e)? != UIA_ButtonControlTypeId
                    || unsafe { e.CurrentIsOffscreen()? }.as_bool()
                {
                    continue;
                }
                if !rules::tray_label(&name(&e)?)
                    && !rules::tray_label(&unsafe { e.CurrentHelpText()? }.to_string())
                {
                    continue;
                }
                let id = unsafe { e.CurrentAutomationId()? }.to_string();
                if generic && id != "SystemTrayIcon" && id != "NotifyItemIcon" {
                    continue;
                }
                rows.push(e);
            }
        }
        Ok(rows)
    }
    pub(super) fn overflow_visible(&self) -> Result<bool> {
        for w in self.tray_windows()? {
            let c = system::class(w);
            if c.contains("Overflow") {
                return Ok(true);
            }
            if c == "Xaml_WindowedPopupClass" {
                for e in self.nodes(&self.root(w)?, false)? {
                    let id = unsafe { e.CurrentAutomationId()? }.to_string();
                    if kind(&e)? == UIA_ButtonControlTypeId
                        && !unsafe { e.CurrentIsOffscreen()? }.as_bool()
                        && (id == "SystemTrayIcon" || id == "NotifyItemIcon")
                    {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
    pub(super) fn opener(&self) -> Result<Option<Element>> {
        let (mut modern, mut old) = (Vec::new(), Vec::new());
        for w in self.tray_windows()? {
            for e in self.nodes(&self.root(w)?, false)? {
                if kind(&e)? != UIA_ButtonControlTypeId
                    || unsafe { e.CurrentIsOffscreen()? }.as_bool()
                {
                    continue;
                }
                if unsafe { e.CurrentAutomationId()? }.to_string() == "SystemTray.OverflowButton" {
                    modern.push(e)
                } else if re(
                    "hidden icons|hidden icon menu|显示隐藏|隐藏的图标|隐藏图标菜单",
                    &name(&e)?,
                ) {
                    old.push(e)
                }
            }
        }
        let mut rows = if modern.is_empty() { old } else { modern };
        if rows.len() > 1 {
            return fail("Notification overflow control is not unique");
        }
        Ok(rows.pop())
    }
    pub(super) fn expand(&mut self, e: &Element) -> Result<()> {
        self.click(e)?;
        for _ in 0..40 {
            if self.overflow_visible()? {
                return Ok(());
            }
            sleep();
        }
        fail("Notification overflow did not become visible")
    }
    pub(super) fn tray(&mut self) -> Result<Element> {
        let mut rows = self.tray_icons()?;
        if rows.len() > 1 {
            return fail("Notification icon is not unique");
        }
        if let Some(e) = rows.pop() {
            return Ok(e);
        }
        if !self.overflow_visible()? {
            let e = self
                .opener()?
                .ok_or("Notification overflow opener unavailable")?;
            self.expand(&e)?;
        }
        for _ in 0..40 {
            let mut rows = self.tray_icons()?;
            if rows.len() > 1 {
                return fail("Notification icon is not unique");
            }
            if let Some(e) = rows.pop() {
                return Ok(e);
            }
            sleep();
        }
        fail("Notification overflow opened but test icon unavailable")
    }
    pub(super) fn notification_root(&self, icon: &Element) -> Result<HWND> {
        let icons = self.tray_icons()?;
        if icons.len() != 1 || !self.equal(&icons[0], icon)? {
            return fail("Notification target identity changed");
        }
        let shell = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())? };
        let w = self.target_window(icon, system::window_pid(shell))?;
        if !self.tray_windows()?.contains(&w) {
            return fail("Notification root is outside the shell whitelist");
        }
        Ok(w)
    }
    pub(super) fn operable(e: &Element) -> Result<bool> {
        if unsafe { e.CurrentIsKeyboardFocusable()? }.as_bool() {
            return Ok(true);
        }
        for p in [
            UIA_InvokePatternId,
            UIA_SelectionItemPatternId,
            UIA_TogglePatternId,
            UIA_ExpandCollapsePatternId,
            UIA_ValuePatternId,
            UIA_RangeValuePatternId,
        ] {
            if unsafe { e.GetCurrentPattern(p) }.is_ok() {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(super) fn notification_point(
        &self,
        icon: &Element,
        w: HWND,
        b: RECT,
        p: POINT,
    ) -> Result<std::result::Result<(), &'static str>> {
        if !available(icon)? || bounds(icon)? != b || !contains(b, p) {
            return Ok(Err("target changed"));
        }
        if unsafe { GetAncestor(WindowFromPhysicalPoint(p), GA_ROOT) } != w {
            return Ok(Err("native window is occluded"));
        }
        let root = self.root(w)?;
        let hit = unsafe { self.api.ElementFromPoint(p)? };
        if !self.within(icon, &root, &root)?
            || (!self.within(&hit, icon, &root)? && !self.within(icon, &hit, &root)?)
        {
            return Ok(Err("UIA hit is outside verified notification ancestry"));
        }
        for peer in self.nodes(&root, false)? {
            if unsafe { peer.CurrentIsOffscreen()? }.as_bool()
                || !contains(bounds(&peer)?, p)
                || self.within(icon, &peer, &root)?
                || self.within(&peer, icon, &root)?
            {
                continue;
            }
            if Self::operable(&peer)? {
                return Ok(Err("another operable control overlaps"));
            }
        }
        Ok(Ok(()))
    }
    pub(super) fn click_notification(&mut self, icon: &Element, right: bool) -> Result<()> {
        let w = self.notification_root(icon)?;
        let b = bounds(icon)?;
        let mut chosen = None;
        let mut reason = "no interior point";
        for p in points_for(b) {
            match self.notification_point(icon, w, b, p)? {
                Ok(()) => {
                    chosen = Some(p);
                    break;
                }
                Err(e) => reason = e,
            }
        }
        let p =
            chosen.ok_or_else(|| Error::from(format!("Notification pointer refused: {reason}")))?;
        unsafe {
            SetPhysicalCursorPos(p.x, p.y)?;
        }
        let mut cursor = POINT::default();
        unsafe {
            GetPhysicalCursorPos(&mut cursor)?;
        }
        if cursor != p {
            return fail("Notification cursor did not reach its verified point");
        }
        if self.notification_root(icon)? != w || self.notification_point(icon, w, b, p)?.is_err() {
            return fail("Notification changed before input");
        }
        unsafe {
            GetPhysicalCursorPos(&mut cursor)?;
        }
        if cursor != p || unsafe { GetAncestor(WindowFromPhysicalPoint(cursor), GA_ROOT) } != w {
            return fail("Notification cursor/window changed before dispatch");
        }
        self.mouse(
            right,
            if right {
                "notification-right"
            } else {
                "notification-left"
            },
        )
    }
    pub(super) fn occlusion_guard(&self, icon: &Element) -> Result<()> {
        let w = self.notification_root(icon)?;
        let b = bounds(icon)?;
        let p = POINT {
            x: (b.left + b.right) / 2,
            y: (b.top + b.bottom) / 2,
        };
        if self.notification_point(icon, w, b, p)?.is_err() {
            return fail("Unoccluded notification guard point unavailable");
        }
        let blocker = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("BUTTON"),
                w!("MCP project pointer guard"),
                WS_POPUP | WS_VISIBLE,
                p.x - 8,
                p.y - 8,
                16,
                16,
                None,
                None,
                None,
                None,
            )?
        };
        let result = (|| {
            if unsafe { GetAncestor(WindowFromPhysicalPoint(p), GA_ROOT) } != blocker {
                return fail("Test blocker did not cover the verified point");
            }
            if self.notification_point(icon, w, b, p)? != Err("native window is occluded") {
                return fail("Notification guard accepted an occluding foreign window");
            }
            Ok(())
        })();
        unsafe {
            DestroyWindow(blocker)?;
        }
        result
    }
    pub(super) fn tray_present(&mut self) -> Result<bool> {
        if !self.tray_icons()?.is_empty() {
            return Ok(true);
        }
        if self.overflow_visible()? {
            return Ok(false);
        }
        let Some(e) = self.opener()? else {
            return Ok(false);
        };
        let result = (|| {
            self.expand(&e)?;
            Ok(!self.tray_icons()?.is_empty())
        })();
        if self.overflow_visible()? {
            self.click(&e)?;
        }
        for _ in 0..40 {
            if !self.overflow_visible()? {
                return result;
            }
            sleep();
        }
        fail("Test-opened notification overflow remained visible")
    }
    pub(super) fn exit_menu(&self, pid: u32) -> Result<Element> {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            let windows = system::windows(pid)?
                .into_iter()
                .filter(|w| visible(*w))
                .collect::<Vec<_>>();
            match self.buttons(&windows, "^(Exit|退出)$", UIA_MenuItemControlTypeId, true) {
                Ok(v) => return Ok(v),
                Err(Error::Count(0, _)) => {}
                Err(Error::Api(e)) if e.code().0 == 0x80040201u32 as i32 => {}
                Err(e) => return Err(e),
            }
            sleep();
        }
        fail("Owned tray Exit menu unavailable")
    }
    pub(super) fn tray_info(&self) -> Result<Value> {
        let mut out = Vec::new();
        for w in self.tray_windows()? {
            for e in self.nodes(&self.root(w)?, false)? {
                let t = kind(&e)?;
                if unsafe { e.CurrentIsOffscreen()? }.as_bool()
                    || ![
                        UIA_ButtonControlTypeId,
                        UIA_CustomControlTypeId,
                        UIA_ToolBarControlTypeId,
                    ]
                    .contains(&t)
                {
                    continue;
                }
                let id = unsafe { e.CurrentAutomationId()? }.to_string();
                let id = if re(r"\A[A-Za-z0-9_.-]{0,96}\z", &id) && !re("[A-Za-z0-9_-]{43,}", &id) {
                    id
                } else {
                    "redacted".into()
                };
                out.push(json!({"windowClass":system::class(w),"type":type_name(t),"automationId":id,"nameKind":text_kind(&name(&e)?),"helpKind":text_kind(&unsafe{e.CurrentHelpText()?}.to_string())}));
                if out.len() >= 80 {
                    return Ok(json!(out));
                }
            }
        }
        Ok(json!(out))
    }
}
