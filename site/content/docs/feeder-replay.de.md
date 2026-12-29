+++
title = "Einen Strang in Betrieb nehmen und nachspielen"
description = "Direkt- und EMS-Zuordnungen prüfen, Strang-Exporte offline nachspielen und vergleichen, jede Begrenzung bis zu ihren Messwerten zurückverfolgen."
weight = 12

[extra]
seo_title = "Niederspannungsstrang in Betrieb nehmen und nachspielen"
group = "operate"
+++

Ein Strang-Export enthält die Topologie eines Strangs, seine Anschlüsse mit ihren Geräten und Steuerzielen sowie die zeitgestempelten Messwerte und Entscheidungstakte eines Prüfzeitraums. `fmsd` spielt ihn offline durch dieselbe Entscheidungslogik, sodass sich Inbetriebnahmedaten, eine strittige Begrenzung oder ein korrigierter Export prüfen lassen, bevor irgendetwas versendet wird. Jeder Steuerdatensatz in einem Nachspiel ist ein Vorschlag.

## Eine Übergabe mit dem installierten Dienst proben {#rehearse-a-handoff-with-the-installed-service}

Schreiben Sie in einem neuen Verzeichnis die beiden synthetischen Exporte, die der Dienst mitbringt, und vergleichen Sie sie:

```sh
fmsd example baseline --out baseline.json
fmsd example corrected --out corrected.json
fmsd compare baseline.json corrected.json
```

Jeder Schreibbefehl gibt den SHA-256 der erzeugten Datei aus und überschreibt keine vorhandene Datei. Der korrigierte Export ändert beide Eingänge desselben Anschluss-Messwerts: Von seinen 25 kW beziehen die steuerbaren Geräte 21 und der Haushalt 4. `compare` endet mit 1 und zeigt auf `bay-1` bei `cycle-1`, wo sich die vorgeschlagene Begrenzung von 6,065 kW auf 4,2 kW ändert: Was der Haushalt bezieht, lässt sich nicht begrenzen, also geben die Geräte mehr. Exit 0 heißt: Entscheidungen und Beobachtungsabdeckung stimmen überein; Exit 2 heißt: Die Eingaben sind ungültig oder nicht vergleichbar.

Setzen Sie `FMS_REVIEW_TOKEN` und öffnen Sie eine der Dateien mit `fmsd serve --bundle baseline.json --expect-sha256 DIGEST`, mit dem für diese Datei ausgegebenen Digest. Suchen Sie im Leitstand-Desk nach **bay-1**, öffnen Sie die erste Begrenzung und wählen Sie **Originalnachweis**. **Link kopieren** hält diesen Datensatz, seine Nachweisseite, den Kopf des Nachweisprotokolls und die genaue Identität des Exports fest. Zum erneuten Öffnen des Links sind dieselbe Desk-Adresse und dasselbe Nachspiel nötig.

Hat eine Kollegin inzwischen ein korrigiertes oder erweitertes Nachspiel geladen, meldet der Desk die Abweichung. Stellen Sie unter dieser Adresse die ursprüngliche Eingabe wieder her und wählen Sie **Aufzeichnung erneut prüfen**, um den Datensatz erneut zu öffnen, oder **Aktuelles Vorfallregister öffnen**, um neu zu beginnen. Benachrichtigungslinks aus der Leitwarte verfolgen ihren Vorfall weiterhin im aktuellen Register. Ein kopierter Link enthält weder Suchtext noch Dateipfad noch Zugangsdaten.

## Ein Strang-Protokoll prüfen {#review-a-feeder-log}

```sh
fms sim cold-snap --out run
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
fmsd serve --log run/evidence.jsonl --feeder "North feeder"
```

Melden Sie sich als `operator` mit dem Token als Passwort an. Um gegen einen unabhängig festgehaltenen Kettenkopf zu prüfen, ergänzen Sie `--expect-head HASH`. Der Dienst prüft die gesamte Datei, bevor er Daten ausliefert. Eine in sich stimmige Hashkette beweist weder ihre Herkunft noch, dass sie nicht an einem gültigen Datensatz abgeschnitten wurde; dafür ist der unabhängige Kettenkopf da. Die Ansicht bleibt beim zuletzt aufgezeichneten Ereignis, bis Sie mit einer anderen Datei neu starten. Zeiten im Browser sind Berliner Zeit mit UTC-Versatz.

## Eine Entscheidung aus Zählerwerten nachvollziehen {#reproduce-a-decision-from-meter-inputs}

Spielen Sie im Wurzelverzeichnis des Checkouts den synthetischen Export nach, behalten Sie den JSON-Bericht und öffnen Sie dieselbe Eingabe im Desk:

