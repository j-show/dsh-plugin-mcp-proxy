# Native local control

- Keep the fixed machine control address and legacy STATUS/MANAGE/STOP framing for qualified callers. Native host adoption also proves OS server PID, creation identity, image and user; a matching name or settings path alone cannot authorize control of legacy Node/unknown processes.
- Windows pipes are local-only with current-user/SYSTEM security and a lifetime machine mutex released on its acquiring thread. Unix retains the stable flock inode and validates private directory, owner, mode and socket identity. Resolve the required macOS /tmp OS alias; never retire a live/unknown socket.
- Reject individual Unix connections with missing or mismatched credentials and keep accepting peers. On macOS, only the process-info lookup can establish absence through `ESRCH`. Keep image and permission errors unverified until process absence is confirmed.
- Keep the machine lease until native runtime cleanup has actually succeeded, even if the listener fails. Close waits for handlers and preserves its task on timeout. Bound read, write, request count and handler waits.
- Irreversible/long-running management actions belong to the service's tracked task registry. Cancelling a request waiter must not replay its action or orphan its work; runtime shutdown cancels and joins the tracked work before closing this server.
- Tests use private pipe names or short, owned OS socket paths; never replace a personal machine endpoint or URI owner. Source portability is not native Mac/Linux acceptance.
