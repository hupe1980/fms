//! The evidence log: tamper evidence, documentation, and the BDEW publication.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use fms_core::evidence::{Log, Measure, documentation, interventions, publication, publication_csv};
use fms_core::sim;
use jiff::civil::date;
use std::collections::BTreeMap;

fn cold_snap() -> sim::Run {
    sim::run(&sim::day("cold-snap").unwrap(), 1).unwrap()
}

#[test]
fn a_clean_log_verifies_and_round_trips() {
    let run = cold_snap();
    let text = run.log.to_jsonl();
    let back = Log::from_jsonl(&text).unwrap();
    assert_eq!(back.head(), run.log.head());
    assert_eq!(back.records().len(), run.log.records().len());
}

#[test]
fn every_kind_of_tampering_is_located() {
    let text = cold_snap().log.to_jsonl();
    let lines: Vec<&str> = text.lines().collect();
    let target = lines.iter().position(|l| l.contains("\"type\":\"command\"")).unwrap();

    // Changed: a commanded limit edited after the fact.
    let mut changed = lines.clone();
    let edited = changed[target].replacen("\"limit\":", "\"limit\":1", 1);
    changed[target] = &edited;
    let err = Log::from_jsonl(&changed.join("\n")).unwrap_err();
    assert_eq!(err.line, target + 1);
    assert!(err.why.contains("hash"), "{err}");

    // Removed.
    let mut removed = lines.clone();
    removed.remove(target);
    assert_eq!(Log::from_jsonl(&removed.join("\n")).unwrap_err().line, target + 1);

    // Inserted: a copy of a record slipped in after it.
    let mut inserted = lines.clone();
    inserted.insert(target + 1, lines[target]);
    assert_eq!(Log::from_jsonl(&inserted.join("\n")).unwrap_err().line, target + 2);

    // Reordered.
    let mut swapped = lines.clone();
    swapped.swap(target, target + 1);
    assert_eq!(Log::from_jsonl(&swapped.join("\n")).unwrap_err().line, target + 1);
}

#[test]
fn the_publication_follows_the_bdew_format() {
    let run = cold_snap();
    let p = publication(&run.log, &run.connections, date(2026, 1, 1), &BTreeMap::new());
    assert_eq!(p.rows.len(), 1);
    let r = &p.rows[0];
    assert_eq!(r.area, "NB-34117-0042");
    assert_eq!(r.postcodes, vec!["34117", "34119"]);
    assert!(r.hours > 0.5 && r.hours <= 24.0, "{r:?}");
    assert!(r.intensity_percent > 0.0 && r.intensity_percent < 100.0);
    assert!(r.steuve > 0 && r.steuve <= run.report.steuve);
    assert_eq!(r.measure, Measure::KeineMassnahme, "a fully relieved month needs no measure");
    assert!(!p.warnings.is_empty(), "an assumed measure is flagged for the DSO to confirm");

    let csv = publication_csv(&p);
    assert!(csv.lines().all(|l| !l.contains("H1") && !l.contains("smgw")), "no connection or meter id in the publication");
    let mut lines = csv.lines();
    assert_eq!(csv.lines().next().unwrap().split(';').count(), 8, "the eight BDEW fields");
    assert!(lines.next().unwrap().starts_with("NeBe-ID;PLZ;Art der Steuerung"));
    let row = lines.next().unwrap();
    assert!(row.starts_with("NB-34117-0042;\"34117;34119\";netzorientiert;"), "{row}");
    assert!(row.ends_with(";Keine Maßnahme;-"), "{row}");

    // Nothing in another month.
    assert!(publication(&run.log, &run.connections, date(2026, 2, 1), &BTreeMap::new()).rows.is_empty());
}

