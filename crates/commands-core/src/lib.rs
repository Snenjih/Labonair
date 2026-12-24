// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! UI-free command identity, descriptors, arguments, errors, and registry.
//!
//! The registry is the product-level extension point for commands. Feature
//! modules publish descriptors here and keep their execution behaviour behind
//! typed runtime contribution registries. This crate deliberately has no GPUI
//! dependency: the palette view adapts descriptors to icons and visual
//! sub-pages separately.

use std::fmt;

use serde_json::{json, Value};

mod args;
mod classification;
mod command_id;
mod invocation;
mod keystroke;
mod result;

pub use args::{ArgKind, ArgSchema, ArgSemantics, ArgSpec};
pub use classification::{Access, HostAccess, HostReach, Scope};
pub use command_id::{is_runtime_action_name, CommandId, CommandNameError};
pub use invocation::{
    Actor, CommandError, CommandErrorCode, CommandResult, CommandTarget, Decision, PreviewRequest,
    ResolvedTarget,
};
pub use keystroke::keystroke_tokens;
pub use result::ResultSchema;

/// The surface or modal editor mode active in the focused tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum CommandContext {
    Terminal,
    Editor,
    EditorVim,
    EditorHelix,
    EditorSnippetNext,
    EditorSnippetPrevious,
    CallHierarchyPicker,
    Preview,
    /// The workspace DiffView (key context `Diff`).
    Diff,
    Sftp,
    Home,
    SshTerminal,
    /// Any pane of a tab's pane group (every pane kind); the key context
    /// `Pane` wraps each pane, so `pane::*` bindings work in any of them.
    Pane,
}

impl CommandContext {
    /// The key-context name used in keymaps and scripts.
    pub fn name(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Editor => "Editor",
            Self::EditorVim => "EditorVim",
            Self::EditorHelix => "EditorHelix",
            Self::EditorSnippetNext => "EditorSnippetNext",
            Self::EditorSnippetPrevious => "EditorSnippetPrevious",
            Self::CallHierarchyPicker => "CallHierarchyPicker",
            Self::Preview => "Preview",
            Self::Diff => "Diff",
            Self::Sftp => "Sftp",
            Self::Home => "Home",
            Self::SshTerminal => "SshTerminal",
            Self::Pane => "Pane",
        }
    }
}

/// A visual hint that the GPUI adapter maps to its icon set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum CommandIcon {
    Terminal,
    File,
    Copy,
    Close,
    ChevronRight,
    ChevronDown,
    Trash,
    Server,
    Folder,
    Search,
    PanelLeft,
    Square,
    Sparkles,
    Plus,
    Minus,
    Refresh,
    Command,
    GitBranch,
    Edit,
    FileCode,
    Eye,
    Check,
    PanelTop,
    PanelBottom,
    Download,
    Palette,
    SplitRight,
    SplitDown,
}

/// A default keybinding contributed by the command owner. User overrides and
/// conflict resolution remain owned by `labonair-keymap`; this value only
/// carries registration metadata across the UI-free command contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultBinding {
    pub keystrokes: String,
    pub context: Option<CommandContext>,
}

/// Metadata published by an owning module for one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub id: CommandId,
    pub title: String,
    pub section: String,
    pub aliases: Vec<String>,
    /// Owner-provided vocabulary used by Smart palette search. Unlike aliases,
    /// these terms are not alternate display names.
    pub search_terms: Vec<String>,
    pub contexts: Vec<CommandContext>,
    pub icon: CommandIcon,
    pub default_bindings: Vec<DefaultBinding>,
    /// Named arguments the command accepts; empty for zero-argument commands.
    pub args: ArgSchema,
    /// Never offered as a palette row, although it can run from other front
    /// ends (see [`Self::appears_in_palette`]).
    pub palette_hidden: bool,
    pub result: ResultSchema,
    pub access: Access,
    pub scope: Scope,
    pub host_reach: HostReach,
    /// The target must be given explicitly.
    pub target_required: bool,
    /// The command may ask for confirmation; adds the optional `force` argument.
    pub confirms: bool,
    classification_declarations: ClassificationDeclarations,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ClassificationDeclarations {
    access: bool,
    scope: bool,
}

