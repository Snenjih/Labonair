// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! JSON Schema of a command's result value (ADR 0005).

use serde_json::{json, Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultSchema(Value);

impl ResultSchema {
    /// The command returns no payload (`null`).
    pub fn none() -> Self {
        Self(json!({ "type": "null" }))
    }

    /// An object whose listed properties are all present.
    pub fn object<'a>(props: impl IntoIterator<Item = (&'a str, ResultSchema)>) -> Self {
        Self::object_with_optional(props, std::iter::empty::<(&str, ResultSchema)>())
    }

    /// An object with required and conditionally present properties.
    pub fn object_with_optional<'a>(
        required: impl IntoIterator<Item = (&'a str, ResultSchema)>,
        optional: impl IntoIterator<Item = (&'a str, ResultSchema)>,
    ) -> Self {
        let mut properties = Map::new();
        let mut required_names = Vec::new();
        for (name, schema) in required {
            required_names.push(name.to_string());
            properties.insert(name.to_string(), schema.0);
        }
        for (name, schema) in optional {
            properties.insert(name.to_string(), schema.0);
        }
        Self(json!({
            "type": "object",
            "properties": properties,
            "required": required_names,
        }))
    }

    pub fn array(item: ResultSchema) -> Self {
        Self(json!({ "type": "array", "items": item.0 }))
    }

    /// Any JSON value.
    pub fn any() -> Self {
        Self(json!({}))
    }

    pub fn boolean() -> Self {
        Self(json!({ "type": "boolean" }))
    }

    /// An integer JSON value.
    pub fn integer() -> Self {
        Self(json!({ "type": "integer" }))
    }

    pub fn string() -> Self {
        Self(json!({ "type": "string" }))
    }

    /// A string or JSON `null` value.
    pub fn nullable_string() -> Self {
        Self(json!({ "type": ["string", "null"] }))
    }

    pub fn to_json_schema(&self) -> Value {
        self.0.clone()
    }
}

impl Default for ResultSchema {
    fn default() -> Self {
        Self::any()
    }
}