#[test]
fn intensity_is_the_monthly_mean_of_the_bdew_daily_value() {
    // The BDEW example: 11 kW held at 4,2 kW for 2 h in a Netzbereich of that one SteuVE gives
    // (11 − 4,2)/11 · 2/24 = 5,15 % for the day; January's value is that over 31 days.
    let run = cold_snap();
    let mut by_area: BTreeMap<String, f64> = BTreeMap::new();
    let on = date(2026, 1, 15);
    for c in &run.connections {
        *by_area.entry(c.area.clone()).or_default() += c.steuve_nominal(on, fms_core::model::Grouping::Operator).0;
    }
    let end = run.log.records().last().unwrap().at;
    let mut expected = 0.0;
    for iv in interventions(&run.log, end) {
        let c = run.connections.iter().find(|c| c.id == iv.connection).unwrap();
        let installed = c.steuve_nominal(on, fms_core::model::Grouping::Operator).0;
        expected += (installed - iv.limit.0).max(0.0) / by_area[&c.area] * iv.duration().as_secs_f64() / 86_400.0;
    }
    let expected = (expected / 31.0 * 100.0 * 100.0).round() / 100.0;
    let p = publication(&run.log, &run.connections, on, &BTreeMap::new());
    assert!((p.rows[0].intensity_percent - expected).abs() < 0.011, "{} vs {expected}", p.rows[0].intensity_percent);
    assert!(((11.0 - 4.2) / 11.0 * 2.0 / 24.0 * 100.0 - 5.15_f64).abs() < 0.01);
}

#[test]
fn a_shortfall_month_proposes_netzausbau() {
    let run = sim::run(&sim::day("beyond-14a").unwrap(), 1).unwrap();
    let p = publication(&run.log, &run.connections, date(2026, 1, 1), &BTreeMap::new());
    assert_eq!(p.rows[0].measure, Measure::Netzausbau);
    assert!(p.warnings.iter().any(|w| w.contains("shortfall")));
}

#[test]
fn another_areas_shortfall_does_not_select_its_simulated_measure() {
    let mut run = sim::run(&sim::day("beyond-14a").unwrap(), 1).unwrap();
    let selected = run
        .log
        .records()
        .iter()
        .find_map(|r| match &r.event {
            fms_core::engine::Output::Command(c) => Some(c.connection.clone()),
            _ => None,
        })
        .unwrap();
    run.connections.iter_mut().find(|c| c.id == selected).unwrap().area = "other-area".into();
    let mut log = Log::new();
    for record in run.log.records() {
        let mut event = record.event.clone();
        if let fms_core::engine::Output::Command(c) = &mut event
            && c.connection == selected
        {
            c.reason.asset = "independent feeder asset".into();
        }
        log.append(record.at, event);
    }
    let p = publication(&log, &run.connections, date(2026, 1, 1), &BTreeMap::new());
    assert_ne!(p.rows.iter().find(|r| r.area == "other-area").unwrap().measure, Measure::Netzausbau);
}

#[test]
fn a_customer_sees_only_their_own_reductions() {
    let run = cold_snap();
    let end = run.log.records().last().unwrap().at;
    let one = interventions(&run.log, end)[0].connection.clone();
    let doc = documentation(&run.log, &one, end);
    assert!(!doc.is_empty());
    assert!(doc.iter().all(|i| i.connection == one));
    assert!(doc.iter().all(|i| i.limit >= i.floor));
    // Ziff. 7.2: with 2 % loss almost every reduction has its acknowledgement as proof.
    let all = interventions(&run.log, end);
    let proven = all.iter().filter(|i| i.confirmed.is_some()).count();
    assert!(proven * 10 >= all.len() * 9, "{proven} of {} acknowledged", all.len());
}

#[test]
fn garbage_is_an_error_not_a_panic() {
    for junk in ["{", "null", "{\"seq\":1}", "\u{0}\u{1}", "[1,2,3]", &"x".repeat(100_000)] {
        assert!(Log::from_jsonl(junk).is_err(), "{junk:.20}");
    }
    assert!(Log::from_jsonl("").unwrap().records().is_empty());
}

#[test]
fn a_truncated_tail_is_caught_only_by_an_anchored_head() {
    let run = cold_snap();
    let full = run.log.to_jsonl();
    let anchored = run.log.head().to_owned();
    let lines: Vec<&str> = full.lines().collect();
    let cut = Log::from_jsonl(&lines[..lines.len() - 3].join("\n")).unwrap();
    // The chain alone cannot see it …
    assert_eq!(cut.records().len(), lines.len() - 3);
    // … the anchor can.
    assert_ne!(cut.head(), anchored);
    assert!(!cut.records().iter().any(|r| r.hash == anchored));
}

mod delivery {
    //! What the reports make of orders that were withheld, refused, unresolved or confirmed.
    use fms_core::command::{Command, MessageId};
    use fms_core::dispatch::{State, Transition};
    use fms_core::engine::{Alarm, Output};
    use fms_core::evidence::{DevelopmentReceipt, Log, Measure, Outcome, interventions, issued_intervals, publication};
    use fms_core::model::{ConnectionId, SrId};
    use fms_core::receipt::{Receipt, Stage};
    use fms_core::units::Kw;
    use jiff::civil::date;
    use jiff::{SignedDuration, Timestamp};
    use std::collections::BTreeMap;

