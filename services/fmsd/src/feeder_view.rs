//! Scoped read model for the feeder model that supplied a replay.
use fms_core::{
    commission::{Commissioning, Premises},
    prelude::*,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize, Serialize)]
struct Device {
    id: String,
    kind: String,
    nominal_kw: Kw,
    commissioned: jiff::civil::Date,
}
#[derive(Deserialize, Serialize)]
struct Target {
    id: ConnectionId,
    mode: ControlMode,
    resource: Option<SrId>,
    members: Vec<String>,
}
impl From<&Connection> for Target {
    fn from(c: &Connection) -> Self {
        Self { id: c.id.clone(), mode: c.mode, resource: c.resource.clone(), members: c.devices.iter().map(|d| d.id.clone()).collect() }
    }
}
#[derive(Deserialize, Serialize)]
pub(super) struct Site {
    pub id: ConnectionId,
    node: NodeId,
    fuse_kw: Kw,
    devices: Vec<Device>,
    targets: Vec<Target>,
}
impl Site {
    fn matches(&self, term: &str) -> bool {
        let has = |v: &str| v.to_lowercase().contains(term);
        has(&self.id.0)
            || has(&self.node.0)
            || self.devices.iter().any(|d| has(&d.id) || has(&d.kind))
            || self.targets.iter().any(|t| has(&t.id.0) || t.resource.as_ref().is_some_and(|r| has(r.as_ref())))
    }
}
#[derive(Deserialize, Serialize)]
pub(super) struct Catalog {
    grid: GridSpec,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asset_names: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locations: BTreeMap<String, Vec<[f64; 2]>>,
    configuration: Value,
    sites: BTreeMap<ConnectionId, Site>,
}
impl Catalog {
    fn new(grid: GridSpec, rules: &RuleSet, topology: &str, assignments: &str) -> Self {
        let configuration = json!({
            "rule_set":rules.name, "topology_revision":topology, "assignments_revision":assignments,
            "max_switch_share":rules.max_switch_share,"trigger":rules.trigger, "max_data_age_seconds":rules.max_data_age.as_secs(), "command_seconds":rules.command_duration.as_secs(),
            "ack_seconds":rules.ack_timeout.as_secs(), "max_attempts":rules.max_attempts
        });
        Self { grid, asset_names: BTreeMap::new(), locations: BTreeMap::new(), configuration, sites: BTreeMap::new() }
    }
    pub fn commissioned(grid: &GridSpec, rules: &RuleSet, topology: &str, assignments: &str, raw: &[Premises], layout: &Commissioning) -> Self {
        let mut catalog = Self::new(grid.clone(), rules, topology, assignments);
        for site in raw {
            let devices = site
                .installed_devices()
                .map(|(id, kind, nominal_kw, commissioned)| Device { id: id.into(), kind: kind.into(), nominal_kw, commissioned })
                .collect();
            catalog.sites.insert(site.id.clone(), Site { id: site.id.clone(), node: site.node.clone(), fuse_kw: site.fuse, devices, targets: vec![] });
        }
        for (id, target) in layout.targets() {
            if let Some(site) = catalog.sites.get_mut(id) {
                site.targets.push(Target::from(target));
            }
        }
        catalog
    }
    pub fn overview(&self) -> Value {
        let mut counts = BTreeMap::<&NodeId, usize>::new();
        for site in self.sites.values() {
            *counts.entry(&site.node).or_default() += 1;
        }
        let mut overview = json!({"grid":self.grid,"asset_names":self.asset_names,"configuration":self.configuration,"premises_count":self.sites.len(),
            "device_count":self.sites.values().map(|s|s.devices.len()).sum::<usize>(),"premises_by_node":counts});
        if let (false, Some(fields)) = (self.locations.is_empty(), overview.as_object_mut()) {
            fields.insert("locations".into(), json!(self.locations));
        }
        overview
    }
    pub fn premises(&self, query: &str, node: Option<&str>, premises: Option<&str>, offset: usize, page: usize) -> Value {
        let term = query.trim().to_lowercase();
        let matches: Vec<_> = self
            .sites
            .values()
            .filter(|s| premises.is_none_or(|id| s.id.0 == id) && node.is_none_or(|n| n == s.node.0) && (term.is_empty() || s.matches(&term)))
            .collect();
        let end = offset.saturating_add(page).min(matches.len());
        json!({"total":matches.len(),"items":matches.get(offset..end).unwrap_or_default(),"next_offset":(end < matches.len()).then_some(end)})
    }
}
