//! Rule sets: the dated, cited parameters the engine executes, and the Mindestleistung.
//!
//! A rule set is data. A new Festlegung edition, a DSO's own parameters or the end of a
//! transitional regime is a new value, never a branch in the engine.

use crate::model::{Connection, ControlMode, DeviceKind, Grouping, SteuVe, THRESHOLD};
use crate::units::{Kw, PerUnit};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, ToSpan};
use metering::grid::para14a::{self as p14a, Anlage, GzfStufe, Para14aConfig, Para14aParameters, SteuVeFallgruppe};
use metering::rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::{Deserialize, Serialize};

/// The lowest voltage DIN EN 50160 permits (−10 % of nominal).
const V_PERMITTED: PerUnit = PerUnit(0.90);

/// The highest voltage at which control may act: 80 % of the permitted drop, −8 % of nominal
/// (FNN Hinweis 2c v1.0, Bild 1). A customer whose voltage stays above it is never limited.
pub const V_EARLIEST: PerUnit = PerUnit(0.92);

/// Under which regime a reduction is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Regime {
    /// Ziff. 4: on a determined grid state, only as far and as long as necessary.
    Netzorientiert,
    /// Ziff. 10.5: on planning data, transitional, at most two hours a day.
    Praeventiv,
}

impl Regime {
    /// The word the publication uses.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Regime::Netzorientiert => "netzorientiert",
            Regime::Praeventiv => "präventiv",
        }
    }
}

/// Which SteuVE take part in relieving a congestion (Ziff. 4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Selection {
    /// Every SteuVE of the Netzbereich, as Ziff. 4.3 Satz 2 presumes they all relieve equally.
    Netzbereich,
    /// Only the SteuVE electrically behind the congested asset — a DSO's narrower reading.
    Downstream,
}

/// What a voltage at a customer's node is reckoned from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoltageReference {
    /// A busbar at nominal: only the drop along the feeder counts.
    Nominal,
    /// The busbar as the station measures it, on its lowest phase, so the band is judged on what
    /// customers get (DIN EN 50160). Without a fresh reading of all three phases, as `Nominal`.
    Measured,
}

/// The parameters of one regime, valid over an interval, with the source they come from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleSet {
    /// A stable name recorded with every command, e.g. `bk6-22-300/netzorientiert/fnn-2025-03`.
    pub name: String,
    /// The documents and clauses the numbers come from.
    pub source: String,
    /// The regime this set authorises.
    pub regime: Regime,
    /// First day on which it authorises commands.
    pub valid_from: Date,
    /// Last day on which it authorises commands, if it ends.
    pub valid_until: Option<Date>,

    /// Ziff. 4.5.1: the minimum per SteuVE (4,2 kW).
    pub min_per_device: Kw,
    /// Ziff. 4.5.1: above this, a heat pump or cooling is owed a share instead (11 kW).
    pub large_thermal: Kw,
    /// Ziff. 4.5.1: the share a large heat pump or cooling is owed (0,4).
    pub large_thermal_share: f64,
    /// Ziff. 4.5.2: Gleichzeitigkeitsfaktor by number of SteuVE; the last entry holds beyond.
    pub gzf: Vec<(u32, f64)>,

    /// Which heat pumps and cooling units count as one SteuVE (Ziff. 2.4.2).
    pub grouping: Grouping,
    /// Who is drawn on (Ziff. 4.3).
    pub selection: Selection,
    /// FNN Hinweis 2c: act from this share of the permissible loading or voltage drop (≥ 0,8).
    pub trigger: f64,
    /// Reductions aim at `trigger · rating · (1 − margin)`.
    pub margin: f64,
    /// What the voltage at a node is reckoned from.
    pub voltage_reference: VoltageReference,
    /// The lowest permitted voltage: control acts once `trigger` of the drop to it is used up.
    pub v_min: PerUnit,
    /// One-sided z-score: act only if the estimate exceeds the trigger at this confidence.
    pub confidence_z: f64,
    /// FNN Hinweis 2e: the state is determined only if its 99th-percentile error is within
    /// this share of the rating for current (10 %) …
    pub accuracy_current: f64,
    /// … and within this many p.u. for voltage (2 %).
    pub accuracy_voltage: f64,
    /// Netzorientiert demands a determined state; präventiv rests on planning data.
    pub require_determined: bool,
    /// Maximum measurement age accepted by the estimator. The field adapter separately tracks result-to-issue delay.
    pub max_data_age: SignedDuration,

    /// Ziff. 4.3: return is stepwise — each cycle restores this share of the remaining reduction.
    pub release_step: f64,
    /// FNN Hinweis 2c: the return proceeds in slots of this length.
    pub release_interval: SignedDuration,
    /// Released when the unreduced flow would stay below `trigger · rating · (1 − hysteresis)`.
    pub hysteresis: f64,
    /// The share of a feeder's controllable resources whose state may change in one cycle.
    pub max_switch_share: f64,
    /// Every command carries this end time and is renewed while needed (FNN Hinweis 2c).
    pub command_duration: SignedDuration,
    /// A command not acknowledged within this time is retried.
    pub ack_timeout: SignedDuration,
    /// Attempts before a resource is `Unknown`.
    pub max_attempts: u32,
    /// Präventiv only: reduction time allowed per connection and day.
    pub daily_budget: Option<SignedDuration>,
}

