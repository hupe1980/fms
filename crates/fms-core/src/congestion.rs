//! Forecast congestion of one asset, per ISP: what the grid operator asks the flexibility
//! market for before § 14a control has to act.
//!
//! The asset's flow comes from the same branch-flow model the estimator uses
//! ([`Topology::flows`], losses included). Its spread has two parts: each connection's own error
//! adds as independent errors do (root sum of squares), and the error they share — a cold front,
//! a cloud, a cheap hour — adds in full. An ISP is congested when the one-sided 95 % band
//! `flow ± 1.645 σ` leaves `[−limit, +limit]`: overload by consumption or by feed-in. The limit is
//! the share of the rating at which § 14a control acts, so the market is asked first.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::grid::{AssetRef, Topology};
use crate::model::NodeId;
use crate::units::Kw;

/// The one-sided 95 % quantile of a normal error: the planning band FMS states.
pub const P95: f64 = 1.645;

/// One connection's forecast for one ISP: expected net consumption and its spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Demand {
    /// Where the connection is.
    pub node: NodeId,
    /// Expected net consumption (negative: feed-in).
    pub expected: Kw,
    /// Standard deviation of that expectation, independent of the other connections.
    pub sigma: Kw,
    /// Standard deviation of the error it shares with every other connection.
    #[serde(default)]
    pub shared: Kw,
}

/// Every connection's forecast for one ISP, numbered from 1 per day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IspForecast {
    /// The ISP.
    pub isp: u32,
    /// The connections' demand.
    pub demand: Vec<Demand>,
}

/// The asset's forecast loading in one ISP.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Assessment {
    /// The ISP.
    pub isp: u32,
    /// Expected flow through the asset (negative: towards the transformer).
    pub expected: Kw,
    /// Its spread.
    pub sigma: Kw,
    /// What the asset may carry before § 14a control acts; the band is `[−limit, +limit]`.
    pub limit: Kw,
    /// By how much the P95 band leaves that band: positive for overload by consumption,
    /// negative for overload by feed-in, zero when it stays inside.
    pub excess: Kw,
}

impl Assessment {
    /// Whether the P95 band leaves the limit.
    #[must_use]
    pub fn congested(&self) -> bool {
        self.excess != Kw::ZERO
    }
}

/// Why a forecast cannot be assessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForecastError {
    /// A connection's node is not in the feeder.
    UnknownNode {
        /// The ISP.
        isp: u32,
        /// The node.
        node: String,
    },
    /// A value that is not finite, or a negative spread.
    Value {
        /// The ISP.
        isp: u32,
        /// What is wrong.
        why: &'static str,
    },
    /// An ISP numbered twice.
    Repeated(u32),
}

impl std::fmt::Display for ForecastError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownNode { isp, node } => write!(f, "ISP {isp}: node {node} is not in the feeder"),
            Self::Value { isp, why } => write!(f, "ISP {isp}: {why}"),
            Self::Repeated(isp) => write!(f, "ISP {isp} is forecast twice"),
        }
    }
}

impl std::error::Error for ForecastError {}