    fn t(min: i64) -> Timestamp {
        "2026-01-15T17:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_mins(min)
    }

    fn limit(msg: u64, kw: f64, at: Timestamp) -> Output {
        static TEMPLATE: std::sync::OnceLock<Command> = std::sync::OnceLock::new();
        let c = TEMPLATE.get_or_init(|| {
            super::cold_snap().log.records().iter().find_map(|r| if let Output::Command(c) = &r.event { Some(c.clone()) } else { None }).unwrap()
        });
        let mut c: Command = c.clone();
        (c.msg, c.limit, c.decided_at, c.valid_until) = (MessageId(msg), Kw(kw), at, at + SignedDuration::from_mins(60));
        Output::Command(c)
    }

    fn connection() -> ConnectionId {
        let Output::Command(c) = limit(1, 5.0, t(0)) else { unreachable!() };
        c.connection
    }

    fn answer(development: bool, msg: u64, stage: Stage, at: Timestamp) -> Output {
        let (connection, resource) = (connection(), SrId::new("C1137355923").unwrap());
        if development {
            Output::DevelopmentMsbReceipt(DevelopmentReceipt {
                connection,
                msg: MessageId(msg),
                resource,
                order_reference: "r".into(),
                callback_transaction: None,
                peer_certificate_sha256: None,
                refusal_reason: None,
                issue_checked_at: None,
                withheld_reason: None,
                unresolved_reason: None,
                release: false,
                stage,
            })
        } else {
            Output::Dispatch(Receipt {
                connection,
                resource,
                msg: MessageId(msg),
                release: false,
                order_reference: "r".into(),
                attempt: 1,
                stage,
                decided_at: None,
                first_issue_at: None,
                observed_at: at,
                callback_transaction: None,
                detail: None,
            })
        }
    }

    fn moved(to: State, msg: Option<u64>) -> Output {
        Output::Transition(Transition { connection: connection(), from: State::Commanded, to, msg: msg.map(MessageId), why: "test".into() })
    }

    fn log(events: Vec<(i64, Output)>) -> Log {
        let mut log = Log::new();
        for (min, e) in events {
            log.append(t(min), e);
        }
        log
    }

    /// `(record, start, end, outcome)` in minutes.
    fn seen(ivs: &[fms_core::evidence::Intervention]) -> Vec<(u64, i64, i64, Outcome)> {
        let min = |at: Timestamp| at.duration_since(t(0)).as_mins();
        ivs.iter().map(|iv| (iv.command_seq, min(iv.start), min(iv.end), iv.outcome)).collect()
    }

    /// The receipts of the commissioned and of the rehearsal sender mean the same.
    #[test]
    fn every_order_that_left_counts_as_what_became_of_it() {
        for development in [false, true] {
            let r = |msg, stage, min| (min, answer(development, msg, stage, t(min)));
            let l = log(vec![
                (0, limit(1, 5.0, t(0))),
                r(1, Stage::ReportedSuccess, 1),
                (1, moved(State::Confirmed, Some(1))),
                // Withheld: instructed nobody, so the first limit goes on.
                (10, limit(2, 4.5, t(10))),
                r(2, Stage::Withheld, 11),
                (11, moved(State::Confirmed, Some(1))),
                // Refused: visible, and the first limit goes on.
                (20, limit(3, 4.5, t(20))),
                r(3, Stage::ReportedFailure, 22),
                (22, moved(State::Confirmed, Some(1))),
                // Unresolved: it may have been carried out.
                (30, limit(4, 4.5, t(30))),
                r(4, Stage::Unresolved, 35),
                (70, limit(5, 4.4, t(70))),
            ]);
            let want = [(1, 0, 30, Outcome::Confirmed), (7, 20, 22, Outcome::Refused), (10, 30, 70, Outcome::Unresolved), (12, 70, 80, Outcome::Sent)];
            assert_eq!(seen(&interventions(&l, t(80))), want, "development receipts: {development}");
        }
    }

