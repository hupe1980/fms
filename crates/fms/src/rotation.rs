//! `fms rotation FILE`: a station's per-phase currents in, the phase rotation that clears an
//! overload the balanced view does not see out — a grid measure (Ziff. 7.1 c), never a command.

use crate::Style;
use fms_core::phases::{self, ASSUMPTIONS, Assessment, Verdict};
use std::path::Path;
use std::process::ExitCode;

/// How to print the assessments.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// A table for the terminal.
    Text,
    /// JSON, with the assumptions.
    Json,
    /// The Ziff. 7.1 c entry in German, for the measure documentation.
    Markdown,
}

pub fn run(file: &Path, format: Format, trigger: f64, st: &Style) -> Result<ExitCode, String> {
    if !(0.8..=1.0).contains(&trigger) {
        return Err(format!("--trigger {trigger} is outside 0.8–1.0 (FNN Hinweis 2c)"));
    }
    let text = crate::bench::read_bounded(file)?;
    let series = phases::from_csv(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    if series.is_empty() {
        return Err(format!("{}: no readings", file.display()));
    }
    let all: Vec<Assessment> = series.iter().map(|s| phases::assess(s, trigger, fms_core::rules::RuleSet::bk6_22_300().margin)).collect();
    // Exit 1 when an asset needs a grid measure: something for a person to decide.
    let code = if all.iter().any(|a| matches!(a.verdict, Verdict::Rotate | Verdict::Reinforce)) { ExitCode::from(1) } else { ExitCode::SUCCESS };
    match format {
        Format::Json => {
            let doc = serde_json::json!({ "assets": all, "assumptions": ASSUMPTIONS });
            println!("{}", serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?);
        }
        Format::Markdown => print!("{}", markdown(&all)),
        Format::Text => text_table(&all, st),
    }
    Ok(code)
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
        let peak = format!("{:.0} / {:.0} / {:.0} %", a.peak_percent[0], a.peak_percent[1], a.peak_percent[2]);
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
            peak,
            a.peak_mean_percent
        );
    }
    println!();
    for line in ASSUMPTIONS {
        println!("{}", st.dim(line));
    }
}

fn de(v: f64) -> String {
    format!("{v:.0}")
}

/// The Ziff. 7.1 c entry: what the DSO does to avoid reducing anyone's supply.
fn markdown(all: &[Assessment]) -> String {
    let mut s = String::from("## Maßnahmen zur Vermeidung der Reduzierung (BK6-22-300 Anlage 1 Ziff. 7.1 c)\n\n");
    let needing: Vec<&Assessment> = all.iter().filter(|a| matches!(a.verdict, Verdict::Rotate | Verdict::Reinforce)).collect();
    if needing.is_empty() {
        s.push_str("Kein Leiter über seinem Bemessungsstrom, den die symmetrische Sicht nicht sieht: keine Maßnahme.\n");
        return s;
    }
    s.push_str("| Station | Betriebsmittel | Befund | Maßnahme |\n|---|---|---|---|\n");
    for a in needing {
        let finding = format!(
            "{} min nur auf einem Leiter über Bemessungsstrom ({} A); Spitze L1/L2/L3 {}/{}/{} %, Mittel {} %",
            de(a.phase_only_minutes),
            de(a.rated_a),
            de(a.peak_percent[0]),
            de(a.peak_percent[1]),
            de(a.peak_percent[2]),
            de(a.peak_mean_percent)
        );
        let measure = match (&a.verdict, &a.rotation) {
            (Verdict::Rotate, Some(r)) => {
                let to: Vec<String> = r.to.iter().map(|(p, n)| format!("{n} auf {p}")).collect();
                format!(
                    "Netzoptimierung: Phasentausch von {} einphasigen Ladeeinrichtungen weg von {} ({}); erwartete Spitze {} %",
                    r.moved(),
                    r.from,
                    to.join(", "),
                    format!("{:.1}", r.peak_percent_after).replace('.', ",")
                )
            }
            _ => "Netzausbau: ein Phasentausch genügt nicht".to_owned(),
        };
        s.push_str(&format!("| {} | {} | {finding} | {measure} |\n", a.station, a.asset));
    }
    s.push_str("\nAnnahmen (ingenieurmäßige Einschätzung ⚠): eine einphasige Ladeeinrichtung bezieht 16 A (3,7 kW bei 230 V); eine verlegte bezieht diesen Strom immer dann, wenn er ihrem neuen Leiter schadet, und auf dem alten nur in den überlasteten Minuten. ");
    s.push_str("⚠ aus dem Gedächtnis, nicht am Normtext geprüft: VDE-AR-N 4100 (2019) begrenzt den einphasigen Anschluss auf 4,6 kVA; die Ausgabe 2026 ist ungeprüft.\n");
    s
}
