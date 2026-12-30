use serde_json::Value;

use super::schema::ScenarioFile;
use crate::core::errors::{BridgeError, ErrorCode, Result};

/// Typed scenario for the runner.
#[derive(Debug)]
pub struct Scenario {
    pub file: ScenarioFile,
    pub raw: Value,
}

impl Scenario {
    pub fn parse(text: &str) -> Result<Self> {
        let raw: Value = serde_json::from_str(text).map_err(|e| {
            BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("invalid scenario JSON: {e}"),
            )
        })?;
        super::schema::validate_scenario(&raw)?;
        let file: ScenarioFile = serde_json::from_value(raw.clone()).map_err(|e| {
            BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("scenario parse error: {e}"),
            )
        })?;
        Ok(Self { file, raw })
    }
}
