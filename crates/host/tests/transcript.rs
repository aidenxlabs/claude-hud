use host::{Resources, execute, storage};
use protocol::Input;
use serde_json::json;
use std::fs;

#[test]
fn cold_transcript_keeps_rendering_until_all_1800_compactions_are_counted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let hud = storage::hud(&root);
    fs::create_dir_all(&hud).unwrap();
    storage::save(
        &hud.join("config.json"),
        &json!({"display":{"showTools":true,"showCompactions":true,"showSessionTokens":true}}),
    )
    .unwrap();
    let log = root.join("session.jsonl");
    let record = include_str!("../../../tests/golden/transcript.jsonl");
    fs::write(&log, format!("{record}\n").repeat(1800)).unwrap();
    let input = Input {
        stdin: json!({"transcript_path":log,"model":{"display_name":"Opus"},"context_window":{"used_percentage":45}}),
        command: vec![],
        facts: json!({}),
        columns: None,
        now: 1790856000000,
    };
    for _ in 0..8 {
        let mut resources = Resources::new(&root, &input, &[]);
        let out = execute(&input, &mut resources).unwrap();
        let lines = out.lines.join("\n");
        assert!(
            !out.failed && lines.contains("Opus") && lines.contains("45%"),
            "{lines}"
        );
        if lines.contains("Compactions: 1800") {
            // Repeated message IDs from the fixture must count only once.
            assert!(lines.contains("262k") && lines.contains("Edit"), "{lines}");
            return;
        }
        assert!(!lines.contains("Compactions:"), "partial count: {lines}");
    }
    panic!("transcript never caught up");
}
