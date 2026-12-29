+++
title = "Erste Schritte"
description = "Den FMS-Leitstand-Desk im Container oder aus dem Quellcode starten, einen § 14a-Referenztag simulieren und das hashverkettete Nachweisprotokoll prüfen."
weight = 1

[extra]
seo_title = "Ein § 14a-Flexibilitätsmanagementsystem lokal starten"
group = "start"
+++

## Demo im Container starten {#run-the-demo-in-a-container}

```sh
just demo        # oder: docker compose -f deploy/compose.yaml up --wait
```

Öffnen Sie <http://127.0.0.1:8787/>. Der Container stellt eine synthetische Strangaufzeichnung bereit, braucht kein Token und antwortet nur auf dem Loopback Ihres Rechners; Metriken liegen unter <http://127.0.0.1:9464/metrics>. `just demo-down` beendet ihn, `just demo build` baut das Image aus dem Quellcode, und `just doctor` listet fehlende Werkzeuge auf.

## Aus dem Quellcode bauen {#build-from-source}

Mit Rust 1.96 oder neuer führen Sie im Wurzelverzeichnis des Workspace aus:

```sh
cargo install --locked --path crates/fms
cargo install --locked --path services/fmsd
fmsd serve --demo partial-delivery --port 0
```

Der Leitstand-Desk öffnet einen synthetischen Strang mit zwei aufgezeichneten EMS-Antworten. Öffnen Sie die ausgegebene Untersuchungs-URL, wählen Sie die Antwort jedes Ziels und prüfen Sie dann den nächsten Messwert des Transformators. Strg-C beendet den Dienst. [Teilzustellung Schritt für Schritt](@/docs/operator.de.md#inspect-a-recorded-partial-delivery)

## Einen Tag durchspielen {#run-a-day}

```sh
fms days
fms sim cold-snap
```

Der Bericht vergleicht Auslastung des Transformators, Engpassminuten und Spannung mit und ohne FMS und zählt jede Begrenzung unterhalb der geschützten Mindestleistung. `fms sim all` spielt alle zehn Referenztage durch; `--seed` erzeugt einen anderen simulierten Strang. [Eingaben und Szenarien des Simulators](@/docs/simulator.de.md)

## Nachweis aufbewahren {#keep-the-evidence}

```sh
fms sim cold-snap --out day/
fms verify day/evidence.jsonl
fms explain day/evidence.jsonl H101c
fms publish review --manifest day/reporting-month.json
```

`verify` prüft die Hashkette. `explain` listet die Begrenzungen eines Netzanschlusses mit Begründung und Quittung. Die Prüfung des Berichtsmonats meldet ihn als blockiert, weil die Simulation nur einen Tag davon abdeckt. [Prüfung und Export des Berichtsmonats](@/docs/evidence.de.md#review-a-reporting-month)

## Korrigierten Strang ausprobieren {#try-a-corrected-feeder}

```sh
fmsd example baseline --out baseline.json
fmsd example corrected --out corrected.json
fmsd compare baseline.json corrected.json
```

`compare` zeigt die erste geänderte Entscheidung und endet mit Exit-Code 1, weil vom korrigierten Messwert des Netzanschlusses weniger steuerbar ist und die Begrenzungen dadurch sinken. [Die geänderte Entscheidung im Desk öffnen](@/docs/feeder-replay.de.md#rehearse-a-handoff-with-the-installed-service)
