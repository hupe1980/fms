//! "Why this limit?": one incident's limit, read back from the evidence record that opened it.
//!
//! Nothing here computes a limit, a floor or an estimate: no explanation is on the control
//! path. Every number is copied from the recorded [`Command`]; the text only formats and names
//! them. The explanation is served behind the same gate as the incident detail and carries
//! nothing the detail's records do not.

use super::model::{Incident, Review};
use fms_core::{
    command::{Cause, Command, ReadingTarget},
    engine::Output,
    state::{CongestionKind, Quality},
};
use serde_json::{Value, json};

/// The explanation of `incident`: structured fields and the same facts as German and English
/// sentences. An incident that did not open with a limit says so and carries no numbers.
pub fn explain(review: &Review, incident: &Incident) -> Value {
    let Some(record) = review.record(incident.opened) else {
        return unexplained(incident, None, "kein Datensatz", "no record");
    };
    let Output::Command(c) = &record.event else {
        let kind = serde_json::to_value(&record.event).ok().and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_owned));
        let kind = kind.unwrap_or_else(|| "unknown".into());
        return unexplained(incident, Some(record.seq), &kind, &kind);
    };
    let unit = unit(c.reason.kind);
    let clause = c.assignment.as_ref().and_then(|a| clause(&a.calculation));
    json!({
        "incident": incident.id,
        "explained": true,
        "sequence": record.seq,
        "record_hash": record.hash,
        "connection": c.connection,
        "message_id": c.msg,
        "limit_kw": c.limit.0,
        "floor_kw": c.floor.0,
        "at_floor": c.at_floor,
        "regime": c.regime.label(),
        "decided_at": c.decided_at,
        "valid_until": c.valid_until,
        "rule_set": c.reason.rule_set,
        "curtailment": c.reason.curtailment,
        "trigger": {
            "cause": c.reason.cause,
            "author": c.reason.author,
        },
        "constraint": {
            "kind": c.reason.kind,
            "asset": c.reason.asset,
            "voltage_node": c.reason.voltage_node,
            "unit": unit,
            "estimate": c.reason.estimate.mean,
            "sd": c.reason.estimate.sd,
            "quality": c.reason.estimate.quality,
            "threshold": c.reason.limit,
            "needed": c.reason.needed,
            "busbar": c.reason.busbar,
        },
        "inputs": c.reason.inputs,
        "floor": {
            "kw": c.floor.0,
            "calculation": c.assignment.as_ref().map(|a| &a.calculation),
            "clause": clause,
        },
        "de": sentences(c, record.seq, true),
        "en": sentences(c, record.seq, false),
    })
}

fn unexplained(incident: &Incident, seq: Option<u64>, de_kind: &str, en_kind: &str) -> Value {
    json!({
        "incident": incident.id,
        "explained": false,
        "sequence": seq,
        "de": [format!("Für diesen Vorfall ist keine Leistungsgrenze aufgezeichnet: der eröffnende Datensatz ist vom Typ „{de_kind}“.")],
        "en": [format!("No power limit is recorded for this incident: its opening record is of type \"{en_kind}\".")],
    })
}

fn unit(kind: CongestionKind) -> &'static str {
    match kind {
        CongestionKind::Thermal => "kW",
        CongestionKind::Voltage => "p.u.",
    }
}

/// The Annex 1 clause a floor calculation cites, such as `Ziff. 4.5.2`.
fn clause(calculation: &str) -> Option<String> {
    let start = calculation.rfind("[Ziff. ")?;
    let rest = calculation.get(start + 1..)?;
    Some(rest.get(..rest.find(']')?)?.to_owned())
}

/// `v` rounded to at most `places` decimals, trailing zeros dropped, with a decimal comma in German.
fn num(v: f64, places: usize, de: bool) -> String {
    let mut s = format!("{v:.places$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_owned();
    }
    if de { s.replace('.', ",") } else { s }
}

fn local(at: jiff::Timestamp, de: bool) -> String {
    at.to_zoned_datetime(fms_core::time::berlin()).strftime(if de { "%d.%m.%Y %H:%M:%S %Z" } else { "%Y-%m-%d %H:%M:%S %Z" }).to_string()
}

