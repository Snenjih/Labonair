// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippet execution host contract.
//!
//! The Snippets panel lives in `labonair-panel-snippets`. To run a snippet it
//! needs exactly four things from the surrounding application: inject text into
//! a resolved terminal pane, open a local terminal running a command, open an SSH
//! terminal running a command, and look up the active SSH session id for a
//! host (silent runs).
//!
//! Before this crate existed the panel held an `Entity<Workspace>` and called
//! Workspace methods directly, which coupled a panel to the whole workspace
//! feature. [`SnippetExecutionHost`] replaces that entity with a narrow set of
//! injected callbacks. The composition root builds the host from the active
//! Workspace; the panel never sees Workspace state.

use std::rc::Rc;

use gpui::{App, Window};

type InjectFn = Rc<dyn Fn(&str, &str, &mut App) -> Result<(), String>>;
type RunLocalFn = Rc<dyn Fn(Option<String>, String, &mut Window, &mut App) -> Option<String>>;
type RunSshTerminalFn = Rc<dyn Fn(String, String, &mut Window, &mut App) -> Option<String>>;
type SshSessionForHostFn = Rc<dyn Fn(&str, &App) -> Option<String>>;

/// Narrow composition contract between the Snippets panel and its host.
///
/// The host (normally the active Workspace) owns terminal and tab creation and
/// decides how each intent is fulfilled. The panel only expresses intent and
/// keeps snippet state, persistence, and execution-mode semantics itself.
#[derive(Clone)]
pub struct SnippetExecutionHost {
    inject: InjectFn,
    run_local: RunLocalFn,
    run_ssh_terminal: RunSshTerminalFn,
    ssh_session_for_host: SshSessionForHostFn,
}

impl SnippetExecutionHost {
    /// Build a host from its four intent callbacks. The composition root wires
    /// these to the active Workspace entity.
    pub fn new(
        inject: impl Fn(&str, &str, &mut App) -> Result<(), String> + 'static,
        run_local: impl Fn(Option<String>, String, &mut Window, &mut App) -> Option<String> + 'static,
        run_ssh_terminal: impl Fn(String, String, &mut Window, &mut App) -> Option<String> + 'static,
        ssh_session_for_host: impl Fn(&str, &App) -> Option<String> + 'static,
    ) -> Self {
        Self {
            inject: Rc::new(inject),
            run_local: Rc::new(run_local),
            run_ssh_terminal: Rc::new(run_ssh_terminal),
            ssh_session_for_host: Rc::new(ssh_session_for_host),
        }
    }

    /// A host that does nothing. Useful for headless views and tests that
    /// never exercise a run.
    pub fn disconnected() -> Self {
        Self::new(
            |_, _, _| Err("snippet execution host is unavailable".to_string()),
            |_, _, _, _| None,
            |_, _, _, _| None,
            |_, _| None,
        )
    }

    /// Append `command` to the resolved terminal pane (insert mode).
    pub fn inject_into_terminal(
        &self,
        pane_id: &str,
        command: &str,
        cx: &mut App,
    ) -> Result<(), String> {
        (self.inject)(pane_id, command, cx)
    }

    /// Open a local terminal tab (optionally rooted at `cwd`) running `command`.
    pub fn run_snippet_local(
        &self,
        cwd: Option<String>,
        command: String,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        (self.run_local)(cwd, command, window, cx)
    }

    /// Open an SSH terminal tab to `host_id` running `command`.
    pub fn run_snippet_ssh_terminal(
        &self,
        host_id: String,
        command: String,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        (self.run_ssh_terminal)(host_id, command, window, cx)
    }

    /// The active SSH session id for `host_id`, if a terminal tab is connected
    /// to it. Drives silent (non-terminal) SSH runs.
    pub fn ssh_session_for_host(&self, host_id: &str, cx: &App) -> Option<String> {
        (self.ssh_session_for_host)(host_id, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[gpui::test]
    fn callbacks_dispatch(cx: &mut gpui::TestAppContext) {
        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        let host = {
            let seen = seen.clone();
            SnippetExecutionHost::new(
                {
                    let seen = seen.clone();
                    move |pane, command, _| {
                        seen.borrow_mut().push(format!("inject:{pane}:{command}"));
                        Ok(())
                    }
                },
                {
                    let seen = seen.clone();
                    move |_, c, _, _| {
                        seen.borrow_mut().push(format!("local:{c}"));
                        Some("local-run".to_string())
                    }
                },
                |_, _, _, _| None,
                |host, _| (host == "h1").then(|| "sess-1".to_string()),
            )
        };

        cx.update(|cx| {
            host.inject_into_terminal("pane-1", "echo hi", cx)
                .expect("injected into terminal");
            assert_eq!(
                host.ssh_session_for_host("h1", cx).as_deref(),
                Some("sess-1")
            );
            assert_eq!(host.ssh_session_for_host("other", cx), None);
        });
        assert_eq!(seen.borrow().as_slice(), ["inject:pane-1:echo hi"]);
    }

    #[gpui::test]
    fn disconnected_rejects_injection(cx: &mut gpui::TestAppContext) {
        let host = SnippetExecutionHost::disconnected();
        cx.update(|cx| {
            assert!(host.inject_into_terminal("pane-1", "x", cx).is_err());
            assert_eq!(host.ssh_session_for_host("h", cx), None);
        });
    }
}