```sh
bundle=services/fmsd/fixtures/feeder-export.json
cargo run -p fmsd -- replay-input "$bundle" --evidence proposed.jsonl > run-report.json
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
cargo run -p fmsd -- serve --bundle "$bundle"
```

Suchen Sie unter **Vorfälle** nach **H1**, öffnen Sie die Leistungsbegrenzung und klappen Sie **Source readings** auf. Der Messwert von 11 kW in Zeile `m-001` führt zu einer vorgeschlagenen Begrenzung auf 8,55 kW; der Messwert kommt zweimal an und zählt einmal. Der nächste Takt, sechs Minuten nach der Messung, findet keine frische Beobachtung und eröffnet einen Vorfall. Zusätzlich zeichnet die Entscheidungslogik eine Wiederholung der unbestätigten Begrenzung auf.

Für eine erneute Prüfung übergeben Sie beiden Befehlen `--expect-sha256 HEX` mit dem bei der Annahme unabhängig festgehaltenen Digest. Der Bericht verknüpft die genauen Eingabebytes mit dem Digest des Programms, den Konfigurationsständen und dem Kettenkopf der Ausgabe. Eine Neuformatierung des JSON oder geänderte Konfigurationsbytes unter demselben Revisionsetikett ändern den Eingabe-Digest. Ein übereinstimmender Digest belegt die Identität mit der aufbewahrten Kopie; Herkunft und Freigabe des Exports verantwortet der Netzbetreiber gesondert.

### Beobachtungsabdeckung prüfen {#review-observation-coverage}

Klappen Sie **Messabdeckung** über dem Vorfallsregister auf, auch bei einem ruhigen Nachspiel. Jede Zeile ist ein physischer Anschluss; jeder ausgewertete Entscheidungstakt zählt in genau einer Spalte.

| Spalte | Was die Netzzustandsermittlung in diesem Takt verwendet hat |
|---|---|
| Direct meter | Eine frische, angenommene Messung am Anschluss |
| Upstream estimate | Einen angenommenen Messwert eines vorgelagerten Betriebsmittels, der die Schätzung für den Anschluss eingrenzt |
| Unobserved | Nur die vorherige Schätzung |

Der erste unbeobachtete Takt zeigt seine Ordnungszahl und seinen Zeitstempel. Eine einzelne Lücke an zwei Anschlüssen zählt in der Strang-Zusammenfassung einmal, doppelte Eingabezeilen zählen einmal. Takte unter einem nicht gültigen Regelwerk werden gesondert aufgeführt. Die Zählungen beschreiben die im Export vorhandenen Entscheidungstakte; `clock_gaps` im Bericht listet lange Abstände zwischen Takten.

Im Mixed-Feeder-Beispiel hat H1 zwei Takte mit direkter Messung und einen unbeobachteten, und seine beiden Steuerziele teilen sich diesen einen Zähler. **Source readings** an einer Leistungsbegrenzung zeigen die gleichzeitigen Messwerte von 25 kW für den Anschluss H1 und das Betriebsmittel T1, beide von `smgw-H1`, Zeilen `m-001` und `t-001`; die CLI führt beide unter `proposed_limits[].input_rows`. Beim letzten Takt zeigt **Rejected observation** die spätere Transformatorspitze in Zeile `t-spike` mit ihrem Messwert und dem Grund der Zurückweisung. Im Bericht nennt `rejections[].source_row` die Messung und `trigger_row` den Eingang oder Takt, der sie zurückgewiesen hat. So geben Sie die Abdeckung aus dem Checkout aus:

```sh
cargo run -p fmsd -- replay-input crates/fms-adapters/fixtures/mixed-feeder.json | jq .coverage
```

Ein angemeldeter Client liest dasselbe Objekt über `GET /api/v1/replay/coverage` oder das lesende MCP-Werkzeug `get_replay_coverage`; der Eingabe-Digest kennzeichnet den Export. Ein Nachweisprotokoll allein und die mitgelieferte Vorfalls-Demo enthalten zu wenig Eingabe, um die Abdeckung zu berechnen.

### Strang-Export v2 {#feeder-export-v2}

Gehen Sie vom eingecheckten Beispiel `crates/fms-adapters/fixtures/mixed-feeder.json` aus. Deklarieren Sie einen Strang, einen Topologiestand, einen Zuordnungsstand, die Leistungseinheit (`kW`) und das Regelwerk (`bk6-22-300/netzorientiert/2026-12`). Geben Sie die Nennspannung des Netzes in kV und die Leitungswiderstände in Ohm an. Jeder Netzanschluss wird einem Knoten zugeordnet und deklariert seine Geräte und Steuerziele. Eine angegebene Markt-Ressourcenkennung (SR-ID) muss eindeutig sein. Ein Export umfasst bis zu 128 Anschlüsse, 256 Leitungen und 10.000 Zeilen in höchstens 8 MiB.

