//! Administrator-supplied navigation between independently hosted reviews.
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs::File, io::Read, path::Path};

const MAX_BYTES: u64 = 512 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Directory {
    version: u32,
    stations: Vec<Station>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Station {
    id: String,
    name: String,
    feeders: Vec<Feeder>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Feeder {
    id: String,
    name: String,
    origin: String,
}

fn label(value: &str) -> bool {
    !value.is_empty() && value == value.trim() && value.len() <= 160 && !value.chars().any(char::is_control)
}

fn origin(value: &str) -> Option<String> {
    let (scheme, authority) = value.strip_suffix('/').unwrap_or(value).split_once("://")?;
    if authority.is_empty() || authority.contains(['/', '@', '?', '#', '\\', '%']) || authority.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let loopback = url.host_str().and_then(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok()).is_some_and(|ip| ip.is_loopback());
    (scheme == "https" || (scheme == "http" && loopback)).then(|| url.origin().ascii_serialization())
}

impl Directory {
    pub(super) fn load(path: &Path, local_feeder: &str) -> super::Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("station directory exceeds 512 KiB".into());
        }
        let mut directory: Self = serde_json::from_slice(&bytes)?;
        directory.validate(local_feeder)?;
        Ok(directory)
    }

    pub(super) fn check_local_origin(&self, local: &str, public: &str) -> super::Result<()> {
        if let Some(entry) = self.stations.iter().flat_map(|station| &station.feeders).find(|entry| entry.origin == local || entry.origin == public) {
            return Err(format!("use / for the hosting desk (feeder {})", entry.id).into());
        }
        Ok(())
    }

    fn validate(&mut self, local_feeder: &str) -> super::Result<()> {
        if self.version != 1 || !(1..=256).contains(&self.stations.len()) {
            return Err("expected directory version 1 and 1–256 stations".into());
        }
        let mut stations = HashSet::new();
        let mut feeders = HashSet::new();
        let mut origins = HashSet::new();
        for station in &mut self.stations {
            if !label(&station.id) || !label(&station.name) || !stations.insert(&station.id) || station.feeders.is_empty() {
                return Err(format!("invalid, repeated or empty station: {}", station.id).into());
            }
            for feeder in &mut station.feeders {
                if !label(&feeder.id) || !label(&feeder.name) || !feeders.insert(&feeder.id) || feeders.len() > 1024 {
                    return Err(format!("invalid or repeated feeder, or directory exceeds 1024 feeders: {}", feeder.id).into());
                }
                if feeder.origin == "/" {
                    if feeder.id != local_feeder {
                        return Err(format!("local feeder {} differs from loaded replay {local_feeder}", feeder.id).into());
                    }
                } else {
                    feeder.origin = origin(&feeder.origin).ok_or_else(|| format!("expected a bare HTTPS or loopback HTTP origin for feeder {}", feeder.id))?;
                }
                if !origins.insert(&feeder.origin) {
                    return Err(format!("repeated desk origin for feeder {}", feeder.id).into());
                }
            }
        }
        Ok(())
    }
}
