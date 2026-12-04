//! `flex-register@1`: the operator's register is read closed and checked, and each provider's
//! view holds only its own entry and units and is still a valid register.

use crate::profiles::register;
use serde_json::{Value, json};
use std::{error::Error, path::PathBuf, process::Command};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const EXAMPLE: &str = include_str!("../../../fixtures/profiles/flex/flex-register@1.example.json");
const PROVIDER: &str = "9912345000007";

/// The example with a second provider and one unit of its own.
fn two_providers() -> Result<Value> {
    let mut data: Value = serde_json::from_str(EXAMPLE)?;
    let other = json!({"id": "9912345000014", "name": "Andere Flex GmbH", "uftp_domain": "other.example", "products": []});
    let mut unit = data.pointer("/units/0").cloned().ok_or("a unit")?;
    *unit.pointer_mut("/id").ok_or("id")? = json!("cu-0099");
    *unit.pointer_mut("/provider").ok_or("provider")? = json!("9912345000014");
    data.pointer_mut("/providers").and_then(Value::as_array_mut).ok_or("providers")?.push(other);
    data.pointer_mut("/units").and_then(Value::as_array_mut).ok_or("units")?.push(unit);
    Ok(data)
}

#[test]
fn the_umbrella_example_is_read_unchanged() -> Result {
    let r = register::read(serde_json::from_str(EXAMPLE)?)?;
    assert_eq!(serde_json::to_value(&r)?, serde_json::from_str::<Value>(EXAMPLE)?);
    Ok(())
}

#[test]
fn a_provider_sees_only_its_own_entry_and_units() -> Result {
    let r = register::read(two_providers()?)?;
    let view = r.view(PROVIDER).ok_or("listed")?;
    assert_eq!(view.providers.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [PROVIDER]);
    assert_eq!(view.units.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["cu-0001", "cu-0002"]);
    assert!(r.view("9900000000000").is_none(), "an unlisted party sees nothing");
    Ok(())
}

#[test]
fn an_inconsistent_register_is_refused() -> Result {
    let refused = |pointer: &str, value: Value| -> Result<String> {
        let mut data = two_providers()?;
        *data.pointer_mut(pointer).ok_or("pointer")? = value;
        Ok(register::read(data).err().ok_or("accepted")?.field)
    };
    assert_eq!(refused("/units/2/provider", json!("9999999999999"))?, "units[2].provider");
    assert_eq!(refused("/units/2/id", json!("cu-0001"))?, "units[2].id");
    assert_eq!(refused("/providers/1/id", json!(PROVIDER))?, "providers[1].id");
    assert_eq!(refused("/units/0/products/0/valid_until", json!("2026-01-01"))?, "units[0].products[0]");
    let mut extra = two_providers()?;
    extra.as_object_mut().ok_or("object")?.insert("surprise".into(), json!(1));
    assert!(register::read(extra).is_ok(), "open for reading: a minor addition is read past");
    Ok(())
}

/// A provider's view passes `check.py flex-register@1` when the umbrella checkout and `uv` are present.
#[test]
fn a_view_passes_the_umbrella_checker() -> Result {
    let umbrella =
        std::env::var_os("FMS_UMBRELLA").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"), PathBuf::from);
    let check = umbrella.join("contracts/check.py");
    if !check.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!("skipped: no umbrella checkout at {} or no uv", umbrella.display());
        return Ok(());
    }
    let view = register::read(two_providers()?)?.view(PROVIDER).ok_or("listed")?;
    let path = std::env::temp_dir().join(format!("fms-register-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_string_pretty(&view)?)?;
    let out = Command::new("uv").args(["run", "--quiet"]).arg(&check).arg("flex-register@1").arg(&path).output()?;
    std::fs::remove_file(&path)?;
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Ok(())
}
