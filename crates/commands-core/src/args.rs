// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Command argument schemas and validation (ADR 0005).

use serde_json::{json, Map, Value};

use crate::CommandError;

/// JSON type of one argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    String,
    Number,
    Integer,
    Boolean,
    Object,
    Array,
    Any,
}

impl ArgKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::Object => "object",
            Self::Array => "array",
            Self::Any => "any",
        }
    }

    fn accepts(self, value: &Value) -> bool {
        match self {
            Self::String => value.is_string(),
            Self::Number => value.is_number(),
            Self::Integer => value.is_i64() || value.is_u64(),
            Self::Boolean => value.is_boolean(),
            Self::Object => value.is_object(),
            Self::Array => value.is_array(),
            Self::Any => true,
        }
    }
}

/// How program text is consumed. `argv` and `input` are mutually exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ArgSemantics {
    #[default]
    Plain,
    /// A non-empty string array executed directly; no shell source is built.
    Argv,
    /// Text typed into the pane's shell, which interprets it.
    Input,
    /// One SSH host id; subject to the automation host policy.
    HostId,
    /// A non-empty array of SSH host ids; subject to the automation host policy.
    HostIds,
}

/// One named argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgSpec {
    pub name: String,
    pub kind: ArgKind,
    pub optional: bool,
    pub description: String,
    pub semantics: ArgSemantics,
    pub enum_values: Option<Vec<String>>,
    pub enum_error_prefix: Option<String>,
}

impl ArgSpec {
    pub fn required(
        name: impl Into<String>,
        kind: ArgKind,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            optional: false,
            description: description.into(),
            semantics: ArgSemantics::Plain,
            enum_values: None,
            enum_error_prefix: None,
        }
    }

    pub fn optional(
        name: impl Into<String>,
        kind: ArgKind,
        description: impl Into<String>,
    ) -> Self {
        Self {
            optional: true,
            ..Self::required(name, kind, description)
        }
    }

    /// The optional `argv` argument.
    pub fn argv(description: impl Into<String>) -> Self {
        Self {
            semantics: ArgSemantics::Argv,
            ..Self::optional("argv", ArgKind::Array, description)
        }
    }

    /// The optional `input` argument.
    pub fn input(description: impl Into<String>) -> Self {
        Self {
            semantics: ArgSemantics::Input,
            ..Self::optional("input", ArgKind::String, description)
        }
    }

    /// A required string argument holding one SSH host id.
    pub fn host_id(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            semantics: ArgSemantics::HostId,
            ..Self::required(name, ArgKind::String, description)
        }
    }

    /// A required array argument holding SSH host ids.
    pub fn host_ids(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            semantics: ArgSemantics::HostIds,
            ..Self::required(name, ArgKind::Array, description)
        }
    }

    pub fn with_enum(mut self, values: &[&str]) -> Self {
        self.enum_values = Some(values.iter().map(|value| (*value).to_owned()).collect());
        self
    }

    pub fn with_enum_error_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.enum_error_prefix = Some(prefix.into());
        self
    }

    fn is_program_text(&self) -> bool {
        matches!(self.semantics, ArgSemantics::Argv | ArgSemantics::Input)
    }

    fn json_schema(&self) -> Value {
        let mut schema = Map::new();
        if self.kind != ArgKind::Any {
            schema.insert("type".into(), self.kind.name().into());
        }
        schema.insert("description".into(), self.description.clone().into());
        if let Some(values) = &self.enum_values {
            schema.insert("enum".into(), json!(values));
        }
        match self.semantics {
            ArgSemantics::Plain => {}
            ArgSemantics::Argv => {
                schema.insert("items".into(), json!({ "type": "string" }));
                schema.insert("minItems".into(), 1.into());
                schema.insert("x-labonair-semantics".into(), "argv".into());
            }
            ArgSemantics::Input => {
                schema.insert("x-labonair-semantics".into(), "input".into());
            }
            ArgSemantics::HostId => {
                schema.insert("x-labonair-semantics".into(), "host_id".into());
            }
            ArgSemantics::HostIds => {
                schema.insert("items".into(), json!({ "type": "string" }));
                schema.insert("x-labonair-semantics".into(), "host_ids".into());
            }
        }
        Value::Object(schema)
    }
}

