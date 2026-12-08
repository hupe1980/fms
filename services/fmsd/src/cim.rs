//! Offline commissioning of one operator-supplied feeder extract.
use crate::hex;
use clap::Args;
use fms_adapters::cim::{self, Bindings};
use fms_core::rules::RuleSet;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fmt::Display,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const MAX_BINDINGS_BYTES: usize = 128 * 1024;

#[derive(Args)]
pub(super) struct Options {
    /// A local CGMES 3.0 CoreEquipment-EU RDF/XML feeder extract (up to 8 MiB).
    #[arg(long, value_name = "FILE")]
    model: PathBuf,
    /// The feeder's CGMES 3.0 GeographicalLocation-EU document (WGS 84): a point for the
    /// transformer and a route for every line section, drawn as a map in the desk.
    #[arg(long, value_name = "FILE")]
    locations: Option<PathBuf>,
    /// Feeder label, revision, transformer boundary, nominal kV and explicit equipment kW limits.
    #[arg(long, value_name = "FILE")]
    bindings: PathBuf,
    /// Atomically create this new feeder model after validation. Omit to preview the import.
    #[arg(long, value_name = "NEW_FILE")]
    out: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommissionedFeeder {
    feeder: String,
    topology_revision: String,
    grid: Bindings,
}

fn read_regular(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        File::from(open(path, OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?)
    };
    #[cfg(not(unix))]
    let file = {
        if !std::fs::symlink_metadata(path)?.is_file() {
            return Err(io::Error::other("expected a regular input file"));
        }
        File::open(path)?
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("expected a regular input file"));
    }
    let too_large = || io::Error::other(format!("input exceeds {max} bytes"));
    if meta.len() > max as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(too_large());
    }
    Ok(bytes)
}

fn issue(code: &str, object: &str, message: impl Display) -> Value {
    json!({"code": code, "object": object, "message": message.to_string().chars().take(512).collect::<String>()})
}

fn parse_bindings(bytes: &[u8]) -> Result<CommissionedFeeder, Value> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let bindings: CommissionedFeeder = serde_path_to_error::deserialize(&mut de).map_err(|e| issue("invalid-bindings", "bindings", e))?;
    de.end().map_err(|e| issue("invalid-bindings", "bindings", e))?;
    for (field, label) in [("feeder", &bindings.feeder), ("topology_revision", &bindings.topology_revision)] {
        if label.trim().is_empty() || label.trim() != label || label.chars().count() > 128 || label.chars().any(char::is_control) {
            return Err(issue("invalid-bindings", field, "supply a label of 1–128 printable characters without leading or trailing whitespace"));
        }
    }
    Ok(bindings)
}

fn import(options: &Options, report: &mut Map<String, Value>) -> Result<(), Value> {
    let model = read_regular(&options.model, cim::MAX_XML_BYTES).map_err(|e| issue("model-read", "model", e))?;
    report.insert("model_sha256".into(), json!(hex(&Sha256::digest(&model))));
    let bindings = read_regular(&options.bindings, MAX_BINDINGS_BYTES).map_err(|e| issue("bindings-read", "bindings", e))?;
    report.insert("bindings_sha256".into(), json!(hex(&Sha256::digest(&bindings))));
    let bindings = parse_bindings(&bindings)?;
    let locations = match &options.locations {
        Some(path) => {
            let bytes = read_regular(path, cim::MAX_XML_BYTES).map_err(|e| issue("locations-read", "locations", e))?;
            report.insert("locations_sha256".into(), json!(hex(&Sha256::digest(&bytes))));
            Some(bytes)
        }
        None => None,
    };
    let imported = cim::import_grid(&model, locations.as_deref(), &bindings.grid).map_err(|e| json!(e))?;
    let mut export = json!({
        "schema_version": 2, "feeder": bindings.feeder, "topology_revision": bindings.topology_revision,
        "assignments_revision": "unassigned", "rule_set": RuleSet::bk6_22_300().name, "power_unit": "kW",
        "grid": imported.grid, "asset_names": imported.asset_names, "connections": [], "rows": []
    });
    if let (false, Some(fields)) = (imported.locations.is_empty(), export.as_object_mut()) {
        fields.insert("locations".into(), json!(imported.locations));
    }
    let mut bytes = serde_json::to_vec_pretty(&export).map_err(|e| issue("export-format", "export", e))?;
    bytes.push(b'\n');
    crate::intake::validate_commissioning_model(&bytes).map_err(|e| issue("export-invalid", "export", e))?;
    report.insert("export_sha256".into(), json!(hex(&Sha256::digest(&bytes))));
    report.insert("feeder".into(), json!(bindings.feeder));
    report.insert("topology_revision".into(), json!(bindings.topology_revision));
    report.insert("grid".into(), json!(imported.grid));
    report.insert("asset_names".into(), json!(imported.asset_names));
    report.insert("placed".into(), json!(imported.locations.len()));
    if let Some(path) = &options.out {
        crate::intake::write_new(path, &bytes).map_err(|e| issue("output-create", "out", e))?;
        report.insert("written".into(), json!(true));
    }
    Ok(())
}

pub(super) fn run(options: &Options) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut report = Map::from_iter([("profile".into(), json!(cim::PROFILE)), ("written".into(), json!(false))]);
    let result = match import(options, &mut report) {
        Ok(()) => {
            report.insert("status".into(), json!("ready"));
            ExitCode::SUCCESS
        }
        Err(diagnostic) => {
            report.insert("status".into(), json!("needs-review"));
            report.insert("diagnostic".into(), diagnostic);
            ExitCode::FAILURE
        }
    };
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, &report)?;
    writeln!(output)?;
    Ok(result)
}