impl RuleSet {
    /// The netzorientierte edition new commissioning uses: [`Self::bk6_22_300_2026_12`].
    #[must_use]
    pub fn current() -> RuleSet {
        RuleSet::bk6_22_300_2026_12()
    }

    /// The präventive counterpart of [`Self::current`], from its first use in the Netzbereich.
    #[must_use]
    pub fn current_praeventiv(first_use: Date) -> RuleSet {
        let edition = RuleSet::current();
        let first = RuleSet::bk6_22_300_praeventiv(first_use);
        RuleSet {
            name: "bk6-22-300/praeventiv/2026-12".into(),
            source: format!("{}; Ziff. 2.4.2 as BNetzA reads it; VDE FNN Hinweis 2c v1.0 (March 2025)", first.source),
            grouping: edition.grouping,
            voltage_reference: edition.voltage_reference,
            v_min: edition.v_min,
            ..first
        }
    }

    /// The netzorientierte edition with this name, so a recording is replayed under the rules
    /// it was made with.
    #[must_use]
    pub fn named(name: &str) -> Option<RuleSet> {
        [RuleSet::bk6_22_300(), RuleSet::bk6_22_300_fnn_2025_03(), RuleSet::bk6_22_300_2026_12()].into_iter().find(|r| r.name == name)
    }

    /// How the rule set with this name forms its SteuVE. Every edition before December 2026
    /// grouped per connection; an unknown name is read as the current edition.
    #[must_use]
    pub fn grouping_of(name: &str) -> Grouping {
        let before = ["bk6-22-300/netzorientiert", "bk6-22-300/praeventiv", "bk6-22-300/netzorientiert/fnn-2025-03", "bk6-22-300/praeventiv/fnn-2025-03"];
        if before.contains(&name) { Grouping::Connection } else { Grouping::Operator }
    }

    /// BK6-22-300 as fms applies it since December 2026. Heat pumps and cooling units of
    /// different operators are different SteuVE, and voltage is judged on the measured supply
    /// instead of the feeder's drop alone. Both follow sources in force since the preceding
    /// edition, [`Self::bk6_22_300_fnn_2025_03`], so this one is valid from the same day.
    #[must_use]
    pub fn bk6_22_300_2026_12() -> RuleSet {
        let before = RuleSet::bk6_22_300_fnn_2025_03();
        RuleSet {
            name: "bk6-22-300/netzorientiert/2026-12".into(),
            source: format!("{}; BNetzA, Fragen und Antworten zu § 14a EnWG: Zusammenlegung je Betreiber", before.source),
            grouping: Grouping::Operator,
            voltage_reference: VoltageReference::Measured,
            ..before
        }
    }