Jede Zeile trägt eine stabile ID, den Strang und einen Eingangszeitstempel mit UTC-Versatz. Eine Messung ergänzt ihre Quelle, den Messzeitpunkt und einen Anschluss- oder Betriebsmittel-Messwert. Quelle, Messzeitpunkt und Ziel kennzeichnen zusammen genau einen Messwert; ein Gateway kann zum selben Zeitpunkt mehrere Anschlüsse und Betriebsmittel melden. Beansprucht eine zweite Zeilen-ID dieselbe Quelle, denselben Zeitpunkt und dasselbe Ziel, ist der Export mehrdeutig und der Import schlägt fehl. Ein Takt führt zu seinem Eingangszeitpunkt einen Entscheidungszyklus aus. Halten Sie die Zeilen in nicht abnehmender Eingangsreihenfolge; bei Gleichstand entscheidet die Reihenfolge in der Datei, setzen Sie einen Messwert also vor den Takt, der ihn verwenden soll. Bei einer identischen Wiederholung gilt der erste Eingang; eine wiederverwendete ID mit anderem Inhalt führt zur Zurückweisung des Exports.

Nehmen Sie auch während erwarteter Beobachtungslücken und bis zum Ende des Prüfzeitraums Takte auf. Der Bericht listet Abstände zwischen Takten, die das fünfminütige Frischefenster überschreiten, Messwerte, die schon beim Eingang veraltet sind, Zurückweisungen durch die Entscheidungslogik sowie Übergänge zwischen veraltet und wiederhergestellt, jeweils nur für den gelieferten Zeitraum. Das Nachspiel endet mit der letzten Zeile, und die Nachweisdatei wird nur bei einem gültigen Lauf geschrieben.

## Direkt- und EMS-Ziele in Betrieb nehmen {#commission-direct-and-ems-targets}

Prüfen Sie im Wurzelverzeichnis des Checkouts denselben Strang vor und nach einer Entscheidung:

```sh
bundle=crates/fms-adapters/fixtures/mixed-feeder.json
cargo run -p fmsd -- commission "$bundle" --on 2026-01-15
cargo run -p fmsd -- replay-input "$bundle"
export FMS_REVIEW_TOKEN="$(openssl rand -hex 32)"
cargo run -p fmsd -- serve --bundle "$bundle"
```

| Zähler | Ziel | Geräte | Geschützte Mindestleistung |
|---|---|---|---:|
| H1 | bay-1 · direkt | Eine 11-kW-Wallbox | 4,20 kW |
| H1 | ems-1 · EMS | Zwei 7-kW-Wallboxen | 7,56 kW |

Suchen Sie im Desk nach **H1**, um die Verläufe beider Ziele zu finden. Öffnen Sie **ems-1**, um Geräte, Berechnung der Mindestleistung und Quell-Messwert zu sehen. Beide Vorschläge verwenden dieselbe Haushaltsmessung. Bei summarischer Messung rechnet die Aufteilung einem Ziel nur den Bedarf zu, der übrig bleibt, wenn den Geschwisterzielen ihre volle installierte Leistung zugestanden wird. Quittungen werden über Ziel und Message-ID zugeordnet.

Für die reine Inbetriebnahme darf der Export `rows` weglassen; ein Nachspiel braucht mindestens einen Entscheidungstakt. `commission` listet für das angegebene Berliner Datum die wirksame Mitgliedschaft, die Nachweisreferenzen der Geräte und die Berechnung der Mindestleistung nach Anlage 1 für jedes Ziel. Ein Mitglied, das erst später teilnahmepflichtig wird, kann bereits in der deklarierten Mitgliedschaft stehen, bevor es zur Mindestleistung beiträgt. Eine gültige Zuordnung gibt `status: "ready"` aus und endet mit 0. Eine ungültige gibt `status: "needs-review"` mit einer Diagnose aus und endet mit einem Wert ungleich 0; korrigieren Sie den Bestand und führen Sie den Befehl erneut aus, bevor Sie einen vorgeschlagenen Auftrag prüfen.

### Teilnahme und Zuordnung {#participation-and-routing}

Jedes Gerät deklariert seinen Betreiber, sein Inbetriebnahmedatum und seine Teilnahmegrundlage. Jedes Nachweisfeld enthält eine lokale Referenz auf den Quelldatensatz des Netzbetreibers. FMS prüft die Angaben und ihre Daten; die Inbetriebnehmerin prüft die referenzierten Unterlagen.

