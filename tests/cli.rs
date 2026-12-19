use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn ocstream() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ocstream"))
}

#[test]
fn cli_version_reports_own_version_and_usage_errors() {
    let output = ocstream().arg("version").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        stdout.trim(),
        format!("OpenCapture Stream {}", env!("CARGO_PKG_VERSION"))
    );

    let output = ocstream().arg("--version").output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        stdout.trim()
    );

    // Missing/unknown commands exit 64 with usage text on stderr.
    for args in [vec![], vec!["bogus"], vec!["serve"], vec!["gen-config"]] {
        let output = ocstream().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(64), "args {args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("usage: ocstream"),
            "args {args:?} should print usage"
        );
    }

    // Invalid ports exit 64 before attempting to bind.
    for port in ["0", "70000", "not-a-port"] {
        let output = ocstream().args(["serve", port]).output().unwrap();
        assert_eq!(output.status.code(), Some(64), "port {port}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("port must be"),
            "port {port} should produce a port error"
        );
    }
}

#[test]
fn cli_gen_config_writes_valid_config_document() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "ocstream-gen-config-{}-{stamp}.json",
        std::process::id()
    ));
    let _ = fs::remove_file(&path);

    let output = ocstream().arg("gen-config").arg(&path).output().unwrap();
    assert!(
        output.status.success(),
        "gen-config failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("wrote"));

    let text = fs::read_to_string(&path).expect("generated config exists");
    let _ = fs::remove_file(&path);
    let value: serde_json::Value = serde_json::from_str(&text).expect("config is valid JSON");

    assert_eq!(value["product"]["id"], "stream");
    assert_eq!(value["product"]["display_name"], "OpenCapture Stream");
    assert_eq!(
        value["product"]["service_name"],
        "OpenCapture Stream Service"
    );
    assert_eq!(value["product"]["exe_name"], "ocstream.exe");
    assert_eq!(value["product"]["install_dir"], "Stream Server");
    assert_eq!(value["product"]["requirement_prefix"], "LV-");
    assert_eq!(
        value["product"]["persistence_service"],
        "OpenCapture Persistence Service"
    );

    let outputs = ocstream::S3OutputConfig::from_json(&value["outputs"]).unwrap();
    assert!(outputs.validate().is_ok());
    assert_eq!(value["outputs"]["mode"], "push");

    let snmp = ocstream::SnmpAgentConfig::from_json(&value["snmp"]).unwrap();
    assert!(snmp.validate().is_ok());
    assert_eq!(value["snmp"]["enabled"], false);

    let oids = ocstream::OidMap::from_json(&value["snmp_oids"]).unwrap();
    assert!(oids.validate().is_ok());
    assert_eq!(oids, ocstream::OidMap::placeholder());
}

#[test]
fn cli_serve_rejects_corrupt_state_file_without_overwriting_it() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ocstream-cli-corrupt-{}-{stamp}",
        std::process::id()
    ));
    // Point the CLI at a nested state file via the env override: it must refuse
    // to start on the corrupt file and leave it byte-for-byte unchanged.
    let path = dir.join("nested").join("state.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let corrupt = "{ definitely not json";
    fs::write(&path, corrupt).unwrap();

    let output = ocstream()
        .args(["serve", "1"])
        .env("OCSTREAM_STATE_PATH", &path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot load state"), "{stderr}");
    assert!(stderr.contains("state.json"), "{stderr}");
    assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);

    // A structurally invalid (but valid JSON) document is also rejected.
    let bad = r#"{"format_version": 1, "channels": 5}"#;
    fs::write(&path, bad).unwrap();
    let output = ocstream()
        .args(["serve", "1"])
        .env("OCSTREAM_STATE_PATH", &path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fs::read_to_string(&path).unwrap(), bad);

    let _ = fs::remove_dir_all(&dir);
}