fn sentences(c: &Command, seq: u64, de: bool) -> Vec<String> {
    let r = &c.reason;
    let unit = unit(r.kind);
    let places = if r.kind == CongestionKind::Voltage { 3 } else { 1 };
    let n = |v: f64| num(v, 3, de);
    let est = |v: f64| num(v, places, de);
    let mut out = Vec::new();
    out.push(if de {
        format!(
            "Grenze {} kW für {} ({}), entschieden {}, gültig bis {}.",
            n(c.limit.0),
            c.connection,
            c.regime.label(),
            local(c.decided_at, true),
            local(c.valid_until, true)
        )
    } else {
        format!(
            "Limit {} kW for {} ({}), decided {}, valid until {}.",
            n(c.limit.0),
            c.connection,
            c.regime.label(),
            local(c.decided_at, false),
            local(c.valid_until, false)
        )
    });
    let subject = match (r.kind, &r.voltage_node) {
        (CongestionKind::Voltage, Some(node)) if de => format!("Spannung an Knoten {node} (Regler {})", r.asset),
        (CongestionKind::Voltage, Some(node)) => format!("voltage at node {node} (controller {})", r.asset),
        (CongestionKind::Voltage, None) if de => format!("Spannung (Regler {})", r.asset),
        (CongestionKind::Voltage, None) => format!("voltage (controller {})", r.asset),
        (CongestionKind::Thermal, _) if de => format!("Auslastung von {}", r.asset),
        (CongestionKind::Thermal, _) => format!("loading of {}", r.asset),
    };
    let side = match (r.estimate.mean >= r.limit, de) {
        (true, true) => "über",
        (false, true) => "unter",
        (true, false) => "above",
        (false, false) => "below",
    };
    let quality = match (r.estimate.quality, de) {
        (Quality::Measured, true) => "gemessen",
        (Quality::Reconciled, true) => "abgeglichen",
        (Quality::Pseudo, true) => "Planungswerte",
        (Quality::Measured, false) => "measured",
        (Quality::Reconciled, false) => "reconciled",
        (Quality::Pseudo, false) => "planning data",
    };
    if r.cause == Cause::Operator {
        let who = r.author.as_deref().unwrap_or(if de { "nicht benannt" } else { "unnamed" });
        out.push(if de {
            format!("Anlass: Anweisung der Leitstelle ({who}), angefordert {} kW.", n(r.limit))
        } else {
            format!("Trigger: operator instruction ({who}), requested {} kW.", n(r.limit))
        });
    } else {
        let cause = match (r.cause, de) {
            (Cause::Relieve, true) => "Engpass beheben",
            (Cause::Renew, true) => "noch nötige Reduzierung verlängern",
            (Cause::Plan, true) => "Planungsdaten (präventiv)",
            (Cause::Restore, true) => "schrittweise Rückkehr (Ziff. 4.3)",
            (Cause::Relieve, false) => "relieve a congestion",
            (Cause::Renew, false) => "renew a reduction still needed",
            (Cause::Plan, false) => "planning data (präventiv)",
            (Cause::Restore, false) => "stepwise return (Ziff. 4.3)",
            (Cause::Operator, _) => "",
        };
        out.push(if de {
            format!(
                "Anlass: {cause}. Geschätzte {subject}: {} ± {} {unit} (1 SD, {quality}), {side} der Schwelle {} {unit}; nötige Entlastung {} {unit}.",
                est(r.estimate.mean),
                est(r.estimate.sd),
                n(r.limit),
                est(r.needed)
            )
        } else {
            format!(
                "Trigger: {cause}. Estimated {subject}: {} ± {} {unit} (1 SD, {quality}), {side} the threshold of {} {unit}; relief needed {} {unit}.",
                est(r.estimate.mean),
                est(r.estimate.sd),
                n(r.limit),
                est(r.needed)
            )
        });
    }
    // Where voltages are reckoned from decides who is limited, so every voltage limit says it.
    if r.kind == CongestionKind::Voltage && r.cause != Cause::Operator {
        out.push(match (r.busbar, de) {
            (Some(b), true) => {
                format!("Gerechnet von der gemessenen Sammelschiene, {} p.u. auf {}, der niedrigsten der drei Phasen.", num(b.pu, 3, true), b.phase)
            }
            (Some(b), false) => format!("Reckoned from the measured busbar, {} p.u. on {}, the lowest of its three phases.", num(b.pu, 3, false), b.phase),
            (None, true) => "Gerechnet von einer Sammelschiene auf Nennspannung: gezählt ist nur der Spannungsabfall des Strangs.".into(),
            (None, false) => "Reckoned from a busbar at nominal voltage: only the drop along the feeder counts.".into(),
        });
    }
    if let (Some(first), Some(last)) = (r.inputs.iter().map(|i| i.at).min(), r.inputs.iter().map(|i| i.at).max()) {
        let mut sources: Vec<&str> = r.inputs.iter().map(|i| i.source.as_str()).collect();
        sources.sort_unstable();
        sources.dedup();
        let assets = r.inputs.iter().filter(|i| matches!(i.target, ReadingTarget::Asset(_))).count();
        let span = if first == last {
            local(first, de)
        } else if de {
            format!("{} bis {}", local(first, true), local(last, true))
        } else {
            format!("{} to {}", local(first, false), local(last, false))
        };
        out.push(if de {
            format!("Messwerte: {} Eingänge aus {} Quellen ({} an Betriebsmitteln), gemessen {span}.", r.inputs.len(), sources.len(), assets)
        } else {
            format!("Measurements: {} inputs from {} sources ({} at grid assets), measured {span}.", r.inputs.len(), sources.len(), assets)
        });
    } else {
        out.push(if de { "Messwerte: keine im Datensatz.".into() } else { "Measurements: none in the record.".into() });
    }
    let calculation = c.assignment.as_ref().map(|a| a.calculation.as_str());
    out.push(match (calculation, de) {
        (Some(calc), true) => format!("Geschützte Mindestleistung {} kW: {calc}.", n(c.floor.0)),
        (Some(calc), false) => format!("Protected floor {} kW: {calc}.", n(c.floor.0)),
        (None, true) => format!("Geschützte Mindestleistung {} kW (Ziff. 4.5); der Datensatz enthält keinen Rechenweg.", n(c.floor.0)),
        (None, false) => format!("Protected floor {} kW (Ziff. 4.5); the record carries no calculation.", n(c.floor.0)),
    });
    if c.at_floor {
        out.push(if de {
            "Die Rechnung verlangte weniger; die Grenze wurde auf die Mindestleistung angehoben.".into()
        } else {
            "The computation asked for less; the limit was held at the floor.".into()
        });
    }
    if let Some(rule) = &r.curtailment {
        let to_demand = rule.contains("→demand");
        out.push(match (de, to_demand) {
            (true, true) => format!("Aufteilung nach {rule}: jede SteuVE behält denselben Anteil ihres Abstands von der Mindestleistung zu ihrem Bedarf."),
            (true, false) => {
                format!("Aufteilung nach {rule}: jede SteuVE behält denselben Anteil ihres Abstands von der Mindestleistung zur installierten Leistung.")
            }
            (false, true) => format!("Shared by {rule}: every SteuVE keeps the same share of its distance from the floor to its demand."),
            (false, false) => format!("Shared by {rule}: every SteuVE keeps the same share of its distance from the floor to its installed power."),
        });
    }
    out.push(if de { format!("Regelwerk {}, Nachweis #{seq}.", r.rule_set) } else { format!("Rule set {}, evidence #{seq}.", r.rule_set) });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fms_core::{engine::Alarm, evidence::Log};

    type Result = std::result::Result<(), Box<dyn std::error::Error>>;

    fn first_command(review: &Review) -> Option<(&Incident, &Command)> {
        review.incidents.iter().find_map(|i| match &review.record(i.opened)?.event {
            Output::Command(c) => Some((i, c)),
            _ => None,
        })
    }

    /// Every number in the explanation equals the one in the record it explains.
    fn same_numbers(e: &Value, c: &Command) {
        assert_eq!(e.pointer("/limit_kw"), Some(&json!(c.limit.0)));
        assert_eq!(e.pointer("/floor_kw"), Some(&json!(c.floor.0)));
        assert_eq!(e.pointer("/floor/kw"), Some(&json!(c.floor.0)));
        assert_eq!(e.pointer("/constraint/estimate"), Some(&json!(c.reason.estimate.mean)));
        assert_eq!(e.pointer("/constraint/sd"), Some(&json!(c.reason.estimate.sd)));
        assert_eq!(e.pointer("/constraint/threshold"), Some(&json!(c.reason.limit)));
        assert_eq!(e.pointer("/constraint/needed"), Some(&json!(c.reason.needed)));
        assert_eq!(e.pointer("/rule_set"), Some(&json!(c.reason.rule_set)));
        assert_eq!(e.pointer("/valid_until"), Some(&json!(c.valid_until)));
        assert_eq!(e.pointer("/inputs"), Some(&json!(c.reason.inputs)));
    }

    #[test]
    fn a_commissioned_limit_explains_its_floor_clause_from_the_record() -> Result {
        let log = Log::from_jsonl(include_str!("../../fixtures/partial-delivery.jsonl"))?;
        let review = Review::build(log, "Lab".into(), true, false);
        let (incident, c) = first_command(&review).ok_or("no command")?;
        let e = explain(&review, incident);
        same_numbers(&e, c);
        assert_eq!(e.pointer("/explained"), Some(&json!(true)));
        assert_eq!(e.pointer("/sequence"), Some(&json!(incident.opened)));
        assert_eq!(e.pointer("/floor/clause"), Some(&json!("Ziff. 4.5.2")));
        assert_eq!(e.pointer("/floor/calculation"), Some(&json!("EMS: 4.2 + (2 − 1) · 0.8 · 4.2 = 7.56 kW [Ziff. 4.5.2]")));
        assert_eq!(e.pointer("/constraint/quality"), Some(&json!("measured")));
        let de = e.pointer("/de").and_then(Value::as_array).ok_or("no German text")?;
        let en = e.pointer("/en").and_then(Value::as_array).ok_or("no English text")?;
        assert_eq!(de.len(), en.len());
        assert_eq!(en.first(), Some(&json!("Limit 7.56 kW for ems-1 (netzorientiert), decided 2026-11-24 20:34:30 CET, valid until 2026-11-24 21:34:30 CET.")));
        assert!(de.first().and_then(Value::as_str).is_some_and(|s| s.starts_with("Grenze 7,56 kW für ems-1")), "{de:?}");
        assert!(en.iter().any(|s| s.as_str().is_some_and(|s| s.contains("[Ziff. 4.5.2]"))), "{en:?}");
        assert!(en.iter().any(|s| s == "Measurements: 3 inputs from 3 sources (1 at grid assets), measured 2026-11-24 20:34:30 CET."), "{en:?}");
        Ok(())
    }

    #[test]
    fn a_limit_without_assignment_names_the_floor_without_inventing_a_calculation() -> Result {
        let log = Log::from_jsonl(include_str!("../../fixtures/channel-outage.jsonl"))?;
        let review = Review::build(log, "Feeder 01".into(), true, false);
        let (incident, c) = first_command(&review).ok_or("no command")?;
        let e = explain(&review, incident);
        same_numbers(&e, c);
        assert_eq!(e.pointer("/floor/calculation"), Some(&Value::Null));
        assert_eq!(e.pointer("/floor/clause"), Some(&Value::Null));
        let en: Vec<&str> = e.pointer("/en").and_then(Value::as_array).ok_or("no text")?.iter().filter_map(Value::as_str).collect();
        assert!(en.contains(&"Trigger: relieve a congestion. Estimated loading of T1: 380.5 ± 3.8 kW (1 SD, reconciled), above the threshold of 360 kW; relief needed 42.6 kW."), "{en:?}");
        assert!(en.iter().any(|s| s.starts_with("Protected floor ") && s.ends_with("the record carries no calculation.")), "{en:?}");
        Ok(())
    }

    #[test]
    fn an_incident_without_a_limit_says_so() -> Result {
        let mut log = Log::new();
        log.append("2026-01-15T17:00:00Z".parse()?, Output::Alarm(Alarm::StaleData));
        let review = Review::build(log, "West".into(), false, false);
        let incident = review.incidents.first().ok_or("no incident")?;
        let e = explain(&review, incident);
        assert_eq!(e.pointer("/explained"), Some(&json!(false)));
        assert_eq!(e.get("limit_kw"), None);
        assert_eq!(e.pointer("/en"), Some(&json!(["No power limit is recorded for this incident: its opening record is of type \"alarm\"."])));
        Ok(())
    }

    #[test]
    fn numbers_are_trimmed_and_localised() {
        assert_eq!(num(10.5, 3, true), "10,5");
        assert_eq!(num(360.0, 3, false), "360");
        assert_eq!(num(23.400000000000002, 3, false), "23.4");
        assert_eq!(clause("x [Ziff. 4.5.1]"), Some("Ziff. 4.5.1".into()));
        assert_eq!(clause("no clause"), None);
    }
}