impl CommandDescriptor {
    /// An application-scope command without arguments or result that flips one
    /// boolean, registered with `Commands::register_toggle`.
    pub fn toggle(id: CommandId, title: impl Into<String>, section: impl Into<String>) -> Self {
        Self::new(id, title, section)
            .with_icon(CommandIcon::Check)
            .with_access(Access::Change)
            .with_scope(Scope::App)
            .with_result(ResultSchema::none())
    }

    pub fn new(id: CommandId, title: impl Into<String>, section: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            section: section.into(),
            aliases: Vec::new(),
            search_terms: Vec::new(),
            contexts: Vec::new(),
            icon: CommandIcon::Command,
            default_bindings: Vec::new(),
            args: ArgSchema::default(),
            palette_hidden: false,
            result: ResultSchema::default(),
            access: Access::Read,
            scope: Scope::App,
            host_reach: HostReach::Target,
            target_required: false,
            confirms: false,
            classification_declarations: ClassificationDeclarations::default(),
        }
    }

    pub fn with_access(mut self, access: Access) -> Self {
        self.access = access;
        self.classification_declarations.access = true;
        self
    }

    pub fn with_scope(mut self, scope: Scope) -> Self {
        self.scope = scope;
        self.classification_declarations.scope = true;
        self
    }

    pub fn has_declared_classification(&self) -> bool {
        self.classification_declarations.access && self.classification_declarations.scope
    }

    pub fn with_host_reach(mut self, host_reach: HostReach) -> Self {
        self.host_reach = host_reach;
        self
    }

    pub fn with_result(mut self, result: ResultSchema) -> Self {
        self.result = result;
        self
    }

    pub fn target_required(mut self) -> Self {
        self.target_required = true;
        self
    }

    pub fn confirms(mut self) -> Self {
        self.confirms = true;
        self.args.push(ArgSpec::optional(
            "force",
            ArgKind::Boolean,
            "Proceed without asking for confirmation",
        ));
        self
    }

    pub fn with_arg(mut self, arg: ArgSpec) -> Self {
        self.args.push(arg);
        self
    }

    pub fn without_palette_row(mut self) -> Self {
        self.palette_hidden = true;
        self
    }

    /// Palette runs pass no arguments, so a command with required arguments
    /// is never offered there.
    pub fn appears_in_palette(&self) -> bool {
        !self.palette_hidden && self.args.iter().all(|arg| arg.optional)
    }

    pub fn with_contexts(mut self, contexts: &[CommandContext]) -> Self {
        self.contexts = contexts.to_vec();
        self
    }

    pub fn with_aliases(mut self, aliases: &[&str]) -> Self {
        self.aliases = aliases.iter().map(|alias| (*alias).to_string()).collect();
        self
    }

    pub fn with_search_terms(mut self, terms: &[&str]) -> Self {
        self.search_terms = terms.iter().map(|term| (*term).to_string()).collect();
        self
    }

    pub fn with_icon(mut self, icon: CommandIcon) -> Self {
        self.icon = icon;
        self
    }

    pub fn with_default_binding(
        mut self,
        keystrokes: impl Into<String>,
        context: Option<CommandContext>,
    ) -> Self {
        self.default_bindings.push(DefaultBinding {
            keystrokes: keystrokes.into(),
            context,
        });
        self
    }

    pub fn is_available_in(&self, context: Option<CommandContext>) -> bool {
        match context {
            None => self.contexts.is_empty(),
            Some(active) => self.contexts.is_empty() || self.contexts.contains(&active),
        }
    }
}

