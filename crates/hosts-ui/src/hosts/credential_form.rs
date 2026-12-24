// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Credential edit form and credential persistence.

use crate::hosts::{HostManagerView, SaveState};
use gpui::Context;
use labonair_credentials::{self, Credential};

/// Fields of the credential form that are real text inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum CredField {
    Name,
    KeyPath,
    Secret,
}

/// Editable state of one credential (the credential detail sub-page).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CredForm {
    pub(super) editing_id: Option<String>,
    pub(super) name: String,
    pub(super) is_key: bool,
    pub(super) key_path: String,
    pub(super) key_type: Option<String>,
    pub(super) public_key: Option<String>,
    /// Password (password credentials) or passphrase (key credentials). Empty
    /// means "unchanged": the secret store never hands the value back.
    pub(super) secret: String,
    pub(super) has_secret: bool,
    /// Remove the stored secret on the next save.
    pub(super) secret_clear: bool,
    /// Host form that opened this one through "Create new credential"; going
    /// back re-opens it with this credential selected.
    pub(super) origin_host: Option<String>,
}

impl CredForm {
    fn blank(origin_host: Option<String>) -> Self {
        Self {
            editing_id: None,
            name: String::new(),
            is_key: false,
            key_path: String::new(),
            key_type: None,
            public_key: None,
            secret: String::new(),
            has_secret: false,
            secret_clear: false,
            origin_host,
        }
    }

    fn from_credential(c: &Credential) -> Self {
        Self {
            editing_id: Some(c.id.clone()),
            name: c.name.clone(),
            is_key: c.cred_type == "key",
            key_path: c.key_path.clone().unwrap_or_default(),
            key_type: c.key_type.clone(),
            public_key: c.public_key.clone(),
            secret: String::new(),
            has_secret: c.has_secret,
            secret_clear: false,
            origin_host: None,
        }
    }

    pub(crate) fn field(&self, f: CredField) -> &str {
        match f {
            CredField::Name => &self.name,
            CredField::KeyPath => &self.key_path,
            CredField::Secret => &self.secret,
        }
    }

    pub(crate) fn field_mut(&mut self, f: CredField) -> &mut String {
        match f {
            CredField::Name => &mut self.name,
            CredField::KeyPath => &mut self.key_path,
            CredField::Secret => &mut self.secret,
        }
    }
}

impl HostManagerView {
    /// Create or update the open credential. A new credential is created once
    /// it has a name; its secret is only sent when the user typed one.
    pub(crate) fn submit_cred_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.cred_form.clone() else {
            return;
        };
        self.save_state = SaveState::Saving;
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let name = form.name.trim().to_string();
        let cred_type = if form.is_key { "key" } else { "password" }.to_string();
        let key_path = form
            .is_key
            .then(|| form.key_path.trim().to_string())
            .filter(|path| !path.is_empty());
        let secret = if form.secret_clear {
            Some(String::new())
        } else {
            (!form.secret.is_empty()).then(|| form.secret.clone())
        };
        let editing = form.editing_id.clone();
        let jh = self.tokio.spawn(async move {
            match editing {
                Some(id) => {
                    labonair_credentials::credentials_update(
                        &database,
                        &secrets,
                        id,
                        labonair_credentials::CredentialPatch {
                            name: Some(name),
                            cred_type: Some(cred_type),
                            key_path,
                            secret,
                            ..Default::default()
                        },
                    )
                    .await
                }
                None => {
                    labonair_credentials::credentials_create(
                        &database,
                        &secrets,
                        labonair_credentials::NewCredential {
                            name,
                            cred_type,
                            key_path,
                            secret,
                            ..Default::default()
                        },
                    )
                    .await
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                let saved = match result {
                    Ok(Ok(credential)) => Some(credential),
                    Ok(Err(error)) => {
                        this.notify_error("Save credential failed", error, "hosts:save-cred", cx);
                        None
                    }
                    Err(error) => {
                        this.notify_error(
                            "Save credential failed",
                            error.to_string(),
                            "hosts:save-cred",
                            cx,
                        );
                        None
                    }
                };
                let ok = saved.is_some();
                if let (Some(credential), Some(form)) = (saved, this.cred_form.as_mut()) {
                    form.editing_id = Some(credential.id);
                    form.has_secret = credential.has_secret;
                    form.secret.clear();
                    form.secret_clear = false;
                }
                this.finish_save(ok, cx);
                this.reload_credentials(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Re-fetch just the credential rows (after a credential save).
    fn reload_credentials(&self, cx: &mut Context<Self>) {
        let database = self.database.clone();
        let jh = self
            .tokio
            .spawn(async move { labonair_credentials::credentials_get_all(&database).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(credentials)) = jh.await {
                let _ = this.update(cx, |this, cx| {
                    this.credentials = credentials;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Generate an ed25519 key pair for the open (already saved) key
    /// credential. The private key stays in the app data dir; the public key
    /// is shown on the credential page.
    pub(crate) fn generate_key(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.cred_form.as_ref() else {
            return;
        };
        let Some(id) = form.editing_id.clone() else {
            return;
        };
        let passphrase = (!form.secret.is_empty()).then(|| form.secret.clone());
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let data_dir = self.data_dir.clone();
        let jh = self.tokio.spawn(async move {
            labonair_credentials::credential_generate_keypair(
                &data_dir,
                &database,
                &secrets,
                id,
                "ed25519".to_string(),
                passphrase,
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(generated)) => {
                        if let Some(form) = this.cred_form.as_mut() {
                            form.key_path = generated.key_path;
                            form.key_type = Some("ed25519".into());
                            form.public_key = Some(generated.public_key);
                            form.has_secret |= !form.secret.is_empty();
                            form.secret.clear();
                        }
                        // The path input holds the old text; recreate inputs
                        // so it shows the generated path.
                        this.inputs.clear();
                        this.finish_save(true, cx);
                        this.reload_credentials(cx);
                    }
                    Ok(Err(error)) => {
                        this.notify_error("Generate key failed", error, "hosts:generate-key", cx)
                    }
                    Err(error) => this.notify_error(
                        "Generate key failed",
                        error.to_string(),
                        "hosts:generate-key",
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn select_credential(&mut self, credential: &Credential, cx: &mut Context<Self>) {
        self.reset_detail();
        self.cred_form = Some(CredForm::from_credential(credential));
        cx.notify();
    }

    pub(crate) fn new_credential(&mut self, origin_host: Option<String>, cx: &mut Context<Self>) {
        self.reset_detail();
        self.cred_form = Some(CredForm::blank(origin_host));
        cx.notify();
    }
}
