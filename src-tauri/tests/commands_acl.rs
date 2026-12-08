#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use serde_json::Value;

fn quoted_names(source: &str, marker: &str, terminator: &str) -> Vec<String> {
    let start = source
        .find(marker)
        .unwrap_or_else(|| panic!("missing marker {marker}"));
    let content = source[start + marker.len()..]
        .split_once(terminator)
        .map(|(content, _)| content)
        .unwrap_or_else(|| panic!("missing terminator {terminator} after {marker}"));
    content
        .split('"')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, value)| value.to_owned())
        .collect()
}

#[test]
fn every_collected_command_has_a_generated_and_granted_allow_permission() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_rs = fs::read_to_string(root.join("src/lib.rs")).expect("read lib.rs");
    let build_rs = fs::read_to_string(root.join("build.rs")).expect("read build.rs");
    let capability: Value = serde_json::from_slice(
        &fs::read(root.join("capabilities/main.json")).expect("read main capability"),
    )
    .expect("parse capability");

    let collect_start = lib_rs
        .find("collect_commands![")
        .expect("collect_commands list")
        + "collect_commands![".len();
    let collect_body = lib_rs[collect_start..]
        .split_once("])")
        .map(|(body, _)| body)
        .expect("close collect_commands list");
    let commands = collect_body
        .split(',')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| path.rsplit("::").next().unwrap_or(path).to_owned())
        .collect::<Vec<_>>();
    assert!(!commands.is_empty(), "at least one command is registered");

    let generated = quoted_names(&build_rs, ".commands(&[", "])");
    let permissions = capability["permissions"]
        .as_array()
        .expect("capability permissions array")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();

    for command in commands {
        let permission = format!("allow-{}", command.replace('_', "-"));
        assert!(
            generated.contains(&command),
            "{command} is registered but has no generated AppManifest permission"
        );
        assert!(
            permissions.iter().any(|value| value.ends_with(&permission)),
            "{command} is registered but {permission} is not granted in main.json"
        );
    }
}
