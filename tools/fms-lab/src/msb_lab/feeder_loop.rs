//! Synthetic meter inputs to the allocator and authenticated loopback MSB.
use super::{Dispatch, Exchange, Result, check_business_outcome, whole_second};
use clap::ValueEnum;
use fms_core::{
    commission::{Commissioning, Premises},
    evidence::{DevelopmentFeederTick, FeederDecision, FeederTarget},
    prelude::*,
};
use jiff::{SignedDuration, Timestamp};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub(super) enum Scenario {
    /// Keep demand high after acceptance, then supply lower readings through automatic restoration.
    Restored,
    /// Stop sending meter samples after acceptance and record the loss of observation.
    Missing,
    /// Apply the confirmed ceilings to two simulated loads and evaluate the resulting feeder reading.
    TwoTarget,
}

pub(super) fn engine(scenario: Scenario) -> Result<Engine> {
    let mut premises: Vec<Premises> = serde_json::from_slice(include_bytes!("../../fixtures/closed-loop-premises.json"))?;
    if scenario != Scenario::TwoTarget {
        premises.retain(|p| p.id.0 == "H1");
    }
    let rating = Kw(if scenario == Scenario::TwoTarget { 26.0 } else { 18.0 });
    let grid = GridSpec { v_nom_kv: 0.4, transformer: Transformer { id: "T1".into(), node: "bus".into(), rating }, lines: vec![] };
    let mut rules = RuleSet::current();
    rules.name = "development/accelerated-feeder-loop".into();
    if scenario == Scenario::TwoTarget {
        // Exercise one batch across both resources in this two-load laboratory feeder.
        rules.name = "development/two-target-feeder-loop".into();
        rules.max_switch_share = 1.0;
    }
    rules.release_interval = SignedDuration::from_secs(1);
    rules.max_data_age = SignedDuration::from_secs(1);
    Ok(Engine::commissioned(Topology::new(grid)?, Commissioning::resolve(&premises, rules.grouping)?, rules)?)
}

fn measurements(at: Timestamp, loads: &[(&str, Kw, Kw)]) -> (Input, Kw) {
    let mut meters = Vec::new();
    let mut total = Kw::ZERO;
    for &(premises, fixed, flexible) in loads {
        let load = fixed + flexible;
        total += load;
        meters.push(Measurement {
            source: format!("lab-meter-{premises}"),
            at,
            reading: Reading::Connection { connection: ConnectionId::from(premises), total: load, steuve: Some(flexible) },
        });
    }
    let total = total.round_w();
    meters.push(Measurement { source: "lab-transformer-meter".into(), at, reading: Reading::Asset { asset: "T1".into(), total } });
    (Input::Measurements(meters), total)
}

fn decisions(engine: &Engine, opening: &mut BTreeMap<ConnectionId, MessageId>, events: &[Output]) -> Result<Vec<FeederTarget>> {
    let mut orders = BTreeMap::new();
    for event in events {
        let (id, action) = match event {
            Output::Command(c) if c.attempt == 1 => {
                opening.entry(c.connection.clone()).or_insert(c.msg);
                (&c.connection, FeederDecision::Limit { msg: c.msg, kw: c.limit })
            }
            Output::Release(r) => (&r.connection, FeederDecision::Release { msg: r.msg }),
            Output::Command(_) => return Err("unexpected retry in bounded rehearsal".into()),
            Output::Rejected { .. } => return Err("synthetic meter sample rejected".into()),
            _ => continue,
        };
        if orders.insert(id, action).is_some() {
            return Err("multiple engine orders for one target in one tick".into());
        }
    }
    engine
        .targets()
        .keys()
        .map(|id| {
            Ok(FeederTarget {
                connection: id.clone(),
                first_limit: *opening.get(id).ok_or("opening overload must address each fixture target")?,
                decision: orders.remove(id).unwrap_or(FeederDecision::Hold),
            })
        })
        .collect()
}

pub(super) async fn run(exchange: &mut Exchange, options: &Dispatch, scenario: Scenario) -> Result<()> {
    let mut opening = BTreeMap::new();
    let mut ceilings = BTreeMap::<ConnectionId, Option<Kw>>::new();
    let mut refused = false;
    for tick in 0..12 {
        if tick > 0 {
            tokio::time::sleep(Duration::from_secs(if scenario == Scenario::Missing { 2 } else { 1 })).await;
        }
        let at = whole_second()?;
        let sample = match scenario {
            Scenario::TwoTarget => {
                let flexible = |id: &str, demand: Kw| ceilings.get(&ConnectionId::from(id)).copied().flatten().unwrap_or(demand).min(demand);
                Some(measurements(at, &[("H1", Kw(11.0), flexible("ems-1", Kw(14.0))), ("H2", Kw(1.0), flexible("ems-2", Kw(9.0)))]))
            }
            Scenario::Missing if tick > 0 => None,
            Scenario::Restored if tick >= 2 => Some(measurements(at, &[("H1", Kw::ZERO, Kw(4.0))])),
            _ => Some(measurements(at, &[("H1", Kw(11.0), Kw(14.0))])),
        };
        let total_kw = sample.as_ref().map(|(_, kw)| *kw);
        let mut events = sample.map_or_else(Vec::new, |(input, _)| exchange.engine.step(input, at));
        events.extend(exchange.engine.step(Input::Tick, at));
        let targets = decisions(&exchange.engine, &mut opening, &events)?;
        let released = targets.iter().all(|t| matches!(t.decision, FeederDecision::Release { .. }));
        exchange.journal.append(Output::DevelopmentFeederTick(DevelopmentFeederTick {
            tick_at: at,
            source: "lab-transformer-meter".into(),
            asset: "T1".into(),
            rating_kw: exchange.engine.topology().spec().transformer.rating,
            total_kw,
            targets,
        }))?;
        let delivery = exchange.submit_events(options, at, &events).await?;
        refused |= delivery.refused;
        ceilings.extend(delivery.accepted);
        if scenario == Scenario::TwoTarget {
            if tick == 1 {
                return check_business_outcome(refused);
            }
        } else if refused || total_kw.is_none() || released {
            return check_business_outcome(refused);
        }
    }
    Err("engine did not release within the synthetic recovery window".into())
}
