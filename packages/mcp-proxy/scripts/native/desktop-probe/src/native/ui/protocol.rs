use super::*;
impl<'a> Ui<'a> {
    pub(super) fn protocol_context(
        &self,
        button: &Element,
        window: &Element,
        authority: &str,
    ) -> Result<std::result::Result<Element, String>> {
        let mut node = Some(button.clone());
        let desktop = unsafe { self.api.GetRootElement()? };
        let mut rooted = false;
        for _ in 0..ANCESTOR_LIMIT {
            let Some(e) = node else { break };
            if kind(&e)? == UIA_DocumentControlTypeId {
                return Ok(Err("web-document-ancestor".into()));
            }
            if self.equal(&e, window)? {
                rooted = true;
                break;
            }
            if self.equal(&e, &desktop)? {
                break;
            }
            node = self.parent(&e)?;
        }
        if !rooted {
            return Ok(Err("native-root-not-reached".into()));
        }
        let mut reason = "context-unavailable".to_owned();
        let mut node = self.parent(button)?;
        for _ in 0..ANCESTOR_LIMIT {
            let Some(e) = node else { break };
            if kind(&e)? == UIA_DocumentControlTypeId || self.equal(&e, &desktop)? {
                break;
            }
            let (mut brand, mut origin) = (false, false);
            let mut cancel = Vec::new();
            for item in self.nodes(&e, true)? {
                if kind(&item)? == UIA_DocumentControlTypeId
                    || unsafe { item.CurrentClassName()? }
                        .to_string()
                        .to_ascii_lowercase()
                        .contains("omnibox")
                {
                    return Ok(Err(reason));
                }
                if unsafe { item.CurrentIsOffscreen()? }.as_bool() {
                    continue;
                }
                let text = name(&item)?;
                brand |= rules::brand(&text);
                origin |= rules::origin_in(&text, authority);
                if kind(&item)? == UIA_ButtonControlTypeId
                    && re("^(Cancel|取消)$", &text)
                    && !self.any_equal(&cancel, &item)?
                {
                    cancel.push(item);
                }
            }
            if brand && origin && cancel.len() == 1 {
                return Ok(Ok(e));
            }
            if brand && cancel.len() == 1 {
                reason = "origin-missing".into()
            } else if origin && cancel.len() == 1 {
                reason = "app-label-missing".into()
            } else if brand && origin {
                reason = format!("cancel-count-{}", cancel.len())
            }
            if self.equal(&e, window)? {
                break;
            }
            node = self.parent(&e)?;
        }
        Ok(Err(reason))
    }
    pub(super) fn protocol(&self, windows: &[HWND], origin: &str) -> Result<Selection> {
        let authority = rules::authority(origin)?;
        let mut found: Vec<Selection> = Vec::new();
        let mut reasons = std::collections::BTreeSet::new();
        for w in windows.iter().copied().filter(|w| visible(*w)) {
            let root = self.root(w)?;
            for e in self.nodes(&root, false)? {
                if kind(&e)? != UIA_ButtonControlTypeId
                    || unsafe { e.CurrentIsOffscreen()? }.as_bool()
                    || !rules::open_label(&name(&e)?)
                {
                    continue;
                }
                match self.protocol_context(&e, &root, &authority)? {
                    Ok(context) => {
                        let mut duplicate = false;
                        for f in &found {
                            duplicate |= self.equal(&f.button, &e)?;
                        }
                        if !duplicate {
                            found.push(Selection { button: e, context });
                        }
                    }
                    Err(reason) => {
                        reasons.insert(reason);
                    }
                }
            }
        }
        if found.len() != 1 {
            return Err(Error::Count(
                found.len(),
                format!(
                    "protocol={}",
                    if reasons.is_empty() {
                        "candidate-label-missing".into()
                    } else {
                        reasons.into_iter().collect::<Vec<_>>().join(",")
                    }
                ),
            ));
        }
        Ok(found.remove(0))
    }
    pub(super) fn confirm_protocol(&mut self, target: &Element, pid: u32) -> Result<()> {
        if !available(target)? {
            return fail("Protocol button is not available");
        }
        let w = self.focus(target, pid)?;
        unsafe {
            target.SetFocus()?;
        }
        for _ in 0..20 {
            if unsafe { target.CurrentHasKeyboardFocus()? }.as_bool()
                && self.equal(&unsafe { self.api.GetFocusedElement()? }, target)?
            {
                let b = bounds(target)?;
                let stable = Instant::now();
                let quiet = 1000u64.max(unsafe { GetDoubleClickTime() } as u64 + 100);
                while stable.elapsed().as_millis() < (quiet as u128) {
                    sleep();
                    if unsafe { GetForegroundWindow() } != w
                        || !unsafe { target.CurrentHasKeyboardFocus()? }.as_bool()
                        || !self.equal(&unsafe { self.api.GetFocusedElement()? }, target)?
                        || bounds(target)? != b
                        || !available(target)?
                    {
                        return fail("Protocol focus or bounds changed before consent");
                    }
                }
                self.target_window(target, pid)?;
                let make = |flags| INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_SPACE,
                            dwFlags: flags,
                            ..Default::default()
                        },
                    },
                };
                return self.send(
                    make(KEYBD_EVENT_FLAGS(0)),
                    make(KEYEVENTF_KEYUP),
                    "protocol-consent",
                );
            }
            sleep();
        }
        fail("Protocol button did not acquire keyboard focus")
    }
    pub(super) fn safe_capture(&self, sel: &Selection, pid: u32, file: &str) -> Result<()> {
        let w = self.target_window(&sel.button, pid)?;
        let mut root = RECT::default();
        unsafe {
            GetWindowRect(w, &mut root)?;
        }
        let b = bounds(&sel.context)?;
        if b.right - b.left >= root.right - root.left || b.bottom - b.top >= root.bottom - root.top
        {
            return fail("Refusing entire browser screenshot");
        }
        let mut bars = 0;
        for e in self.nodes(&self.root(w)?, false)? {
            if kind(&e)? == UIA_EditControlTypeId
                && unsafe { e.CurrentClassName()? }
                    .to_string()
                    .to_ascii_lowercase()
                    .contains("omnibox")
            {
                bars += 1;
                let a = bounds(&e)?;
                if b.left < a.right && b.right > a.left && b.top < a.bottom && b.bottom > a.top {
                    return fail("Address bar exclusion could not be verified");
                }
            }
        }
        if bars == 0 {
            return fail("Address bar exclusion could not be verified");
        }
        for e in self.nodes(&sel.context, true)? {
            let mut text = name(&e)?;
            if let Ok(v) =
                unsafe { e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            {
                text.push_str(&unsafe { v.CurrentValue()? }.to_string());
            }
            if rules::sensitive(&text) {
                return fail("Protocol window contains sensitive text; capture refused");
            }
        }
        self.check()?;
        super::capture::capture(w, file, Some(b))
    }
}