    /// A log written before the engine kept the earlier limit says `Idle`; the limit went on all the same.
    #[test]
    fn a_refusal_without_a_receipt_reads_the_same_in_old_and_new_logs() {
        for back in [moved(State::Idle, Some(2)), moved(State::Unknown, Some(1))] {
            let l = log(vec![(0, limit(1, 5.0, t(0))), (10, limit(2, 4.5, t(10))), (12, back)]);
            assert_eq!(seen(&interventions(&l, t(90))), [(1, 0, 60, Outcome::Sent), (2, 10, 12, Outcome::Refused)]);
        }
        // Refused at once: no duration, but still a fact. Alone, it leaves nothing in force.
        let l = log(vec![(0, limit(1, 5.0, t(0))), (0, moved(State::Idle, Some(1)))]);
        assert_eq!(seen(&issued_intervals(&l, t(90))), [(1, 0, 0, Outcome::Refused)]);
        // An expired order ends at its end.
        let l = log(vec![(0, limit(1, 5.0, t(0))), (2, moved(State::Unknown, Some(1))), (61, moved(State::Idle, None))]);
        assert_eq!(seen(&issued_intervals(&l, t(90))), [(1, 0, 60, Outcome::Unresolved)]);
    }

    #[test]
    fn a_refused_renewal_does_not_split_the_measure() {
        let l = log(vec![
            (0, limit(1, 5.0, t(0))),
            (10, limit(2, 5.0, t(10))),
            (12, moved(State::Unknown, Some(1))),
            (20, limit(3, 5.0, t(20))),
            (21, moved(State::Confirmed, Some(3))),
        ]);
        let ivs = interventions(&l, t(40));
        assert_eq!(seen(&ivs), [(1, 0, 40, Outcome::Confirmed), (2, 10, 12, Outcome::Refused)]);
        assert_eq!(ivs[0].confirmed, Some(t(21)));
    }

    /// Only what limited somebody is published.
    #[test]
    fn a_month_with_nothing_but_a_refusal_publishes_no_control() {
        let connections = super::cold_snap().connections;
        let month = |l: &Log| publication(l, &connections, date(2026, 1, 1), &BTreeMap::new()).rows;
        let refused = log(vec![(0, limit(1, 4.2, t(0))), (30, moved(State::Idle, Some(1)))]);
        assert!(month(&refused).is_empty());
        let silent = log(vec![(0, limit(1, 4.2, t(0))), (30, Output::Alarm(Alarm::StaleData))]);
        assert!((month(&silent)[0].hours - 0.5).abs() < 1e-9);
    }

    /// A shortfall across midnight of the month counts in each month for the time that lies in it.
    #[test]
    fn a_shortfall_is_counted_in_the_month_it_lies_in() {
        let Output::Command(c) = limit(1, 4.2, t(0)) else { unreachable!() };
        let connections = super::cold_snap().connections;
        let new_year = |min: i64| "2026-01-31T23:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_mins(min);
        let measure = |from: i64, until: Option<i64>, last: i64, month| {
            let mut l = Log::new();
            l.append(new_year(from), limit(1, 4.2, new_year(from)));
            l.append(new_year(from), Output::Alarm(Alarm::Shortfall { asset: c.reason.asset.clone(), missing: Kw(5.0) }));
            l.append(new_year(1), limit(2, 4.2, new_year(1)));
            if let Some(min) = until {
                l.append(new_year(min), Output::Alarm(Alarm::ShortfallCleared { asset: c.reason.asset.clone() }));
            }
            l.append(new_year(last), Output::Alarm(Alarm::StaleData));
            publication(&l, &connections, month, &BTreeMap::new()).rows[0].measure
        };
        let (january, february) = (date(2026, 1, 1), date(2026, 2, 1));
        // 80 minutes in all, an hour in neither month.
        assert_eq!(measure(-30, Some(50), 55, january), Measure::KeineMassnahme);
        assert_eq!(measure(-30, Some(50), 55, february), Measure::KeineMassnahme);
        // An hour and more of it in the second month, closed or still open at the log's end.
        assert_eq!(measure(-30, Some(65), 70, january), Measure::KeineMassnahme);
        assert_eq!(measure(-30, Some(65), 70, february), Measure::Netzausbau);
        assert_eq!(measure(-30, None, 65, february), Measure::Netzausbau);
        assert_eq!(measure(-30, None, 50, february), Measure::KeineMassnahme);
        assert_eq!(measure(-65, Some(5), 55, january), Measure::Netzausbau);
    }
}