    /// BK6-22-300 with the voltage band of FNN Hinweis 2c v1.0 (March 2025): the permitted drop
    /// is 10 % of nominal (DIN EN 50160), and its 80 %, −8 %, is the earliest that control may act.
    /// The first edition, [`Self::bk6_22_300`], took −8 % for the whole permitted drop and so
    /// acted from −7,2 %.
    #[must_use]
    pub fn bk6_22_300_fnn_2025_03() -> RuleSet {
        RuleSet {
            name: "bk6-22-300/netzorientiert/fnn-2025-03".into(),
            source: "BNetzA BK6-22-300 Anlage 1 Ziff. 2.4, 3.1, 4.1–4.6, 7, 8.4; VDE FNN Hinweis 2c v1.0 (March 2025) Bild 1; Hinweis 2e (2025); DIN EN 50160"
                .into(),
            valid_from: date(2025, 3, 1),
            v_min: PerUnit(0.90),
            ..RuleSet::bk6_22_300()
        }
    }

    /// BK6-22-300, netzorientierte Steuerung, in force since 1 January 2024. The first edition;
    /// logs recorded under it name it. Its voltage limit is superseded by
    /// [`Self::bk6_22_300_fnn_2025_03`].
    #[must_use]
    pub fn bk6_22_300() -> RuleSet {
        RuleSet {
            name: "bk6-22-300/netzorientiert".into(),
            source: "BNetzA BK6-22-300 Anlage 1 Ziff. 2.4, 3.1, 4.1–4.6, 7, 8.4; VDE FNN Hinweise 2c, 2e (2025)".into(),
            regime: Regime::Netzorientiert,
            valid_from: date(2024, 1, 1),
            valid_until: None,
            min_per_device: THRESHOLD,
            large_thermal: Kw(11.0),
            large_thermal_share: 0.4,
            gzf: vec![(1, 1.0), (2, 0.8), (3, 0.75), (4, 0.7), (5, 0.65), (6, 0.6), (7, 0.55), (8, 0.5), (9, 0.45)],
            grouping: Grouping::Connection,
            selection: Selection::Netzbereich,
            trigger: 0.9,
            margin: 0.05,
            voltage_reference: VoltageReference::Nominal,
            v_min: PerUnit(0.92),
            confidence_z: 1.645,
            accuracy_current: 0.10,
            accuracy_voltage: 0.02,
            require_determined: true,
            max_data_age: SignedDuration::from_mins(5),
            release_step: 0.5,
            release_interval: SignedDuration::from_mins(15),
            hysteresis: 0.10,
            max_switch_share: 0.5,
            command_duration: SignedDuration::from_mins(60),
            ack_timeout: SignedDuration::from_mins(1),
            max_attempts: 3,
            daily_budget: None,
        }
    }

    /// BK6-22-300 Ziff. 10.5, präventive Steuerung on planning data: at most two hours per
    /// connection and day, for at most 24 months from `first_use` in the Netzbereich, and never
    /// after 31 December 2028.
    #[must_use]
    pub fn bk6_22_300_praeventiv(first_use: Date) -> RuleSet {
        let window_end = first_use.checked_add(24.months()).ok().and_then(|d| d.yesterday().ok()).unwrap_or(first_use);
        RuleSet {
            name: "bk6-22-300/praeventiv".into(),
            source: "BNetzA BK6-22-300 Anlage 1 Ziff. 10.5 a–c".into(),
            regime: Regime::Praeventiv,
            valid_from: first_use,
            valid_until: Some(window_end.min(date(2028, 12, 31))),
            confidence_z: 0.0,
            require_determined: false,
            max_data_age: SignedDuration::from_mins(30),
            daily_budget: Some(SignedDuration::from_hours(2)),
            ..RuleSet::bk6_22_300()
        }
    }

