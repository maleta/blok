use serde_json::Value;

use crate::error::{BlokError, Result};

/// Compiled JSON Schema of one slice. Remote and file `$ref`s are not resolved.
pub struct SliceSchema {
    slice: String,
    json: Value,
    validator: jsonschema::Validator,
}

impl SliceSchema {
    /// # Errors
    /// `InvalidContainer` when `json` is not an object or not a valid schema.
    pub fn new(slice: &str, json: Value) -> Result<Self> {
        if !json.is_object() {
            return Err(BlokError::InvalidContainer(format!("schema of slice \"{slice}\" must be a JSON object")));
        }
        let validator = jsonschema::validator_for(&json)
            .map_err(|e| BlokError::InvalidContainer(format!("schema of slice \"{slice}\" is invalid: {e}")))?;
        Ok(Self { slice: slice.to_string(), json, validator })
    }

    pub fn json(&self) -> &Value {
        &self.json
    }

    /// # Errors
    /// `InvalidData` listing every violation as `<json pointer> <message>`.
    pub fn check(&self, value: &Value) -> Result<()> {
        let details: Vec<String> = self
            .validator
            .iter_errors(value)
            .map(|e| format!("{} {}", e.instance_path(), e))
            .collect();
        if details.is_empty() {
            return Ok(());
        }
        Err(BlokError::InvalidData { message: format!("slice \"{}\" does not match its schema", self.slice), details })
    }
}