/// The ordered argument list of one command.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ArgSchema(Vec<ArgSpec>);

impl ArgSchema {
    /// Add an argument; a later spec of the same name replaces the earlier one.
    pub fn push(&mut self, spec: ArgSpec) {
        self.0.retain(|existing| existing.name != spec.name);
        self.0.push(spec);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ArgSpec> {
        self.0.iter()
    }

    pub fn to_json_schema(&self) -> Value {
        let properties: Map<String, Value> = self
            .0
            .iter()
            .map(|spec| (spec.name.clone(), spec.json_schema()))
            .collect();
        let required: Vec<&str> = self
            .0
            .iter()
            .filter(|spec| !spec.optional)
            .map(|spec| spec.name.as_str())
            .collect();
        let mut schema = json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        });
        let exclusive: Vec<&str> = self
            .0
            .iter()
            .filter(|spec| spec.is_program_text())
            .map(|spec| spec.name.as_str())
            .collect();
        if exclusive.len() == 2 {
            schema["not"] = json!({ "required": exclusive });
        }
        schema
    }

    /// Check `args` (`null` means none) and return them as an object without
    /// the `null` values of optional arguments. Failures are `bad_args`.
    pub fn validate(&self, args: &Value) -> Result<Value, CommandError> {
        let mut object = match args {
            Value::Null => Map::new(),
            Value::Object(object) => object.clone(),
            _ => return Err(CommandError::bad_args("arguments must be an object")),
        };
        if let Some(unknown) = object
            .keys()
            .find(|key| !self.0.iter().any(|spec| &spec.name == *key))
        {
            return Err(CommandError::bad_args(format!(
                "unknown argument `{unknown}`"
            )));
        }
        for spec in &self.0 {
            if spec.optional && object.get(&spec.name).is_some_and(Value::is_null) {
                object.remove(&spec.name);
            }
            let Some(value) = object.get(&spec.name) else {
                if spec.optional {
                    continue;
                }
                return Err(CommandError::bad_args(format!(
                    "missing argument `{}`",
                    spec.name
                )));
            };
            if !spec.kind.accepts(value) {
                return Err(CommandError::bad_args(format!(
                    "argument `{}` must be of type {}",
                    spec.name,
                    spec.kind.name()
                )));
            }
            if let Some(values) = &spec.enum_values {
                let selected = value.as_str().unwrap_or_default();
                if !values.iter().any(|allowed| allowed == selected) {
                    let message = spec.enum_error_prefix.as_ref().map_or_else(
                        || {
                            format!(
                                "argument `{}` must be one of: {}",
                                spec.name,
                                values.join(", ")
                            )
                        },
                        |prefix| format!("{prefix} `{selected}`"),
                    );
                    return Err(CommandError::bad_args(message));
                }
            }
            if spec.semantics == ArgSemantics::Argv
                && !value
                    .as_array()
                    .is_some_and(|items| !items.is_empty() && items.iter().all(Value::is_string))
            {
                return Err(CommandError::bad_args(format!(
                    "argument `{}` must be a non-empty array of strings",
                    spec.name
                )));
            }
        }
        let exclusive = self
            .0
            .iter()
            .filter(|spec| spec.is_program_text() && object.contains_key(&spec.name))
            .count();
        if exclusive > 1 {
            return Err(CommandError::bad_args(
                "`argv` and `input` cannot be combined",
            ));
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommandDescriptor, CommandErrorCode, CommandId};

    fn schema() -> ArgSchema {
        CommandDescriptor::new(CommandId::new("user::Test"), "Test", "User")
            .with_arg(ArgSpec::required("count", ArgKind::Integer, "How many"))
            .with_arg(ArgSpec::optional("extra", ArgKind::Any, "Anything"))
            .with_arg(ArgSpec::argv("Program"))
            .with_arg(ArgSpec::input("Typed text"))
            .args
    }

    #[test]
    fn validation_accepts_matching_arguments_and_drops_optional_nulls() {
        assert_eq!(
            schema().validate(&json!({"count": 2, "argv": ["ls"], "input": null})),
            Ok(json!({"count": 2, "argv": ["ls"]}))
        );
        assert_eq!(ArgSchema::default().validate(&Value::Null), Ok(json!({})));
    }

    #[test]
    fn validation_rejects_bad_arguments() {
        for bad in [
            json!(null),
            json!([1]),
            json!({"count": 1.5}),
            json!({"count": 1, "nope": 1}),
            json!({"count": 1, "argv": []}),
            json!({"count": 1, "argv": [1]}),
            json!({"count": 1, "argv": ["a"], "input": "b"}),
        ] {
            let error = schema().validate(&bad).expect_err(&bad.to_string());
            assert_eq!(error.code, CommandErrorCode::BadArgs);
        }
        assert!(ArgSchema::default().validate(&json!({"a": 1})).is_err());
    }

    #[test]
    fn json_schema_export_lists_types_and_required_arguments() {
        let exported = schema().to_json_schema();
        assert_eq!(exported["required"], json!(["count"]));
        assert_eq!(exported["properties"]["count"]["type"], "integer");
        assert!(exported["properties"]["extra"].get("type").is_none());
        assert_eq!(exported["properties"]["argv"]["items"]["type"], "string");
        assert_eq!(exported["not"]["required"], json!(["argv", "input"]));
    }

    #[test]
    fn string_enum_is_exported_and_rejects_unlisted_values() {
        let schema = CommandDescriptor::new(CommandId::new("user::Test"), "Test", "User")
            .with_arg(
                ArgSpec::required("setting", ArgKind::String, "Setting name")
                    .with_enum(&["density", "cursor"])
                    .with_enum_error_prefix("unsupported setting"),
            )
            .args;

        assert_eq!(
            schema.to_json_schema()["properties"]["setting"]["enum"],
            json!(["density", "cursor"])
        );
        assert!(schema.validate(&json!({"setting": "density"})).is_ok());
        let error = schema
            .validate(&json!({"setting": "unknown"}))
            .expect_err("unlisted enum value");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
        assert_eq!(error.message, "unsupported setting `unknown`");
    }

    #[test]
    fn runtime_names_are_interned_once_and_validated() {
        let first = CommandId::intern("ext_demo::Run").expect("valid name");
        let again = CommandId::intern(&String::from("ext_demo::Run")).expect("valid name");
        assert!(std::ptr::eq(first.action_name(), again.action_name()));
        for bad in ["tab::Run", "ext_::Run", "ext_a1::Run", "user::run", "user"] {
            assert!(CommandId::intern(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn confirms_adds_force_argument_to_schema_and_validation() {
        let descriptor =
            CommandDescriptor::new(CommandId::new("user::Close"), "Close", "User").confirms();
        assert!(descriptor.confirms);
        let exported = descriptor.args.to_json_schema();
        assert_eq!(exported["properties"]["force"]["type"], "boolean");
        assert_eq!(exported["required"], json!([]));
        assert_eq!(
            descriptor.args.validate(&json!({"force": true})),
            Ok(json!({"force": true}))
        );
        assert_eq!(descriptor.args.validate(&Value::Null), Ok(json!({})));
        let error = descriptor
            .args
            .validate(&json!({"force": "yes"}))
            .expect_err("force must be boolean");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[test]
    fn force_is_rejected_without_confirms() {
        let descriptor = CommandDescriptor::new(CommandId::new("user::Plain"), "Plain", "User");
        let error = descriptor
            .args
            .validate(&json!({"force": true}))
            .expect_err("force needs confirms");
        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }

    #[test]
    fn host_id_semantics_are_exported_in_the_schema() {
        let schema = CommandDescriptor::new(CommandId::new("user::Hosts"), "Hosts", "User")
            .with_arg(ArgSpec::host_id("host", "One host"))
            .with_arg(ArgSpec::host_ids("hosts", "Many hosts"))
            .args
            .to_json_schema();
        assert_eq!(
            schema["properties"]["host"]["x-labonair-semantics"],
            "host_id"
        );
        assert_eq!(schema["properties"]["host"]["type"], "string");
        assert_eq!(
            schema["properties"]["hosts"]["x-labonair-semantics"],
            "host_ids"
        );
        assert_eq!(schema["properties"]["hosts"]["items"]["type"], "string");
        assert!(schema.get("not").is_none());
    }
}