/// The forecast loading of `asset` in every ISP of `forecast`, in ISP order, against `trigger`
/// times its rating ([`RuleSet::trigger`](crate::rules::RuleSet::trigger)).
///
/// # Errors
/// A node outside the feeder, a non-finite value, a negative spread or an ISP given twice.
pub fn assess(topology: &Topology, asset: AssetRef, trigger: f64, forecast: &[IspForecast]) -> Result<Vec<Assessment>, ForecastError> {
    let limit = topology.rating(asset) * trigger;
    let mut out = BTreeMap::new();
    for f in forecast {
        let mut loads = BTreeMap::<NodeId, f64>::new();
        let (mut variance, mut shared) = (0.0, 0.0);
        for d in &f.demand {
            if !topology.contains(&d.node) {
                return Err(ForecastError::UnknownNode { isp: f.isp, node: d.node.0.clone() });
            }
            if ![d.expected, d.sigma, d.shared].iter().all(|x| x.0.is_finite()) {
                return Err(ForecastError::Value { isp: f.isp, why: "a value is not finite" });
            }
            if d.sigma.0 < 0.0 || d.shared.0 < 0.0 {
                return Err(ForecastError::Value { isp: f.isp, why: "a spread is negative" });
            }
            *loads.entry(d.node.clone()).or_default() += d.expected.0;
            if topology.downstream(asset, &d.node) {
                variance += d.sigma.0 * d.sigma.0;
                shared += d.shared.0;
            }
        }
        let flows = topology.flows(&loads);
        let expected = match asset {
            AssetRef::Transformer => flows.transformer,
            AssetRef::Line(i) => flows.line.get(i).copied().unwrap_or(0.0),
        };
        let sigma = f64::hypot(variance.sqrt(), shared);
        let (upper, lower) = (expected + P95 * sigma, expected - P95 * sigma);
        let excess = if upper > limit.0 {
            upper - limit.0
        } else if lower < -limit.0 {
            lower + limit.0
        } else {
            0.0
        };
        let assessment = Assessment { isp: f.isp, expected: Kw(expected), sigma: Kw(sigma), limit, excess: Kw(excess) };
        if out.insert(f.isp, assessment).is_some() {
            return Err(ForecastError::Repeated(f.isp));
        }
    }
    Ok(out.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::{GridSpec, Line, Transformer};

    type Result = std::result::Result<(), Box<dyn std::error::Error>>;

    fn feeder() -> std::result::Result<Topology, crate::grid::TopologyError> {
        let node = |s: &str| NodeId(s.into());
        Topology::new(GridSpec {
            v_nom_kv: 0.4,
            transformer: Transformer { id: "T1".into(), node: node("bus"), rating: Kw(100.0) },
            lines: vec![Line { id: "L1".into(), from: node("bus"), to: node("n1"), rating: Kw(60.0), r_ohm: 0.0, x_ohm: 0.0 }],
        })
    }

    fn demand(node: &str, expected: f64, sigma: f64) -> Demand {
        Demand { node: NodeId(node.into()), expected: Kw(expected), sigma: Kw(sigma), shared: Kw::ZERO }
    }

    #[test]
    fn the_p95_band_against_the_rating_decides() -> Result {
        let t = feeder()?;
        let isps = [
            IspForecast { isp: 1, demand: vec![demand("n1", 40.0, 5.0), demand("bus", 30.0, 5.0)] },
            IspForecast { isp: 2, demand: vec![demand("n1", 55.0, 5.0)] },
            IspForecast { isp: 3, demand: vec![demand("n1", -58.0, 2.0)] },
        ];
        let line = assess(&t, AssetRef::Line(0), 1.0, &isps)?;
        let [quiet, hot, sunny] = line.as_slice() else { return Err("three ISPs".into()) };
        assert!(!quiet.congested(), "40 + 1.645·5 = 48.2 kW is within 60");
        assert_eq!(quiet.sigma, Kw(5.0), "only the downstream connection's spread counts");
        assert!((hot.excess.0 - (55.0 + P95 * 5.0 - 60.0)).abs() < 1e-9, "{hot:?}");
        assert!(sunny.excess.0 < 0.0 && (sunny.excess.0 - (-58.0 - P95 * 2.0 + 60.0)).abs() < 1e-9, "feed-in: {sunny:?}");
        let transformer = assess(&t, AssetRef::Transformer, 1.0, isps.get(..1).ok_or("one ISP")?)?;
        let first = transformer.first().ok_or("assessed")?;
        assert!((first.sigma.0 - 50f64.sqrt()).abs() < 1e-9, "spreads add in quadrature");
        let front = |shared| IspForecast {
            isp: 1,
            demand: vec![Demand { shared: Kw(shared), ..demand("n1", 25.0, 3.0) }, Demand { shared: Kw(shared), ..demand("bus", 60.0, 4.0) }],
        };
        let [calm, cold] = [0.0, 6.0].map(|shared| assess(&t, AssetRef::Transformer, 0.9, &[front(shared)]));
        assert!(calm?.iter().all(|a| (a.sigma.0 - 5.0).abs() < 1e-9 && a.excess.0 > 0.0), "85 + 8.2 kW is above the 90 at which § 14a control acts");
        assert!(cold?.iter().all(|a| (a.sigma.0 - 13.0).abs() < 1e-9), "what they share adds in full: √(5² + 12²)");
        Ok(())
    }

    #[test]
    fn a_forecast_outside_the_feeder_or_out_of_range_is_refused() -> Result {
        let t = feeder()?;
        let bad = |d: Demand| assess(&t, AssetRef::Transformer, 1.0, &[IspForecast { isp: 7, demand: vec![d] }]).err();
        assert_eq!(bad(demand("elsewhere", 1.0, 0.0)), Some(ForecastError::UnknownNode { isp: 7, node: "elsewhere".into() }));
        assert!(matches!(bad(demand("n1", f64::NAN, 0.0)), Some(ForecastError::Value { .. })));
        assert!(matches!(bad(demand("n1", 1.0, -1.0)), Some(ForecastError::Value { .. })));
        let twice = [IspForecast { isp: 1, demand: vec![] }, IspForecast { isp: 1, demand: vec![] }];
        assert_eq!(assess(&t, AssetRef::Transformer, 1.0, &twice).err(), Some(ForecastError::Repeated(1)));
        Ok(())
    }
}