| `participation.basis` | Erforderliche Angaben |
|---|---|
| `standard` | Eine teilnahmepflichtige Neuanlage mit Inbetriebnahme ab dem 1. Januar 2024 |
| `legacy` | Inbetriebnahme vor 2024, `reduced_charge` und `evidence`. Ein vereinbarter vorzeitiger Wechsel ergänzt `transfer.on` und `transfer.evidence`. Eine teilnahmepflichtige Anlage mit reduziertem Netzentgelt wechselt spätestens zum 1. Januar 2029. Bestehende Nachtspeicherheizungen behalten ihre eigene Regelung. |
| `technical-exception` | Sowohl `cannot_control_evidence` als auch `unreasonable_retrofit_evidence`, mit Inbetriebnahme bis zum 31. Dezember 2026 |
| `special-rights` / `non-space-thermal` | Eine `evidence`-Referenz und eine passende Gerätekategorie Ladepunkt bzw. Wärme |

Deklarieren Sie für jedes Ziel die strangweit eindeutige `id`, den `mode` und die `members` (Geräte-IDs, lokal zum Anschluss). Wärmepumpen und Klimaanlagen werden vor der Prüfung der 4,2-kW-Schwelle und der Zuordnung je Anschluss und Betreiber zusammengefasst. Ein Direktziel umfasst eine rechtliche Einheit; ein EMS-Ziel kann mehrere umfassen. Jedes teilnahmepflichtige Mitglied, auch eines, das erst später teilnimmt, braucht genau eine Zuordnung. Dauerhaft ausgenommene Geräte und solche unterhalb der Schwelle bleiben ohne Zuordnung im Bestand. Ein Ziel darf seine zugewiesene Markt-`resource` (SR-ID) tragen; das Nachspiel verwendet lokale IDs, prüfen Sie die SR-ID daher vor dem Versand gegen die Zuordnung des Betreibers. [Anlage 1 §§ 2.4, 4.4–4.5 und 10](https://www.bundesnetzagentur.de/DE/Beschlusskammern/1_GZ/BK6-GZ/2022/BK6-22-300/Beschluss/BK6-22-300_Beschluss_Anlage1.pdf?__blob=publicationFile&v=1) · [Hinweise der Bundesnetzagentur](https://www.bundesnetzagentur.de/DE/Vportal/Energie/SteuerbareVBE/artikel.html)

## Einen korrigierten Strang-Export vergleichen {#compare-a-corrected-feeder-export}

Erzeugen Sie im Wurzelverzeichnis des Checkouts einen ruhigen Strang und entfernen Sie eine Zählerbeobachtung, beide Kopien in einem temporären Verzeichnis:

```sh
work=$(mktemp -d)
jq '.grid.transformer.rating = 200' crates/fms-adapters/fixtures/mixed-feeder.json > "$work/baseline.json"
jq '.rows |= map(select(.id != "m-001"))' "$work/baseline.json" > "$work/corrected.json"
cargo run -p fmsd -- compare "$work/baseline.json" "$work/corrected.json"
```

Bei `cycle-1` wechselt H1 von gemessen zu abgeglichen: Der Transformator-Messwert stützt weiterhin eine Schätzung. Keine Zielaktion ändert sich, wohl aber die Beobachtung, daher endet der Befehl mit 1. Der Vergleich einer Datei mit sich selbst endet mit 0. Ein anderer Strang, eine geänderte Zielmitgliedschaft oder ein abweichender Entscheidungstakt enden mit 2; ebenso eine ungültige Eingabe, mit dem Hinweis, sie vertraulich mit `replay-input` zu untersuchen.

`--json` gibt einen deterministischen, versionierten Bericht aus. Lesen Sie `same_input`, `same_evidence` und `outcome` getrennt: Eine Neuformatierung ändert den Eingabe-Digest, aber nicht die Entscheidungen. Die Zählungen umfassen jeden zugeordneten Takt. Der erste Unterschied nennt alle gleichrangigen Objekte, beide Takt-Zeilen-IDs und für jede vorhandene Aktion ihre Sequenznummer im Nachweisprotokoll und ihre Quellzeilen.

Öffnen Sie jedes Original mit `fmsd serve --bundle FILE --expect-sha256 DIGEST` und seinem eigenen `input_sha256`. Suchen Sie für einen ruhigen Takt seine Zeile in der aufbewahrten Eingabe und prüfen Sie **Messabdeckung**; öffnen Sie für eine vorgeschlagene Aktion ihren Nachweisdatensatz und ihre Quell-Messwerte. Beide Läufe bleiben offline.