/// The rows of `command.list` for `descriptors`.
pub fn command_rows(descriptors: &[CommandDescriptor]) -> Value {
    Value::Array(
        descriptors
            .iter()
            .map(|descriptor| {
                json!({
                    "command": descriptor.id.action_name(),
                    "title": descriptor.title,
                    "section": descriptor.section,
                    "contexts": descriptor.contexts.iter().map(|c| c.name()).collect::<Vec<_>>(),
                    "args": descriptor.args.to_json_schema(),
                    "result": descriptor.result.to_json_schema(),
                    "access": descriptor.access.as_str(),
                    "scope": descriptor.scope.as_str(),
                    "targetRequired": descriptor.target_required,
                    "confirms": descriptor.confirms,
                    "palette": descriptor.appears_in_palette(),
                })
            })
            .collect(),
    )
}

/// Duplicate registration is a programmer/configuration error and is reported
/// explicitly so composition roots cannot silently shadow a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandRegistryError {
    DuplicateId(CommandId),
    IncompleteClassification(CommandId),
    /// Runtime commands must live in `user::` or `ext_<id>::`.
    ReservedNamespace(CommandId),
}

impl fmt::Display for CommandRegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "command {id:?} was registered more than once"),
            Self::IncompleteClassification(id) => {
                write!(f, "command {id:?} must declare access and scope")
            }
            Self::ReservedNamespace(id) => {
                write!(
                    f,
                    "command {id:?} is outside the `user::`/`ext_<id>::` namespaces"
                )
            }
        }
    }
}

impl std::error::Error for CommandRegistryError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_access_allows_only_known_and_unblocked_hosts() {
        let access = HostAccess::restricted(["a".to_string(), "b".to_string()], ["b".to_string()]);
        assert!(access.allows("a"));
        assert!(!access.allows("b"));
        assert!(!access.allows("unknown"));
    }

    #[test]
    fn unrestricted_host_access_allows_everything() {
        assert!(HostAccess::unrestricted().allows("anything"));
    }

    #[test]
    fn result_schema_builders_emit_json_schema() {
        assert_eq!(
            ResultSchema::none().to_json_schema(),
            json!({"type": "null"})
        );
        assert_eq!(ResultSchema::any().to_json_schema(), json!({}));
        assert_eq!(
            ResultSchema::boolean().to_json_schema(),
            json!({"type": "boolean"})
        );
        assert_eq!(
            ResultSchema::integer().to_json_schema(),
            json!({"type": "integer"})
        );
        assert_eq!(
            ResultSchema::nullable_string().to_json_schema(),
            json!({"type": ["string", "null"]})
        );
        assert_eq!(
            ResultSchema::array(ResultSchema::string()).to_json_schema(),
            json!({"type": "array", "items": {"type": "string"}})
        );
        assert_eq!(
            ResultSchema::object([("id", ResultSchema::string())]).to_json_schema(),
            json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
            })
        );
        assert_eq!(
            ResultSchema::object_with_optional(
                [("id", ResultSchema::string())],
                [("cwd", ResultSchema::nullable_string())],
            )
            .to_json_schema(),
            json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "cwd": {"type": ["string", "null"]},
                },
                "required": ["id"],
            })
        );
    }

    #[test]
    fn command_rows_contain_access_scope_and_result() {
        let descriptor = CommandDescriptor::new(CommandId::new("user::Close"), "Close", "User")
            .with_access(Access::Destructive)
            .with_scope(Scope::Tab)
            .with_result(ResultSchema::none())
            .with_contexts(&[CommandContext::Terminal])
            .target_required()
            .confirms();
        let rows = command_rows(&[
            descriptor,
            CommandDescriptor::new(CommandId::new("user::Other"), "Other", "User"),
        ]);
        let row = &rows[0];
        assert_eq!(row["command"], "user::Close");
        assert_eq!(row["access"], "destructive");
        assert_eq!(row["scope"], "tab");
        assert_eq!(row["result"], json!({"type": "null"}));
        assert_eq!(row["contexts"], json!(["Terminal"]));
        assert_eq!(row["targetRequired"], true);
        assert_eq!(row["confirms"], true);
        assert_eq!(row["palette"], true);
        assert_eq!(row["args"]["properties"]["force"]["type"], "boolean");
        assert_eq!(rows[1]["access"], "read");
        assert_eq!(rows[1]["scope"], "app");
    }
}
