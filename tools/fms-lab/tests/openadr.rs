//! Run the lab through its public command with a proxy configured for HTTP.
use std::process::Command;

#[test]
fn keeps_local_bearers_off_the_http_proxy() -> Result<(), Box<dyn std::error::Error>> {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_fms-lab"));
    cli.arg("openadr-site-cap").env_remove("REQUEST_METHOD");
    for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        cli.env(name, "http://127.0.0.1:1");
    }
    cli.env("NO_PROXY", "").env("no_proxy", "");
    let blocked = cli.output()?;
    assert!(!blocked.status.success());
    assert!(blocked.stdout.is_empty());
    assert!(String::from_utf8(blocked.stderr)?.contains("add 127.0.0.1 to NO_PROXY"));
    cli.env("NO_PROXY", "127.0.0.1");
    let release = |name: &str| -> Result<String, Box<dyn std::error::Error>> {
        let package = Command::new(env!("CARGO")).args(["pkgid", "--offline", "--locked", "-p", name]).output()?;
        assert!(package.status.success(), "{}", String::from_utf8_lossy(&package.stderr));
        let package = String::from_utf8(package.stdout)?;
        let (_, version) = package.trim().rsplit_once(&format!("{name}@")).ok_or("missing release in Cargo package ID")?;
        Ok(format!("{name} {version}"))
    };
    let (release, decoder) = (release("openadr")?, release("flexibility")?);
    for missed in [false, true] {
        if missed {
            cli.arg("--missed");
        }
        let run = cli.output()?;
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let record: serde_json::Value = serde_json::from_slice(&run.stdout)?;
        assert_eq!(record.get("peer_decoder").and_then(|s| s.as_str()), Some(decoder.as_str()));
        assert_eq!(record.pointer("/peer_status").and_then(|s| s.as_str()), Some("EVENT_RECEIVED"));
        for role in ["publisher_version", "peer_version"] {
            assert_eq!(record.get(role).and_then(|s| s.as_str()), Some(release.as_str()));
        }
        let cap = record.pointer("/cap_kw").and_then(|s| s.as_f64()).ok_or("no cap")?;
        assert_eq!(cap, 7.56);
        assert_eq!(record.pointer("/samples/1/comparison_kw").and_then(|s| s.as_f64()), Some(9.0));
        let at_start = record.pointer("/samples/1/target_kw").and_then(|s| s.as_f64()).ok_or("no meter")?;
        assert_eq!(at_start, if missed { 14.0 } else { cap });
    }
    Ok(())
}
