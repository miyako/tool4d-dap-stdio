use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

/// Capabilities negotiated during DAP `initialize` (DESIGN.md §4.1, §9.6).
/// Stored verbatim from the adapter response so the bridge reports what the
/// adapter actually supports instead of assuming features.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CapabilitySet {
    /// The raw `body.capabilities` object returned by the adapter.
    #[serde(flatten)]
    pub raw: BTreeMap<String, Value>,
}

impl CapabilitySet {
    pub fn from_initialize_body(body: &Value) -> Self {
        // DAP spec: the initialize response body IS the capabilities
        // object (flags at top level). Some adapters nest them under a
        // "capabilities" key — accept that shape too.
        let caps = body
            .get("capabilities")
            .filter(|v| v.is_object())
            .unwrap_or(body);
        let raw = caps
            .as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        Self { raw }
    }

    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// Whether the adapter advertised support for a capability flag.
    pub fn supports(&self, flag: &str) -> bool {
        self.raw
            .get(flag)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    pub fn get(&self, flag: &str) -> Option<&Value> {
        self.raw.get(flag)
    }
}