    /// Check every parameter against what the Festlegung and the FNN Hinweise allow. A rule set is
    /// configuration, and configuration can be edited: a floor of 0 kW or a präventiv window past
    /// 2028 must not become an engine that obeys it.
    ///
    /// # Errors
    /// Every violated bound, each with the clause it comes from.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut e = Vec::new();
        let legal = RuleSet::bk6_22_300();
        if self.min_per_device < legal.min_per_device {
            e.push(format!("min_per_device {} is below the 4,2 kW of Ziff. 4.5.1", self.min_per_device));
        } else if self.min_per_device != legal.min_per_device {
            e.push(format!(
                "min_per_device {}: the floor is computed by metering::grid::para14a, which grants exactly 4,2 kW (Ziff. 4.5.1)",
                self.min_per_device
            ));
        }
        if self.large_thermal_share < legal.large_thermal_share || self.large_thermal > legal.large_thermal {
            e.push("large heat pumps and cooling are owed at least 0,4 × their power above 11 kW (Ziff. 4.5.1)".into());
        } else if self.large_thermal != legal.large_thermal {
            e.push(format!("large_thermal {}: metering::grid::para14a scales from exactly 11 kW (Ziff. 4.5.1)", self.large_thermal));
        }
        if self.para14a().is_none() {
            e.push("large_thermal_share and the GZF table must lie in (0, 1] (Ziff. 4.5.1, 4.5.2)".into());
        }
        // Every step of either table, so an entry past the twelfth device is checked too.
        let steps: std::collections::BTreeSet<u32> = (1..=12).chain(self.gzf.iter().chain(&legal.gzf).map(|(n, _)| (*n).max(1))).collect();
        for n in steps {
            if self.gzf(n) < legal.gzf(n) {
                e.push(format!("GZF for {n} SteuVE is {} — below the {} of Ziff. 4.5.2", self.gzf(n), legal.gzf(n)));
            }
        }
        if !(0.8..=1.0).contains(&self.trigger) {
            e.push(format!("trigger {} is outside 0,8–1,0 (FNN Hinweis 2c)", self.trigger));
        }
        if self.v_min < V_PERMITTED {
            e.push(format!("v_min {} leaves the band of DIN EN 50160 (−10 %)", self.v_min.0));
        }
        // The published first edition acts from 0.928 p.u.; its logs must still replay.
        let first_edition = self.v_min == legal.v_min && self.trigger >= legal.trigger;
        if self.v_trigger() > V_EARLIEST.0 + 1e-9 && !first_edition {
            e.push(format!("voltage control would act from {:.3} p.u., earlier than the −8 % of FNN Hinweis 2c", self.v_trigger()));
        }
        for (name, v) in
            [("margin", self.margin), ("hysteresis", self.hysteresis), ("release_step", self.release_step), ("max_switch_share", self.max_switch_share)]
        {
            if !(0.0..=1.0).contains(&v) || v.is_nan() {
                e.push(format!("{name} {v} is not a share between 0 and 1"));
            }
        }
        if self.max_switch_share <= 0.0 {
            e.push("max_switch_share 0 would forbid every command".into());
        }
        if self.confidence_z < 0.0 || self.accuracy_current <= 0.0 || self.accuracy_voltage <= 0.0 {
            e.push("confidence and accuracy must be positive".into());
        }
        if self.regime == Regime::Netzorientiert && !self.require_determined {
            e.push("netzorientierte Steuerung requires a determined grid state (Ziff. 4.1, 2.6)".into());
        }
        if self.max_data_age > SignedDuration::from_mins(5) && self.regime == Regime::Netzorientiert {
            e.push("netzorientiert measurement freshness must be at most 5 minutes under the FMS rule set".into());
        }
        if self.command_duration <= SignedDuration::ZERO {
            e.push("every command needs an end time (FNN Hinweis 2c)".into());
        }
        if self.regime == Regime::Praeventiv {
            if self.daily_budget.is_none_or(|b| b > SignedDuration::from_hours(2)) {
                e.push("präventive Steuerung is limited to two hours a day (Ziff. 10.5 c)".into());
            }
            if self.valid_until.is_none_or(|u| u > date(2028, 12, 31)) {
                e.push("präventive Steuerung ends on 31.12.2028 at the latest (Ziff. 10.5)".into());
            }
            if self.valid_until.is_some_and(|u| self.valid_from.checked_add(24.months()).is_ok_and(|lim| u >= lim)) {
                e.push("präventive Steuerung lasts at most 24 months per Netzbereich (Ziff. 10.5 a)".into());
            }
        }
        if e.is_empty() { Ok(()) } else { Err(e) }
    }

    /// The voltage (p.u.) at which `trigger` of the permitted drop is used up and control acts.
    #[must_use]
    pub fn v_trigger(&self) -> f64 {
        1.0 - self.trigger * (1.0 - self.v_min.0)
    }

    /// Whether the set authorises commands on `on`.
    #[must_use]
    pub fn valid_on(&self, on: Date) -> bool {
        on >= self.valid_from && self.valid_until.is_none_or(|u| on <= u)
    }

    /// The Gleichzeitigkeitsfaktor for `n` SteuVE.
    #[must_use]
    pub fn gzf(&self, n: u32) -> f64 {
        self.gzf.iter().rev().find(|(k, _)| *k <= n).map_or(1.0, |(_, f)| *f)
    }

    /// What one SteuVE is owed in Direktansteuerung (Ziff. 4.5.1).
    #[must_use]
    pub fn device_floor(&self, d: &SteuVe) -> Kw {
        // A SteuVE built by `Connection::steuve` is one metering SteuVE: its members are one
        // Fallgruppe whose sum exceeds 4,2 kW. The floor of a SteuVE metering would not form
        // (impossible by construction) is its own power, never more.
        let config = self.para14a().unwrap_or_default();
        let anlage = [Anlage::new(fallgruppe(d.kind), kw_decimal(d.nominal))];
        p14a::steuerbare_verbrauchseinrichtungen(&anlage)
            .and_then(|s| s.first().copied())
            .and_then(|s| p14a::mindestleistung_direktansteuerung(&s, &config))
            .and_then(p14a::Mindestleistung::watts)
            .map_or(d.nominal, watts_kw)
    }

    /// This rule set as metering's dated § 14a edition: its minimum, thermal threshold, scaling
    /// factor and simultaneity table. `None` when metering would refuse them.
    #[must_use]
    pub fn para14a(&self) -> Option<Para14aConfig> {
        let decimal = |v: f64| Decimal::try_from(v).ok().map(|d| d.round_dp(4));
        let gleichzeitigkeitsfaktoren = self
            .gzf
            .iter()
            .filter(|(n, _)| *n >= 2)
            .map(|(n, f)| Some(GzfStufe { from_count: usize::try_from(*n).ok()?, factor: decimal(*f)? }))
            .collect::<Option<Vec<_>>>()?;
        Para14aConfig::try_from(Para14aParameters {
            valid_from: self.valid_from,
            mindestleistung_kw: kw_decimal(self.min_per_device),
            skalierung_schwelle_kw: kw_decimal(self.large_thermal),
            skalierungsfaktor: decimal(self.large_thermal_share)?,
            gleichzeitigkeitsfaktoren,
        })
        .ok()
    }

    /// The Mindestleistung of a connection on `on`, with the explanation of how it was computed.
    ///
    /// `None` when the connection has no SteuVE.
    #[must_use]
    pub fn floor(&self, c: &Connection, on: Date) -> Option<Floor> {
        let steuve = c.steuve(on, self.grouping);
        if steuve.is_empty() {
            return None;
        }
        let n = u32::try_from(steuve.len()).unwrap_or(u32::MAX);
        match c.mode {
            ControlMode::Direct => {
                let per: Vec<(String, Kw)> = steuve.iter().map(|d| (d.id.clone(), self.device_floor(d))).collect();
                let total = per.iter().map(|(_, k)| *k).sum();
                let parts: Vec<String> = per.iter().map(|(id, k)| format!("{id} {}", k.0)).collect();
                Some(Floor {
                    total,
                    ems: None,
                    per_device: per,
                    explanation: format!("Direktansteuerung: {} = {} kW [Ziff. 4.5.1]", parts.join(" + "), Kw::round_w(total).0),
                })
            }
            ControlMode::Ems => {
                // Ziff. 4.5.2 by metering. Each SteuVE is one operator's whole group already, so
                // each goes in under a number of its own and is not added up again.
                let config = self.para14a().unwrap_or_default();
                let anlagen: Vec<Anlage> = (0..).zip(&steuve).map(|(i, d)| Anlage::new(fallgruppe(d.kind), kw_decimal(d.nominal)).with_betreiber(i)).collect();
                let total = p14a::mindestleistung_ems(&anlagen, &config).and_then(p14a::Mindestleistung::watts).map(watts_kw)?;
                let g = self.gzf(n);
                let rest = self.min_per_device * (f64::from(n - 1) * g);
                let base = Kw(((total.0 - rest.0) * 1000.0).round() / 1000.0);
                let largest = steuve.iter().filter(|d| d.kind.is_thermal()).max_by(|a, b| a.nominal.0.total_cmp(&b.nominal.0));
                let base_txt = match largest.filter(|l| l.nominal > self.large_thermal) {
                    Some(l) => format!("{} · {}", self.large_thermal_share, l.nominal.0),
                    None => format!("{:.1}", base.0),
                };
                Some(Floor {
                    total,
                    ems: Some(EmsFloor { base, units: n, simultaneity: g, additional_per_unit: self.min_per_device }),
                    per_device: Vec::new(),
                    explanation: format!("EMS: {base_txt} + ({n} − 1) · {g} · {:.1} = {} kW [Ziff. 4.5.2]", self.min_per_device.0, total.round_w().0),
                })
            }
        }
    }

    /// A limit for `c`, raised to the floor if `requested` is below it.
    ///
    /// This is the only way to make a [`Limit`], which is what makes "no command below the
    /// floor" a property of the type rather than of a check somebody might forget. A relay-only
    /// connection has one reduced state: its floor.
    #[must_use]
    pub fn limit(&self, c: &Connection, requested: Kw, on: Date) -> Option<Limit> {
        let floor = self.floor(c, on)?.total.round_w();
        let value = if c.relay_only { floor } else { requested.round_w().max(floor) };
        Some(Limit { value, floor, raised: requested.round_w() < floor })
    }
}

