use tool4d_dap_stdio::scenario::{validate_text, Scenario};

#[test]
fn validates_example_scenario() {
    let text = r#"{
        "version": 1,
        "mode": "launch",
        "target": { "project": "./Project/MyApp.4DProject" },
        "breakpoints": [{ "file": "Sources/Methods/CalcTotal.4dm", "line": 12 }],
        "watch": ["$price", "$total"],
        "steps": [
            { "wait": "stopped", "timeoutMs": 30000 },
            { "snapshot": true },
            { "evaluate": "$total", "assert": { "equals": "240" } },
            { "step": "over", "waitForStop": true }
        ],
        "onExit": "keep-reserved"
    }"#;
    assert!(validate_text(text).is_ok());
    let scenario = Scenario::parse(text).unwrap();
    assert_eq!(scenario.file.steps.len(), 4);
}

#[test]
fn rejects_bad_version_and_fields() {
    assert!(validate_text(r#"{"version": 2, "steps": []}"#).is_err());
    assert!(validate_text(r#"{"version": 1, "bogus": 1}"#).is_err());
    assert!(validate_text(r#"{"version": 1, "steps": [{"wait": "nonsense"}]}"#).is_err());
    assert!(validate_text(r#"{"version": 1, "steps": [{"assert": {"bogusOp": 1}}]}"#).is_err());
    assert!(validate_text("not json").is_err());
}
