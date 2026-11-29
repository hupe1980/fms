//! Resolve one feeder's declared inventory into electrical premises and addressable control targets.
use crate::model::{Connection, ConnectionId, ControlMode, Device, DeviceKind, NodeId, SCOPE_START, SrId, THRESHOLD};
use crate::rules::{Floor, RuleSet};
use crate::units::Kw;
use jiff::{
    SignedDuration,
    civil::{Date, date},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// An electrical connection with a declared physical inventory and explicit target membership.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Premises {
    /// Meter identity.
    pub id: ConnectionId,
    /// Electrical connection point on the feeder.
    pub node: NodeId,
    area: String,
    postcode: String,
    /// Connection rating in kW.
    pub fuse: Kw,
    devices: Vec<Installed>,
    targets: Vec<Route>,
}

impl Premises {
    /// All installed devices, including equipment outside the control scheme.
    /// Each entry gives its local ID, kind, nameplate power and commissioning date.
    pub fn installed_devices(&self) -> impl Iterator<Item = (&str, &'static str, Kw, Date)> {
        self.devices.iter().map(|d| {
            let kind = match &d.kind {
                Kind::Controlled(kind) => kind.label(),
                Kind::Outside(Outside::NightStorage) => "night storage",
                Kind::Outside(Outside::Other) => "other",
            };
            (d.id.as_str(), kind, d.nominal, d.commissioned)
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    id: ConnectionId,
    mode: ControlMode,
    resource: Option<SrId>,
    members: Vec<String>,
    #[serde(default)]
    relay_only: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    id: String,
    operator: String,
    kind: Kind,
    nominal: Kw,
    commissioned: Date,
    participation: Basis,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Kind {
    Controlled(DeviceKind),
    Outside(Outside),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Outside {
    NightStorage,
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "basis", rename_all = "kebab-case", deny_unknown_fields)]
enum Basis {
    Standard,
    Legacy { reduced_charge: bool, evidence: String, transfer: Option<Transfer> },
    TechnicalException { cannot_control_evidence: String, unreasonable_retrofit_evidence: String },
    SpecialRights { evidence: String },
    NonSpaceThermal { evidence: String },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    on: Date,
    evidence: String,
}

#[derive(Debug, Serialize)]
struct Eligibility {
    device: String,
    operator: String,
    evidence: Vec<String>,
    commissioned: Date,
    effective_from: Option<Date>,
    basis: &'static str,
}

impl Installed {
    fn eligibility(&self) -> Result<Eligibility, &'static str> {
        use Basis::{Legacy, NonSpaceThermal, SpecialRights, Standard, TechnicalException};
        let new = self.commissioned >= SCOPE_START;
        let (start, basis) = match (&self.kind, &self.participation) {
            (Kind::Outside(_), Legacy { transfer: Some(_), .. }) => return Err("§10.4 transfer requires a §2.4 device"),
            (_, Legacy { evidence, .. }) if new || evidence.trim().is_empty() => return Err("§10.1 history needs pre-2024 commissioning and a record"),
            (Kind::Outside(Outside::NightStorage), Legacy { reduced_charge: true, .. }) => (None, "§10.2.b legacy night storage"),
            (Kind::Outside(_), Standard) if !new => return Err("pre-2024 inventory requires a legacy history record"),
            (Kind::Outside(_), Legacy { .. } | Standard) => (None, "outside §2.4"),
            (Kind::Controlled(_), Standard) if new => (Some(self.commissioned), "§3.1.b"),
            (Kind::Controlled(_), Legacy { reduced_charge, transfer, .. }) => {
                let mandatory = reduced_charge.then_some(date(2029, 1, 1));
                if let Some(t) = transfer {
                    if t.evidence.trim().is_empty() || t.on < SCOPE_START || mandatory.is_some_and(|m| t.on >= m) {
                        return Err("§10.4 needs an evidenced transfer in the voluntary period");
                    }
                    (Some(t.on), "§10.4 voluntary transfer")
                } else if mandatory.is_some() {
                    (mandatory, "§10.1 / §10.2.a legacy reduced charge")
                } else {
                    (None, "§10.3 legacy without reduced charge")
                }
            }
            (Kind::Controlled(_), TechnicalException { cannot_control_evidence, unreasonable_retrofit_evidence })
                if self.commissioned <= date(2026, 12, 31)
                    && !cannot_control_evidence.trim().is_empty()
                    && !unreasonable_retrofit_evidence.trim().is_empty() =>
            {
                (None, "§10.6.a–c")
            }
            (Kind::Controlled(DeviceKind::ChargingPoint), SpecialRights { evidence }) if !evidence.trim().is_empty() => (None, "§3.1.b.aa"),
            (Kind::Controlled(k), NonSpaceThermal { evidence }) if k.is_thermal() && !evidence.trim().is_empty() => (None, "§3.1.b.bb"),
            _ => return Err("participation basis conflicts with the device, date or required evidence"),
        };
        let evidence = match &self.participation {
            Standard => vec![],
            Legacy { evidence, transfer, .. } => std::iter::once(evidence.clone()).chain(transfer.iter().map(|t| t.evidence.clone())).collect(),
            TechnicalException { cannot_control_evidence, unreasonable_retrofit_evidence } => {
                vec![cannot_control_evidence.clone(), unreasonable_retrofit_evidence.clone()]
            }
            SpecialRights { evidence } | NonSpaceThermal { evidence } => vec![evidence.clone()],
        };
        Ok(Eligibility { operator: self.operator.clone(), evidence, device: self.id.clone(), commissioned: self.commissioned, effective_from: start, basis })
    }
}

/// Validated, deterministic feeder mappings shared by preview and the decision engine.
#[derive(Debug)]
pub struct Commissioning {
    pub(crate) electrical: Vec<Connection>,
    pub(crate) targets: Vec<(ConnectionId, Connection)>,
    inventory: BTreeMap<ConnectionId, Vec<Eligibility>>,
}

/// Target floor and membership at the requested decision date.
#[derive(Debug, Serialize)]
pub struct TargetPreview<'a> {
    premises: &'a ConnectionId,
    target: &'a ConnectionId,
    resource: Option<&'a SrId>,
    relay_only: bool,
    mode: ControlMode,
    members: Vec<&'a str>,
    units: Vec<crate::model::SteuVe>,
    floor: Option<Floor>,
}

/// Resolve all routes or return a review diagnostic before creating a dispatch tracker.
///
/// # Errors
/// Returns the first ambiguous assignment, inconsistent eligibility claim or invalid identifier.
impl Commissioning {
    /// Validate feeder-wide identities, eligibility evidence and full membership of each legal unit.
    ///
    /// # Errors
    /// Reports the offending premises and inventory or route item.
    pub fn resolve(sites: &[Premises]) -> Result<Self, String> {
        let mut out = Self { electrical: vec![], targets: vec![], inventory: BTreeMap::new() };
        let ids: BTreeSet<_> = sites.iter().map(|s| &s.id).collect();
        if ids.len() != sites.len() {
            return Err("duplicate electrical premises".into());
        }
        let mut targets = BTreeSet::new();
        let mut resources = BTreeSet::new();
        for s in sites {
            let fail = |msg: String| format!("premises {}: {msg}", s.id);
            if s.id.0.trim().is_empty() || s.node.0.trim().is_empty() || !s.fuse.0.is_finite() || s.fuse.0 <= 0.0 {
                return Err(fail("name, node and positive fuse rating required".into()));
            }
            let mut inventory = Vec::new();
            let mut devices = BTreeMap::new();
            let mut known = BTreeSet::new();
            for d in &s.devices {
                if d.id.trim().is_empty() || d.operator.trim().is_empty() || !d.nominal.0.is_finite() || d.nominal.0 <= 0.0 || !known.insert(&d.id) {
                    return Err(fail(format!("invalid or duplicate device {:?}, operator or rating", d.id)));
                }
                let eligibility = d.eligibility().map_err(|e| fail(format!("device {}: {e}", d.id)))?;
                if let (Kind::Controlled(kind), Some(start)) = (&d.kind, eligibility.effective_from) {
                    devices.insert(
                        d.id.clone(),
                        Device {
                            id: d.id.clone(),
                            operator: d.operator.clone(),
                            kind: *kind,
                            nominal: d.nominal,
                            commissioned: d.commissioned,
                            participates_from: Some(start),
                            opted_in: false,
                            exempt: false,
                        },
                    );
                }
                inventory.push(eligibility);
            }
            inventory.sort_by(|a, b| a.device.cmp(&b.device));

            let site = Connection {
                id: s.id.clone(),
                resource: None,
                node: s.node.clone(),
                mode: ControlMode::Ems,
                area: s.area.clone(),
                postcode: s.postcode.clone(),
                devices: devices.values().cloned().collect(),
                relay_only: false,
                failsafe: None,
                failsafe_for: SignedDuration::from_hours(2),
                fuse: s.fuse,
            };
            // Group the physical inventory before checking the routing partition. Eligibility can
            // start later; every eventual member must have a route before it becomes dispatchable.
            let units = site.steuve(Date::MAX);
            let mut unit_of = BTreeMap::new();
            for (index, unit) in units.iter().enumerate() {
                for member in &unit.members {
                    unit_of.insert(member.as_str(), index);
                }
            }
            // A small thermal device enters scope only once its operator's group
            // passes 4.2 kW. Earlier members share that first qualifying date.
            let mut qualified = BTreeMap::new();
            for unit in &units {
                let mut parts: Vec<_> = unit.members.iter().filter_map(|id| devices.get(id)).collect();
                parts.sort_by_key(|d| d.active_from());
                let mut sum = Kw::ZERO;
                if let Some(first) = parts.iter().find(|d| {
                    sum += d.nominal;
                    sum > THRESHOLD
                }) {
                    for d in &parts {
                        qualified.insert(&d.id, first.active_from().max(d.active_from()));
                    }
                }
            }
            for item in &mut inventory {
                if item.effective_from.is_some() {
                    item.effective_from = qualified.get(&item.device).copied().flatten();
                    if item.effective_from.is_none() {
                        item.basis = "below §2.4 threshold";
                    }
                }
            }
            out.inventory.insert(s.id.clone(), inventory);
            let template = Connection { devices: Vec::new(), ..site.clone() };
            let mut assigned = BTreeSet::new();
            let mut owners = BTreeMap::new();
            for t in &s.targets {
                if t.id.0.trim().is_empty() || (ids.contains(&t.id) && (t.id != s.id || s.targets.len() != 1)) || !targets.insert(&t.id) || t.members.is_empty()
                {
                    return Err(fail(format!("ambiguous or empty target {}", t.id)));
                }
                if let Some(sr) = &t.resource
                    && !resources.insert(sr.as_str())
                {
                    return Err(fail(format!("duplicate market resource {sr}")));
                }
                let mut target = template.clone();
                target.id = t.id.clone();
                target.resource = t.resource.clone();
                target.mode = t.mode;
                target.relay_only = t.relay_only;
                let mut groups = BTreeSet::new();
                for id in &t.members {
                    let unit = unit_of.get(id.as_str()).ok_or_else(|| fail(format!("target {}: unknown or ineligible member {id}", t.id)))?;
                    if !assigned.insert(id.as_str()) {
                        return Err(fail(format!("duplicate membership for {id}")));
                    }
                    if owners.insert(*unit, &t.id).is_some_and(|prev| prev != &t.id) {
                        return Err(fail(format!("§2.4.2 group containing {id} is split across targets")));
                    }
                    groups.insert(*unit);
                    target.devices.push(devices.get(id).ok_or_else(|| fail(format!("unknown member {id}")))?.clone());
                }
                if t.mode == ControlMode::Direct && groups.len() != 1 {
                    return Err(fail(format!("direct target {} must address exactly one §2.4 unit", t.id)));
                }
                target.devices.sort_by(|a, b| a.id.cmp(&b.id));
                out.targets.push((s.id.clone(), target));
            }
            if let Some(id) = unit_of.keys().find(|id| !assigned.contains(**id)) {
                return Err(fail(format!("missing target for device {id}")));
            }
            out.electrical.push(site);
        }
        out.targets.sort_by(|a, b| a.1.id.cmp(&b.1.id));
        Ok(out)
    }

    /// Resolved control targets in stable target order, paired with their electrical premises.
    pub fn targets(&self) -> impl Iterator<Item = (&ConnectionId, &Connection)> {
        self.targets.iter().map(|(premises, target)| (premises, target))
    }

    /// Machine-readable eligibility, effective dates, membership and dated floor explanations.
    pub fn preview(&self, rules: &RuleSet, on: Date) -> impl Serialize + '_ {
        let targets: Vec<_> = self
            .targets
            .iter()
            .map(|(parent, t)| TargetPreview {
                premises: parent,
                target: &t.id,
                resource: t.resource.as_ref(),
                relay_only: t.relay_only,
                mode: t.mode,
                members: t.devices.iter().map(|d| d.id.as_str()).collect(),
                units: t.steuve(on),
                floor: rules.floor(t, on),
            })
            .collect();
        #[derive(Serialize)]
        struct Preview<'a> {
            on: Date,
            inventory: &'a BTreeMap<ConnectionId, Vec<Eligibility>>,
            targets: Vec<TargetPreview<'a>>,
        }
        Preview { on, inventory: &self.inventory, targets }
    }
}