/// Numeric terms in the Annex 1 §4.5.2 EMS floor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmsFloor {
    /// Protected base allowance.
    pub base: Kw,
    /// Number of eligible legal units.
    pub units: u32,
    /// Simultaneity factor at this unit count.
    pub simultaneity: f64,
    /// Allowance for each additional unit before applying simultaneity.
    pub additional_per_unit: Kw,
}

/// A connection's Mindestleistung and how it came about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Floor {
    /// EMS formula terms, when the target is an EMS group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ems: Option<EmsFloor>,
    /// The guaranteed minimum of the SteuVE consumption.
    pub total: Kw,
    /// In Direktansteuerung, each SteuVE's own minimum.
    pub per_device: Vec<(String, Kw)>,
    /// The computation, with the clause it follows.
    pub explanation: String,
}

/// A commanded limit on the SteuVE consumption of one connection, never below its floor.
///
/// Serialize-only on purpose: a `Limit` cannot be read back from untrusted bytes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Limit {
    value: Kw,
    floor: Kw,
    raised: bool,
}

impl Limit {
    /// The commanded value.
    #[must_use]
    pub fn value(&self) -> Kw {
        self.value
    }

    /// The floor it was checked against.
    #[must_use]
    pub fn floor(&self) -> Kw {
        self.floor
    }

    /// Whether the requested value was below the floor and had to be raised.
    #[must_use]
    pub fn raised(&self) -> bool {
        self.raised
    }
}

fn fallgruppe(kind: DeviceKind) -> SteuVeFallgruppe {
    match kind {
        DeviceKind::ChargingPoint => SteuVeFallgruppe::Ladepunkt,
        DeviceKind::HeatPump => SteuVeFallgruppe::Waermepumpe,
        DeviceKind::Cooling => SteuVeFallgruppe::Raumkuehlung,
        DeviceKind::Storage => SteuVeFallgruppe::Stromspeicher,
    }
}

/// kW to metering's exact decimal through whole watts, so no float noise reaches the floor.
fn kw_decimal(kw: Kw) -> Decimal {
    Decimal::new((kw.0 * 1000.0).round().to_i64().unwrap_or(0), 3)
}

fn watts_kw(w: u64) -> Kw {
    Kw(w.to_f64().unwrap_or(0.0) / 1000.0)
}
