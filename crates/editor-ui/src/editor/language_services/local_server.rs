// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Attaching one editor to the local language server of its document.

use super::super::*;

use labonair_editor::lsp_process::LanguageServiceEvent;
use tokio::sync::broadcast::error::RecvError;

labonair_problems::transient!(
    LANGUAGE_SERVER_FAILED,
    "editor.language_server_failed",
    Warning,
    "Language server unavailable",
    ""
);

fn report_language_server(cx: &mut App, server: String, detail: String) {
    notification_center(cx).update(cx, |center, cx| {
        center.push(
            Notification::problem(
                &LANGUAGE_SERVER_FAILED,
                format!("{server} is not running. Editing continues without it."),
            )
            .source("editor")
            .dedupe_key(format!("editor:language-server:{server}"))
            .details(detail),
            cx,
        );
    });
}

impl EditorView {
    /// Start local language servers for the documents of this view.
    pub fn set_language_servers(&mut self, servers: LanguageServers) {
        self.lsp.servers = Some(servers);
    }

    fn use_runtime(&mut self, runtime: Arc<LanguageServiceRuntime>) {
        self.close_language_service_document();
        runtime.set_presentation_policy(
            self.prefs.diagnostics(),
            self.prefs.completion(),
            self.prefs.hover(),
            self.prefs.semantic_tokens(),
        );
        self.lsp.runtime = runtime;
        self.lsp.snapshot =
            self.lsp
                .runtime
                .snapshot(self.doc.language, DocumentVersion::new(0), 0);
        self.lsp.open = false;
        self.lsp.uri = None;
    }

    pub(super) fn follow_language_server(&mut self, cx: &mut Context<Self>) {
        let Some(servers) = self.lsp.servers.clone() else {
            return;
        };
        let target = self.doc.path.clone().map(|path| (path, self.doc.language));
        if self.lsp.server_target == target {
            return;
        }
        self.lsp.server_target = target.clone();
        self.detach_language_server();
        let Some((path, language)) = target else {
            return;
        };
        let acquire = servers.acquire(path, language);
        // Replacing the task cancels a superseded request.
        self.lsp.server_events = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = acquire.await else { return };
            let _ = this.update(cx, |this, cx| match result {
                Ok(Some(lease)) => this.attach_language_server(lease, cx),
                Ok(None) => {}
                Err(error) => report_language_server(cx, error.server, error.detail),
            });
        }));
    }

    fn detach_language_server(&mut self) {
        self.lsp.server_events = None;
        if self.lsp.lease.is_some() {
            self.use_runtime(self.lsp.base_runtime.clone());
            self.lsp.lease = None;
        }
    }

    /// Apply a changed project-trust state: stop using a server that is no
    /// longer permitted, or ask for one that now may be.
    pub fn refresh_language_server(&mut self, cx: &mut Context<Self>) {
        let Some(servers) = self.lsp.servers.clone() else {
            return;
        };
        let Some((path, language)) = self.lsp.server_target.clone() else {
            return;
        };
        if self.lsp.lease.is_none() {
            self.lsp.server_target = None;
            self.follow_language_server(cx);
            return;
        }
        let checked = (path.clone(), language);
        let permitted = cx
            .background_executor()
            .spawn(async move { servers.permits(&path, language) });
        cx.spawn(async move |this, cx| {
            if permitted.await {
                return;
            }
            let _ = this.update(cx, |this, cx| this.revoke_language_server(&checked, cx));
        })
        .detach();
    }

    fn revoke_language_server(&mut self, checked: &(PathBuf, Language), cx: &mut Context<Self>) {
        if self.lsp.server_target.as_ref() != Some(checked) {
            return;
        }
        self.detach_language_server();
        self.sync_language_service_document(cx);
        cx.notify();
    }

    fn attach_language_server(&mut self, lease: ServerLease, cx: &mut Context<Self>) {
        let language = LanguageId::new(self.doc.language);
        let runtime = lease.runtime();
        let events = runtime.subscribe(language);
        self.lsp.lease = Some(lease);
        self.use_runtime(runtime);
        if let Some(mut events) = events {
            self.lsp.server_events = Some(cx.spawn(async move |this, cx| loop {
                let event = match events.recv().await {
                    Ok(event) => Some(event),
                    Err(RecvError::Lagged(_)) => None,
                    Err(RecvError::Closed) => break,
                };
                if this
                    .update(cx, |this, cx| this.on_language_server_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }));
        }
        self.sync_language_service_document(cx);
        cx.notify();
    }

    fn on_language_server_event(
        &mut self,
        event: Option<LanguageServiceEvent>,
        cx: &mut Context<Self>,
    ) {
        match event {
            Some(LanguageServiceEvent::Diagnostics { uri, .. }) => {
                if self.lsp.uri.as_deref() == Some(uri.as_str()) {
                    self.request_language_service(LanguageServiceRequest::Diagnostics, cx);
                }
            }
            Some(LanguageServiceEvent::Crashed {
                server, exit_code, ..
            }) => {
                report_language_server(
                    cx,
                    server.as_str().to_string(),
                    format!("The process exited ({exit_code:?}) and was not restarted."),
                );
                cx.notify();
            }
            Some(LanguageServiceEvent::DiagnosticsRefresh { .. }) | None => {
                self.request_language_service(LanguageServiceRequest::Diagnostics, cx)
            }
            Some(_) => cx.notify(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_stale_trust_refusal_keeps_the_newer_server(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                let old = (PathBuf::from("/old/a.rs"), this.doc.language);
                let new = (PathBuf::from("/new/b.rs"), this.doc.language);
                this.lsp.server_target = Some(new.clone());
                this.lsp.server_events = Some(Task::ready(()));

                this.revoke_language_server(&old, cx);
                assert!(this.lsp.server_events.is_some());

                this.revoke_language_server(&new, cx);
                assert!(this.lsp.server_events.is_none());
            });
        });
    }
}
