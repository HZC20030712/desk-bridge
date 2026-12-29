use std::process::Command;

#[test]
fn missing_or_malformed_config_blocks_dispatch() {
    let binary = env!("CARGO_BIN_EXE_desk-bridge");
    for cmd in [
        "watch",
        "heal",
        "harden",
        "install-autostart",
        "cleanup-legacy",
        "doctor",
        "validate",
    ] {
        for path in ["Cargo.toml", "Cargo.toml/missing", ""] {
            let result = Command::new(binary)
                .args([cmd, "--config", path])
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(1), "{cmd}");
            assert!(result.stdout.is_empty());
        }
    }
}

#[test]
fn validates_example_without_system_changes() {
    assert!(
        Command::new(env!("CARGO_BIN_EXE_desk-bridge"))
            .args(["validate", "--config", "desk-bridge.example.toml"])
            .output()
            .unwrap()
            .status
            .success()
    );
}
