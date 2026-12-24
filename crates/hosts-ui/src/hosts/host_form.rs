// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host edit form: field model, authentication method, tabs and host icons.

use labonair_forwards::{parse_saved, SavedForward};
use labonair_hosts::Host;
use labonair_ui_kit::IconName;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AuthMethod {
    Password,
    Key,
    /// Auth via a saved [`Credential`] (key or password). The persisted
    /// auth_method string is `"credential"`; `ssh::client` and `config_parser`
    /// special-case that exact value.
    Credential,
    None,
}

impl AuthMethod {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            AuthMethod::Password => "password",
            AuthMethod::Key => "key",
            AuthMethod::Credential => "credential",
            AuthMethod::None => "none",
        }
    }
    pub(crate) fn from_str(s: &str) -> Self {
        match s {
            "key" => AuthMethod::Key,
            "credential" => AuthMethod::Credential,
            "none" => AuthMethod::None,
            _ => AuthMethod::Password,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum HostField {
    Name,
    Address,
    Port,
    Username,
    KeyPath,
    DefaultPath,
    DefaultPathSftp,
    Password,
    SudoPassword,
    KeepAliveInterval,
    KeepAliveTries,
    Notes,
}

/// Backing state of the add/edit-host form.
#[derive(Clone)]
pub(super) struct HostForm {
    pub(super) editing_id: Option<String>,
    pub(super) name: String,
    pub(super) address: String,
    pub(super) port: String,
    pub(super) username: String,
    pub(super) auth: AuthMethod,
    pub(super) key_path: String,
    pub(super) default_path: String,
    pub(super) default_path_sftp: String,
    pub(super) password: String,
    /// Sudo-password autofill — persisted to the OS keychain, never SQLite.
    /// Empty string on load (the host store never returns the plaintext); only
    /// written when the user types a replacement.
    pub(super) sudo_password: String,
    /// `true` once a sudo password is on file for this host (drives the
    /// "(set)" placeholder). From `Host::sudo_password_set`.
    pub(super) sudo_password_set: bool,
    /// Remove the stored sudo password on the next save.
    pub(super) sudo_clear: bool,
    pub(super) keep_alive_interval: String,
    pub(super) keep_alive_tries: String,
    pub(super) notes: String,
    pub(super) pin_to_top: bool,
    /// Id of the saved credential this host authenticates with.
    pub(super) credential: Option<String>,
    /// Id of the host's group.
    pub(super) group: Option<String>,
    /// Id of the bastion host to route through. The host being edited is
    /// never a valid choice.
    pub(super) jump_host: Option<String>,
    /// Saved port forwards (`hosts.tunnels`, shared codec).
    pub(super) forwards: Vec<SavedForward>,
    /// "Block AI Agent Access" — when set, the MCP bridge refuses to grant a
    /// tab for this host and any live grant is revoked immediately.
    pub(super) block_agent_access: bool,
    /// Host avatar icon key (see [`HOST_ICONS`]); `None` = default server glyph.
    pub(super) icon: Option<String>,
    /// Snippet to run on connect (`hosts.startup_snippet_id`).
    pub(super) snippet_id: Option<String>,
    /// `"execute"` (run it) or `"inject"` (type it, don't press enter).
    pub(super) snippet_mode: String,
    /// Which of the 4 form tabs is showing.
    pub(super) tab: FormTab,
}

/// The 4 host-form tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FormTab {
    General,
    Ssh,
    Sftp,
    Tunnels,
}

/// Curated host-avatar icon set. Key stored in `hosts.icon`.
pub(crate) const HOST_ICONS: [(&str, IconName); 11] = [
    ("server", IconName::Server),
    ("laptop", IconName::Laptop),
    ("monitor", IconName::Monitor),
    ("mac-studio", IconName::MacStudio),
    ("terminal", IconName::Terminal),
    ("globe", IconName::Public),
    ("shield", IconName::Shield),
    ("zap", IconName::BoltOutlined),
    ("home", IconName::Home),
    ("git", IconName::GitBranch),
    ("cloud", IconName::Sparkle),
];

/// Glyph of a stored host-icon key (default: server).
pub fn host_icon(key: Option<&str>) -> IconName {
    key.and_then(|k| HOST_ICONS.iter().find(|(n, _)| *n == k))
        .map(|(_, i)| *i)
        .unwrap_or(IconName::Server)
}

impl HostForm {
    pub(crate) fn blank() -> Self {
        Self {
            editing_id: None,
            name: String::new(),
            address: String::new(),
            port: "22".into(),
            username: String::new(),
            auth: AuthMethod::Password,
            key_path: String::new(),
            default_path: String::new(),
            default_path_sftp: String::new(),
            password: String::new(),
            sudo_password: String::new(),
            sudo_password_set: false,
            sudo_clear: false,
            keep_alive_interval: String::new(),
            keep_alive_tries: String::new(),
            notes: String::new(),
            pin_to_top: false,
            credential: None,
            group: None,
            jump_host: None,
            forwards: Vec::new(),
            block_agent_access: false,
            icon: None,
            snippet_id: None,
            snippet_mode: "execute".into(),
            tab: FormTab::General,
        }
    }

    pub(crate) fn from_host(h: &Host) -> Self {
        Self {
            editing_id: Some(h.id.clone()),
            name: h.name.clone(),
            address: h.host_address.clone(),
            port: h.port.to_string(),
            username: h.username.clone(),
            auth: AuthMethod::from_str(&h.auth_method),
            key_path: h.private_key_path.clone().unwrap_or_default(),
            default_path: h.default_path_ssh.clone().unwrap_or_default(),
            default_path_sftp: h.default_path_sftp.clone().unwrap_or_default(),
            password: String::new(),
            sudo_password: String::new(),
            sudo_password_set: h.sudo_password_set,
            sudo_clear: false,
            keep_alive_interval: h
                .keep_alive_interval
                .map(|v| v.to_string())
                .unwrap_or_default(),
            keep_alive_tries: h
                .keep_alive_tries
                .map(|v| v.to_string())
                .unwrap_or_default(),
            notes: h.notes.clone().unwrap_or_default(),
            pin_to_top: h.pin_to_top,
            credential: h.credential_id.clone(),
            group: h.group_id.clone(),
            jump_host: h.jump_host_id.clone().filter(|jid| *jid != h.id),
            forwards: parse_saved(&h.tunnels),
            block_agent_access: h.block_agent_access,
            icon: h.icon.clone(),
            snippet_id: h.startup_snippet_id.clone(),
            snippet_mode: h
                .startup_snippet_mode
                .clone()
                .unwrap_or_else(|| "execute".into()),
            tab: FormTab::General,
        }
    }

    pub(crate) fn field_mut(&mut self, f: HostField) -> &mut String {
        match f {
            HostField::Name => &mut self.name,
            HostField::Address => &mut self.address,
            HostField::Port => &mut self.port,
            HostField::Username => &mut self.username,
            HostField::KeyPath => &mut self.key_path,
            HostField::DefaultPath => &mut self.default_path,
            HostField::DefaultPathSftp => &mut self.default_path_sftp,
            HostField::Password => &mut self.password,
            HostField::SudoPassword => &mut self.sudo_password,
            HostField::KeepAliveInterval => &mut self.keep_alive_interval,
            HostField::KeepAliveTries => &mut self.keep_alive_tries,
            HostField::Notes => &mut self.notes,
        }
    }

    pub(crate) fn field(&self, f: HostField) -> &str {
        match f {
            HostField::Name => &self.name,
            HostField::Address => &self.address,
            HostField::Port => &self.port,
            HostField::Username => &self.username,
            HostField::KeyPath => &self.key_path,
            HostField::DefaultPath => &self.default_path,
            HostField::DefaultPathSftp => &self.default_path_sftp,
            HostField::Password => &self.password,
            HostField::SudoPassword => &self.sudo_password,
            HostField::KeepAliveInterval => &self.keep_alive_interval,
            HostField::KeepAliveTries => &self.keep_alive_tries,
            HostField::Notes => &self.notes,
        }
    }
}

/// `SHA256:… / MD5: aa:bb:…` (SHA-256 first when present).
pub(crate) fn fp_display(md5: &str, sha256: Option<&str>) -> String {
    match sha256 {
        Some(s) => format!("{s}, MD5: {md5}"),
        None => format!("MD5: {md5}"),
    }
}
