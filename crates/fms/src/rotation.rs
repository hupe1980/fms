//! `fms rotation FILE`: a station's per-phase currents in, the phase rotation that clears an
//! overload the balanced view does not see out — a grid measure (Ziff. 7.1 c), never a command.
//! With a charger register it names the chargers, with the time of the move it checks the result.

use crate::Style;
use fms_core::phases::{self, ASSUMPTIONS, Assessment, Phase, Series, Shift, Verdict};
use fms_core::rotation::{self, AssetPlan, Charger, Effect, Move, Outcome, Step};
use jiff::Timestamp;
use std::path::Path;
use std::process::ExitCode;

/// How to print the result.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// A table for the terminal.
    Text,
    /// JSON, with the assumptions.
    Json,
    /// The Ziff. 7.1 c entry in German, for the measure documentation. Names no charger.
    Markdown,
    /// The field crew's work sheet in German, a page to print (needs --chargers).
    Sheet,
}

pub fn run(file: &Path, chargers: Option<&Path>, moved_at: Option<Timestamp>, format: Format, trigger: f64, st: &Style) -> Result<ExitCode, String> {
    if !(0.8..=1.0).contains(&trigger) {
        return Err(format!("--trigger {trigger} is outside 0.8–1.0 (FNN Hinweis 2c)"));
    }
    if format == Format::Sheet && chargers.is_none() {
        return Err("--format sheet needs --chargers: a crew needs to know which".into());
    }
    let margin = fms_core::rules::RuleSet::current().margin;
    let text = crate::bench::read_bounded(file)?;
    let series = phases::from_csv(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    if series.is_empty() {
        return Err(format!("{}: no readings", file.display()));
    }
    if let Some(at) = moved_at {
        return effect(&series, at, format, trigger, margin, st);
    }
    let all: Vec<Assessment> = series.iter().map(|s| phases::assess(s, trigger, margin)).collect();
    let register = match chargers {
        Some(path) => rotation::chargers_from_csv(&crate::bench::read_bounded(path)?).map_err(|e| format!("{}: {e}", path.display()))?,
        None => Vec::new(),
    };
    let plan = match chargers {
        Some(path) => Some(rotation::plan(&series, &register, trigger, margin).map_err(|e| format!("{}: {e}", path.display()))?),
        None => None,
    };
    match format {
        Format::Json => {
            let mut doc = serde_json::json!({ "assets": all, "assumptions": ASSUMPTIONS });
            if let (Some(plan), Some(o)) = (&plan, doc.as_object_mut()) {
                o.insert("plan".into(), serde_json::to_value(plan).map_err(|e| e.to_string())?);
            }
            print_json(&doc)?;
        }
        Format::Markdown => print!("{}", markdown(&all, plan.as_deref())),
        Format::Sheet => print!("{}", sheet(&all, plan.as_deref().unwrap_or_default(), &register)),
        Format::Text => {
            text_table(&all, st);
            if let Some(plan) = &plan {
                text_plan(plan, &register, st);
            }
            assumptions(st);
        }
    }
    // Exit 1 when an asset needs a grid measure: something for a person to decide.
    Ok(if all.iter().any(needs) { ExitCode::from(1) } else { ExitCode::SUCCESS })
}

fn needs(a: &Assessment) -> bool {
    matches!(a.verdict, Verdict::Rotate | Verdict::Reinforce)
}

fn print_json(doc: &serde_json::Value) -> Result<(), String> {
    println!("{}", serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?);
    Ok(())
}

fn assumptions(st: &Style) {
    println!();
    for line in ASSUMPTIONS {
        println!("{}", st.dim(line));
    }
}

fn percents(p: [f64; 3]) -> String {
    p.map(|x| format!("{x:.0}")).join(" / ")
}

fn text_table(all: &[Assessment], st: &Style) {
    println!("{}", st.bold("Phase rotation · per-phase station currents"));
    println!(
        "{}",
        st.dim(&format!(
            "Phase-only: a conductor above its rating while the mean phase stays below the trigger ({:.0} %). § 14a cannot reach it (4.2 kW > 3.7 kW).",
            all.first().map_or(90.0, |a| a.trigger * 100.0)
        ))
    );
    println!();
    println!(
        "{}",
        st.dim(&format!("{:<12} {:<10} {:>8} {:>11} {:>22} {:>7}  {}", "station", "asset", "rated", "phase-only", "peak L1 / L2 / L3", "mean", "measure"))
    );
    for a in all {
        let measure = match (&a.verdict, &a.rotation) {
            (Verdict::WithinRating, _) => st.good("none needed"),
            (Verdict::Controlled, _) => format!("§ 14a: the balanced view sees it ({:.0} min)", a.balanced_minutes),
            (Verdict::Rotate, Some(r)) => st.accent(&format!("rotate: {r} → {:.1} %", r.peak_percent_after)),
            _ => st.bad(&format!("reinforce: {} chargers do not clear it", phases::MAX_MOVES)),
        };
        println!(
            "{:<12} {:<10} {:>6} A {:>7} min {:>22} {:>5.0} %  {measure}",
            a.station,
            a.asset,
            a.rated_a.round(),
            a.phase_only_minutes.round(),
            format!("{} %", percents(a.peak_percent)),
            a.peak_mean_percent
        );
    }
}

/// How many chargers a list prints before it counts the rest.
const LISTED: usize = 20;

fn text_plan(plan: &[AssetPlan], register: &[Charger], st: &Style) {
    println!();
    let measured = register.iter().filter(|c| c.measured.is_some()).count();
    println!("{}", st.bold(&format!("Which chargers · {measured} of {} measured", register.len())));
    if plan.is_empty() {
        println!("no asset that a rotation clears");
    }
    for p in plan {
        println!();
        println!("{} {}", p.station, st.bold(&p.asset));
        match &p.step {
            Step::Move { moves, .. } if moves.is_empty() => println!("  {}", st.good(&p.step.to_string())),
            Step::Move { moves, peak_percent_after } => {
                for m in moves {
                    println!(
                        "  move {:<16} {} → {}   {}",
                        m.charger,
                        m.from,
                        m.to,
                        st.dim(&swap(m, ", ").map_or_else(String::new, |t| format!("terminals {t}")))
                    );
                }
                println!("  {}", st.good(&format!("worst conductor afterwards {peak_percent_after:.1} %")));
            }
            Step::Measure { phases, next } => {
                for l in phases {
                    println!("  {}", st.accent(&format!("{} chargers on {} are needed, {} known", l.needed, l.phase, l.found)));
                }
                println!("  measure in this order until they are:");
                println!("  {}", next.iter().take(LISTED).map(String::as_str).collect::<Vec<_>>().join(", "));
                if next.len() > LISTED {
                    println!("  … and {} more (--format sheet lists all)", next.len() - LISTED);
                }
            }
            Step::Short { .. } => println!("  {}", st.bad(&p.step.to_string())),
        }
    }
}

/// `L1 ← L2`: the terminal and the terminal whose wire it gets.
fn swap(m: &Move, between: &str) -> Option<String> {
    m.terminals().map(|t| t.map(|(t, wire)| format!("{t} ← {wire}")).join(between))
}

fn effect(series: &[Series], at: Timestamp, format: Format, trigger: f64, margin: f64, st: &Style) -> Result<ExitCode, String> {
    let all = series
        .iter()
        .map(|s| rotation::effect(s, at, trigger, margin).ok_or_else(|| format!("{} {}: needs readings before and after {at}", s.station, s.asset)))
        .collect::<Result<Vec<Effect>, _>>()?;
    match format {
        Format::Json => print_json(&serde_json::json!({ "moved_at": at, "effect": all, "assumptions": ASSUMPTIONS }))?,
        Format::Markdown => print!("{}", effect_markdown(&all, at)),
        Format::Text | Format::Sheet => {
            println!("{}", st.bold(&format!("Phase rotation · before and after {at}")));
            println!();
            println!(
                "{}",
                st.dim(&format!(
                    "{:<12} {:<10} {:>11} {:>22} {:>11} {:>22}  {}",
                    "station", "asset", "phase-only", "peak L1 / L2 / L3", "since", "peak L1 / L2 / L3", "result"
                ))
            );
            for e in &all {
                let result = match e.outcome {
                    Outcome::NothingToClear => st.dim("nothing to clear"),
                    Outcome::Cleared => st.good(&format!("cleared: {:.0} min at the load that overloaded it, no overload", e.comparable_minutes)),
                    Outcome::NotCleared => st.bad("not cleared: plan again with the readings since the move"),
                    Outcome::TooEarly => st.accent(&format!(
                        "too early: {:.0} of {:.0} min at {:.0} % mean loading or more",
                        e.comparable_minutes, e.needed_minutes, e.load_percent
                    )),
                };
                let side = |a: &Assessment| format!("{:>7} min {:>22}", a.phase_only_minutes.round(), format!("{} %", percents(a.peak_percent)));
                println!("{:<12} {:<10} {} {}  {result}", e.before.station, e.before.asset, side(&e.before), side(&e.after));
            }
        }
    }
    let done = all.iter().all(|e| matches!(e.outcome, Outcome::Cleared | Outcome::NothingToClear));
    Ok(if done { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn de(v: f64) -> String {
    format!("{v:.0}")
}

/// One decimal, German.
fn de1(v: f64) -> String {
    format!("{v:.1}").replace('.', ",")
}

const TITLE_71C: &str = "## Maßnahmen zur Vermeidung der Reduzierung (BK6-22-300 Anlage 1 Ziff. 7.1 c)\n\n";

const ASSUMPTIONS_DE: &str = "Annahmen (ingenieurmäßige Einschätzung ⚠): eine einphasige Ladeeinrichtung bezieht 16 A (3,7 kW bei 230 V); eine verlegte bezieht diesen Strom immer dann, wenn er ihrem neuen Leiter schadet, und auf dem alten nur in den überlasteten Minuten. ⚠ nach Veröffentlichungen von Netzbetreibern, nicht am Normtext geprüft: VDE-AR-N 4100 begrenzt den einphasigen Anschluss auf 4,6 kVA und verlangt seit 2026 ab der zweiten Ladeeinrichtung eines Anschlusses wechselnde Außenleiter.";

/// The Ziff. 7.1 c entry: what the DSO does to avoid reducing anyone's supply.
fn markdown(all: &[Assessment], plan: Option<&[AssetPlan]>) -> String {
    let mut s = String::from(TITLE_71C);
    let needing: Vec<&Assessment> = all.iter().filter(|a| needs(a)).collect();
    if needing.is_empty() {
        s.push_str("Kein Leiter über seinem Bemessungsstrom, den die symmetrische Sicht nicht sieht: keine Maßnahme.\n");
        return s;
    }
    s.push_str("| Station | Betriebsmittel | Befund | Maßnahme |\n|---|---|---|---|\n");
    for a in needing {
        let [p1, p2, p3] = a.peak_percent.map(de);
        let finding = format!(
            "{} min nur auf einem Leiter über Bemessungsstrom ({} A); Spitze L1/L2/L3 {p1}/{p2}/{p3} %, Mittel {} %",
            de(a.phase_only_minutes),
            de(a.rated_a),
            de(a.peak_mean_percent)
        );
        let step = plan.and_then(|p| p.iter().find(|p| p.station == a.station && p.asset == a.asset)).map(|p| &p.step);
        let measure = match (step, &a.rotation) {
            (Some(Step::Move { moves, peak_percent_after }), _) if moves.is_empty() => {
                format!(
                    "Netzoptimierung: mit dem Phasentausch an den übrigen Betriebsmitteln der Station behoben; erwartete Spitze {} %",
                    de1(*peak_percent_after)
                )
            }
            (Some(Step::Move { moves, peak_percent_after }), _) => {
                let mut shifts: Vec<Shift> = Vec::new();
                for m in moves {
                    match shifts.iter_mut().find(|s| (s.from, s.to) == (m.from, m.to)) {
                        Some(s) => s.chargers += 1,
                        None => shifts.push(Shift { from: m.from, to: m.to, chargers: 1 }),
                    }
                }
                rotate_de(&shifts, *peak_percent_after) + "; Außenleiter vor Ort gemessen"
            }
            (Some(Step::Measure { phases, next }), _) => {
                let lack: Vec<String> =
                    phases.iter().map(|l| format!("{} Ladeeinrichtungen auf {} zu verlegen, {} gemessen", l.needed, l.phase, l.found)).collect();
                format!("Netzoptimierung in Vorbereitung: {}; Außenleiter von {} Ladeeinrichtungen noch zu messen", lack.join("; "), next.len())
            }
            (Some(Step::Short { phases, .. }), _) => {
                format!("Prüfen: die erfassten Ladeeinrichtungen auf {} genügen für einen Phasentausch nicht", and_de(phases))
            }
            (None, Some(r)) => rotate_de(&r.shifts, r.peak_percent_after),
            (None, None) => "Netzausbau: ein Phasentausch genügt nicht".to_owned(),
        };
        s.push_str(&format!("| {} | {} | {finding} | {measure} |\n", a.station, a.asset));
    }
    s.push_str(&format!("\n{ASSUMPTIONS_DE}\n"));
    s
}

fn rotate_de(shifts: &[Shift], peak: f64) -> String {
    let n: usize = shifts.iter().map(|s| s.chargers).sum();
    let list: Vec<String> = shifts.iter().map(Shift::to_string).collect();
    let what = if n == 1 { "einer Ladeeinrichtung".to_owned() } else { format!("{n} Ladeeinrichtungen") };
    format!("Netzoptimierung: Phasentausch von {what} ({}); erwartete Spitze {} %", list.join(", "), de1(peak))
}

/// `L1` or `L1 und L2`.
fn and_de(phases: &[Phase]) -> String {
    phases.iter().map(Phase::to_string).collect::<Vec<_>>().join(" und ")
}

fn effect_markdown(all: &[Effect], at: Timestamp) -> String {
    let when = at.to_zoned_datetime(fms_core::time::berlin());
    let mut s = format!("{TITLE_71C}Wirkung des Phasentauschs vom {}:\n\n", when.strftime("%d.%m.%Y, %H:%M Uhr"));
    if all.iter().all(|e| e.outcome == Outcome::NothingToClear) {
        s.push_str("Vorher keine Überlastung, die nur ein Leiter sieht: nichts zu beheben.\n");
        return s;
    }
    s.push_str("| Station | Betriebsmittel | Vorher | Seither | Ergebnis |\n|---|---|---|---|---|\n");
    for e in all.iter().filter(|e| e.outcome != Outcome::NothingToClear) {
        let side = |a: &Assessment| {
            let [p1, p2, p3] = a.peak_percent.map(de);
            format!("{} min über Bemessungsstrom; Spitze L1/L2/L3 {p1}/{p2}/{p3} %", de(a.phase_only_minutes))
        };
        let result = match e.outcome {
            Outcome::NothingToClear => "keine Überlastung zu beheben".to_owned(),
            Outcome::Cleared => format!("behoben: {} min bei vergleichbarer Last ohne Überlastung", de(e.comparable_minutes)),
            Outcome::NotCleared => "nicht behoben".to_owned(),
            Outcome::TooEarly => format!("noch offen: {} von {} min bei vergleichbarer Last", de(e.comparable_minutes), de(e.needed_minutes)),
        };
        s.push_str(&format!("| {} | {} | {} | {} | {result} |\n", e.before.station, e.before.asset, side(&e.before), side(&e.after)));
    }
    s
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const SHEET_HEAD: &str = r#"<!doctype html>
<html lang="de">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Arbeitsblatt Phasentausch</title>
<style>
:root{color-scheme:light}
body{font:11pt/1.4 system-ui,sans-serif;color:#111;background:#fff;max-width:190mm;margin:10mm auto;padding:0 5mm}
h1{font-size:18pt;margin:0}h2{font-size:13pt;margin:8mm 0 2mm;border-bottom:2px solid #111;break-after:avoid}
p,ul{margin:1.5mm 0}ul{padding-left:6mm}
table{border-collapse:collapse;width:100%;margin:2mm 0}thead{display:table-header-group}tr{break-inside:avoid}
th,td{border:1px solid #777;padding:1.6mm 2mm;text-align:left;vertical-align:top}th{background:#eee;font-size:9pt}
td.n{white-space:nowrap}td.w{height:9mm;min-width:16mm}.big{font-size:14pt;font-weight:700;white-space:nowrap}
.warn{border:2px solid #b00;padding:2mm 4mm;margin:4mm 0;break-inside:avoid}
.sign{display:flex;gap:8mm;margin-top:14mm;break-inside:avoid}.sign span{flex:1;border-top:1px solid #111;font-size:9pt}
small{color:#444}
@media print{body{margin:0;padding:0;max-width:none}@page{size:A4;margin:14mm}}
</style>
"#;

const SHEET_SAFETY: &str = r#"<div class="warn"><b>Vor Beginn</b><ul>
<li>Nur Elektrofachkräfte. Es gelten die fünf Sicherheitsregeln (DIN VDE 0105-100) und die Arbeitsanweisung des Betreibers; dieses Blatt ersetzt sie nicht.</li>
<li>Die Ladeeinrichtung gehört zur Kundenanlage: Zustimmung des Anschlussnehmers, Ausführung durch einen eingetragenen Installationsbetrieb (§ 13 NAV).</li>
<li>L1, L2 und L3 in den Tabellen sind die Leiter <b>der Station</b>. Die Beschriftung im Haus kann abweichen. Nur ein Phasenidentifikationsgerät mit Referenz an der Station stellt sie fest; ein Spannungsprüfer oder Drehfeldmessgerät kann es nicht.</li>
</ul></div>
"#;

/// The crew's work sheet: what to measure, what to move, with room for what they found.
fn sheet(all: &[Assessment], plan: &[AssetPlan], register: &[Charger]) -> String {
    let mut s = String::from(SHEET_HEAD);
    s.push_str("<h1>Arbeitsblatt Phasentausch</h1>\n<p>Netzoptimierung nach BK6-22-300 Anlage 1 Ziff. 7.1 c</p>\n");
    if plan.is_empty() {
        s.push_str("<p>Kein Betriebsmittel, dem ein Phasentausch hilft: nichts zu tun.</p>\n");
        return s;
    }
    s.push_str(SHEET_SAFETY);
    // A charger behind a feeder and its transformer is measured once.
    let mut listed = std::collections::BTreeSet::new();
    for p in plan {
        s.push_str(&format!("<h2>Station {} · {}</h2>\n", esc(&p.station), esc(&p.asset)));
        if let Some(a) = all.iter().find(|a| a.station == p.station && a.asset == p.asset) {
            let [p1, p2, p3] = a.peak_percent.map(de);
            s.push_str(&format!("<p>Spitze L1/L2/L3: {p1}/{p2}/{p3} % von {} A</p>\n", de(a.rated_a)));
        }
        match &p.step {
            Step::Move { moves, .. } if moves.is_empty() => s.push_str("<p>Mit den Arbeiten an den übrigen Betriebsmitteln der Station behoben.</p>\n"),
            Step::Move { moves, peak_percent_after } => {
                s.push_str("<table><thead><tr><th>Ladeeinrichtung</th><th>Zuletzt gemessen</th><th>Klemme L1: Stationsleiter</th><th>Klemme ← bisheriger Leiter an Klemme</th><th>Vorher gemessen</th><th>Nachher gemessen</th><th>Drehfeld rechts</th></tr></thead>\n");
                for m in moves {
                    let last = register.iter().find(|c| c.id == m.charger).and_then(|c| c.measured.as_ref());
                    let last = last.map_or_else(String::new, |l| format!("{} · {}<br>{}", l.on.strftime("%d.%m.%Y"), esc(&l.by), esc(&l.with)));
                    let (how, field) = match swap(m, "<br>") {
                        Some(t) => (t, "☐ vorher<br>☐ nachher"),
                        None => (format!("Leiter auf {} der Station", m.to), "–"),
                    };
                    s.push_str(&format!(
                        "<tr><td><b>{}</b></td><td><small>{last}</small></td><td class=\"big\">{} → {}</td><td class=\"n\">{how}</td><td class=\"w\"></td><td class=\"w\"></td><td class=\"n\">{field}</td></tr>\n",
                        esc(&m.charger), m.from, m.to
                    ));
                }
                s.push_str(&format!("</table>\n<p>Erwartete Spitze danach: {} %.</p>\n<ul>\n<li>Weicht „Vorher gemessen“ von der Tabelle ab: nicht umklemmen, Messung ins Register eintragen, neu planen.</li>\n<li>Nach dem Umklemmen prüfen nach DIN VDE 0100-600, Drehfeld wie vorher.</li>\n<li>Uhrzeit der letzten Umklemmung: ____________________ (für die Wirkungsprüfung)</li>\n</ul>\n", de1(*peak_percent_after)));
            }
            Step::Measure { phases, next } => {
                let until: Vec<String> = phases.iter().map(|l| format!("<b>{} Ladeeinrichtungen auf {}</b> (bekannt: {})", l.needed, l.phase, l.found)).collect();
                s.push_str(&format!("<p>Zuerst messen, von oben nach unten, bis {} bekannt sind. Noch nichts umklemmen.</p>\n", until.join(" und ")));
                let open: Vec<&String> = next.iter().filter(|id| listed.insert(id.as_str())).collect();
                if open.len() < next.len() {
                    s.push_str(&format!("<p>{} davon stehen schon in einer Tabelle weiter oben.</p>\n", next.len() - open.len()));
                }
                if open.is_empty() {
                    continue;
                }
                s.push_str("<table><thead><tr><th>Ladeeinrichtung</th><th>Leiter × Strom</th><th>Klemme L1 liegt auf Stationsleiter</th><th>Datum</th><th>Firma</th><th>Gerät</th></tr></thead>\n");
                for id in open {
                    let size = register.iter().find(|c| c.id == *id).map_or_else(String::new, |c| format!("{} × {} A", u8::from(c.conductors), c.amps.to_string().replace('.', ",")));
                    s.push_str(&format!("<tr><td><b>{}</b></td><td>{size}</td><td>☐ L1 &nbsp; ☐ L2 &nbsp; ☐ L3</td><td class=\"w\"></td><td class=\"w\"></td><td class=\"w\"></td></tr>\n", esc(id)));
                }
                s.push_str("</table>\n");
            }
            Step::Short { phases, found } => s.push_str(&format!(
                "<p>Auf {} sind {found} Ladeeinrichtungen bekannt; auch mit allen ungemessenen genügt ein Phasentausch nicht. Register auf Vollständigkeit prüfen, sonst Netzausbau.</p>\n",
                and_de(phases)
            )),
        }
    }
    s.push_str(&format!("<p><small>{ASSUMPTIONS_DE}</small></p>\n"));
    s.push_str("<p>Jede Messung kommt ins Register: Leiter, Firma, Datum, Gerät. Firma statt Name, denn ein Name ist ein personenbezogenes Datum.</p>\n<div class=\"sign\"><span>Datum</span><span>Firma</span><span>Unterschrift</span></div>\n");
    s
}
