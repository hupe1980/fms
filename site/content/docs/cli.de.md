+++
title = "CLI-Referenz"
description = "fms- und fmsd-Befehle für Simulation, Nachweis, Berichtswesen, Strangimport, Inbetriebnahme, Wiedergabe, Telemetrie, Flexibilitätsmarkt und Löschung."
weight = 40

[extra]
seo_title = "Befehlsreferenz für fms und fmsd"
group = "reference"
+++

`fms` führt die Entscheidungslogik offline aus und prüft ihren Nachweis. `fmsd` ist der Edge-Dienst: Leitstand-Desk, Telemetrie, Markt und Offline-Befehle. Jeder Befehl hat `--help`.

## Entscheidungslogik und Nachweis {#decision-engine-and-evidence}

| Befehl | Ergebnis |
|---|---|
| `fms days` | Die zehn Referenztage auflisten. |
| `fms sim cold-snap --seed 1 --out run` | Einen Tag mit und ohne Steuerung durchspielen und Nachweis, Register, Telemetrie und Manifest für die Monatsprüfung speichern. `all` spielt alle Tage durch. |
| `fms floor --mode ems heat-pump:9 wallbox:11` | Die geschützte Mindestleistung eines Netzanschlusses berechnen (`--mode direct` für Direktsteuerung). |
| `fms verify LOG --expect-head HASH` | Die Hashkette prüfen und mit einem unabhängig festgehaltenen Kopf-Hash sicherstellen, dass nichts abgeschnitten wurde. |
| `fms prove LOG --record SEQ` | Einen Datensatz ohne das übrige Protokoll beweisen (Inklusionsbeweis nach RFC 9162, JSON); `--extends SIZE` beweist, dass das Protokoll seit seinen ersten SIZE Datensätzen nur gewachsen ist. `fms verify` gibt den Baumkopf `SIZE:ROOT` aus; `--anchor SIZE:ROOT` prüft, dass das Protokoll einen anderswo festgehaltenen fortsetzt. |
| `fms check-proof PROOF --head SIZE:ROOT` | Einen Beweis offline gegen einen anderswo erhaltenen Baumkopf prüfen (`--old SIZE:ROOT` für Wachstum); Exit-Code 1, wenn er scheitert. |
| `fms keygen --out KEY --origin O` | Einen Signaturschlüssel für Checkpoints erzeugen (nie überschrieben, Modus 0600) und daneben `KEY.vkey`: den ML-DSA-44-Prüfschlüssel zum Veröffentlichen. Gibt auch den Ed25519-Schlüssel für ältere Prüfprogramme aus. |
| `fms checkpoint LOG --origin O --key KEY --state DIR` | Den Baumkopf des Protokolls als C2SP-Checkpoint signieren; ein Protokoll, das kürzer ist als das zuletzt signierte oder von ihm abweicht, wird abgelehnt. `fms prove --checkpoint NOTE --log-key KEY.vkey` schreibt dann einen C2SP-Beweis, `fms check-proof PROOF --log-key KEY.vkey [--witnesses DATEI --quorum N]` prüft ihn. |
| `fms explain LOG CONNECTION` | Die aufgezeichneten Begrenzungen, Begründungen und Quittungen eines Netzanschlusses auflisten. |
| `fms publish review --manifest FILE --json` | Einen Berichtsmonat prüfen. Status und Blocker vor dem Export kontrollieren. |
| `fms publish export --manifest FILE --approval NAME --out NEW.csv` | Einen freigegebenen, abgeglichenen Feldmonat exportieren. |
| `fms publish document --manifest FILE --out NEW.md` | Jede Maßnahme des Monats dokumentieren (Ziff. 7.1) und die präventive Steuerung je Gebiet prüfen (Ziff. 10.5). `--json` für JSON. Exit-Code 1 bei Befunden. |
| `fms timing LOG` | Für jede Begrenzung die Zeit vom Netzergebnis bis zum ersten Senden und bis zur Antwort des MSB messen. Exit-Code 1, wenn ein erstes Senden länger als 300 s dauerte. |
| `fms timing LOG --page --measured-at WO` | Die Seite mit den Laufzeiten aus einem aufgezeichneten Lauf drucken, mit dem Ort der Messung und dem Kopf des Nachweisprotokolls, aus dem sie stammt. Verweigert für ein Protokoll, dessen Begrenzungen nur die Entwicklungsgegenstelle des Labors erreichten. |
| `fms rotation STATION.csv [--chargers DATEI] [--moved-at ZEIT]` | Eine Überlast auf nur einem Leiter beseitigen: wie viele Ladeeinrichtungen zu verlegen sind, mit dem Register welche oder welche zuerst zu messen sind, mit der Zeit des Tauschs, ob er geholfen hat. `--format markdown` für die Dokumentation der Maßnahmen, `sheet` für das Team. Exit-Code 1, solange etwas zu tun ist. [Phasentausch](@/docs/phase-rotation.de.md) |
| `fms sr-id ID` | Eine SR-ID prüfen oder zehn Zeichen um die Prüfziffer ergänzen. |
| `fms bench accuracy --seeds 3` | Die Schätzung des Netzzustands an einer AC-Lastflussrechnung und den FNN-Grenzen messen, dazu in Volt neben einer Feldstudie mit wenigen Messpunkten. Exit-Code 1, wenn eine FNN-Konfiguration die Grenze verfehlt. |
| `fms bench feeder --load F168.csv --meta META.csv --out DIR` | Begrenzungen auf einer gemessenen Abgangslast aus FeederBW mit und ohne Steuerung durchspielen. |
| `fms bench phases --export DIR` | Einen Tag auf dem Vierleitermodell durchspielen: Minuten, in denen eine Phase oder der Neutralleiter außerhalb der Grenzen liegt, die gemittelte Phase aber nicht, welche Messung sie erkannt hätte, und den geplanten Phasentausch, im Modell ausgeführt. Exit-Code 1, wenn danach eine Überlast auf nur einem Leiter bleibt. |
| `fms bench households FILE --source TEXT` | Gemessene Haushalte schätzen, die kein Profil kennt: Fehler in Volt gegen die gemittelte Phase, jede Phase und den Zähler des Kunden. |
| `fms bench faults` | Der schwächste Fehler am Ende jedes Abgangs: Schmilzt die Sicherung, und hielte FMS ihn für Last? Exit-Code 1, wenn ein solcher Fehler eine Begrenzung auslösen würde. |
| `fms bench envelope --export DIR` | Betriebshüllen für einen Aggregator, eine Zahl je Anschluss gegen die Grenzen des Strangs selbst, und ein Abend, bewertet nach Lieferung und Rebound. Exit-Code 1 bei einem unsicheren Punkt. |
| `fms bench forecast --load F.csv [--weather W.csv] [--open-model F.csv]` | Day-ahead-Prognosen der Abgangslast nachrechnen: die von fms gegen die Vergleichsmodelle von probcast und ein offenes Modell (Chronos-3), nach WIS, nach dem Fehler an der Tagesspitze und nach dem F1 der Spitzenalarme. Eine Wetterdatei, wie am Vortag prognostiziert, gilt für alle Lasten. Exit-Code 1, wenn ein offenes Modell angegeben ist und fms es nicht schlägt. |
| `fms bench baseline` | Die Referenztage ohne Steuerung, mit einem spannungsgeführten Regler und mit FMS durchspielen. Exit-Code 1, wenn die Vergleichsregelung einen Tag gewinnt. |

[Eingaben und Freigabe des Berichtsmonats](@/docs/evidence.de.md#review-a-reporting-month) · [Referenztage](@/docs/simulator.de.md) · [Benchmarks](@/docs/benchmark.de.md)

## Edge-Dienst {#edge-service}

| Befehl | Ergebnis |
|---|---|
| `fmsd serve --demo feeder-trends --port 0` | Einen lokalen Leitstand-Desk starten und seine Adresse ausgeben. `--bundle FILE` oder `--log FILE` öffnet Ihren eigenen Strang (erfordert `FMS_REVIEW_TOKEN`). |
| `fmsd example baseline --out NEW.json` | Ein mitgeliefertes Beispiel in eine neue Datei schreiben. `fmsd example --help` listet sie auf. |
| `fmsd import-cim --model FILE --bindings FILE` | Vorschau eines radialen Strangs aus CGMES 3.0. `--locations GL.xml` platziert die Betriebsmittel auf der Karte des Desks, `--out NEW.json` schreibt das Strangmodell. |
| `fmsd commission BUNDLE --on YYYY-MM-DD` | Den Bestand eines Strangs prüfen und die Mindestleistung jedes Ziels für ein Berliner Kalenderdatum zeigen. |
| `fmsd monitor --model FILE --map FILE --station ADDR --recording DIR` | IEC-104-Messwerte empfangen, entscheiden und aufzeichnen, solange der Monitor läuft; nach einem Neustart die Aufzeichnung fortsetzen. [Aufzeichnung](@/docs/telemetry.de.md#recording). `--tls-dir DIR` für IEC 62351-3, `--msb FILE`, um Begrenzungen an einen in Betrieb genommenen MSB zu senden. [An einen MSB senden](@/docs/telemetry.de.md#send-limits-to-a-commissioned-msb) |
| `fmsd monitor … --cluster FILE` | Ein Journal mit mindestens zwei weiteren Knoten teilen, sodass der Verlust eines Knotens nur Sekunden kostet. `--form-cluster` bildet die Gruppe, einmal, auf einem Knoten; `--recording` ist nicht nötig. [Ausfallsicherheit](@/docs/failover.de.md) |
| `fmsd replay-input BUNDLE --evidence NEW.jsonl` | Die Entscheidungen eines Exports oder eines Aufzeichnungsverzeichnisses reproduzieren und einen JSON-Bericht ausgeben. `--since ZEITPUNKT` beginnt eine Aufzeichnung dort. |
| `fmsd compare BASELINE CANDIDATE --json` | Die erste geänderte Entscheidung oder Beobachtung finden. Exit-Code 0 bedeutet gleich, 1 einen wesentlichen Unterschied, 2 ungültige oder nicht vergleichbare Eingaben. |
| `fmsd shadow LOG` | Ein Protokoll prüfen und seine Dispatch-Datensätze als JSON Lines ausgeben. |
| `fmsd reconcile-ingress LOG TRANSCRIPT --json` | Aufträge mit den Annahmen beim Empfänger abgleichen. Exit-Code 0 bedeutet abgeglichen, 1 eine Abweichung, 2 ungültige Eingaben. |
| `fmsd market --register FILE --parties FILE --tls-dir DIR --listen ADDR --inbox FILE` | Das Register an hinterlegte Zertifikate ausliefern und die signierten Angebote und Prognosen der Aggregatoren in den Posteingang übernehmen. [Marktdienst](@/docs/flexibility-market.de.md#run-the-market-service) |
| `fmsd flex request BUNDLE --forecast FILE --expiration TIME` | Eine Engpassprognose für den Folgetag bewerten und das `flex-request@1`-Ereignis ausgeben, oder nichts, wenn keine Anfrage nötig ist. |
| `fmsd flex order BUNDLE --forecast FILE --expiration TIME --inbox FILE` | Angebote aus dem Posteingang (oder `--offer FILE`, wiederholt) vom günstigsten an beauftragen, bis der Bedarf gedeckt ist; die `flex-order@1`-Ereignisse, die Unterdeckung und die übergangenen Angebote ausgeben. |
| `fmsd flex settle --order FILE --inbox FILE --actual FILE` | Einen Auftrag mit D-Prognose gegen die empfangenen `flex-prognosis@1`-Ereignisse (oder `--prognosis EVENT`, wiederholt) abrechnen und das `flex-settlement@1`-Ereignis ausgeben. `--d-prognosis FILE` ersetzt die Ereignisse im Labor. |
| `fmsd erasure EVENT --export FILE --evidence FILE` | Ein `erasure@1`-Ereignis beantworten. Exit-Code 0 mit der endgültigen Bestätigung, 3 mit einer `pending`-Antwort, solange ein Export den Netzanschluss noch enthält. [Löschanfrage beantworten](@/docs/operator.de.md#answer-an-erasure) |
| `fmsd probe [ADDR]` | Exit-Code 0, wenn der Ops-Listener unter ADDR (Standard `127.0.0.1:9464`) bereit ist: ein Healthcheck für Container. |

| Option oder Variable | Wirkung |
|---|---|
| `--actor ID` | Pflicht bei `flex` und `erasure`: wer den Befehl ausführt, festgehalten als `authid` jedes Ereignisses. Alternativ `FMS_ACTOR` setzen. |
| `--identity-header NAME` | Bei `serve` und `monitor`: den Header des authentifizierenden Proxys verlangen, der die Person nennt, sie im Desk anzeigen und jede API-Anfrage protokollieren. [Bedienperson benennen](@/docs/operator.de.md#name-the-operator) |
| `--ops-listen ADDR` | Bei `serve`, `monitor` und `market`: `/livez`, `/readyz` und `/metrics` für einen Orchestrator bereitstellen. [Probes und Metriken](@/docs/operator.de.md#probes-and-metrics) |
| `--bind-all` | Bei `serve --demo` mit festem `--port`: auf allen Schnittstellen eines Containers lauschen; der Desk antwortet weiterhin nur an `127.0.0.1:PORT`. |
| `FMS_REVIEW_TOKEN_FILE`, `FMS_WEBHOOK_SECRET_FILE` | Das Geheimnis aus einer eingebundenen Datei statt aus der Variablen lesen; beides zugleich wird abgelehnt. |

[Strangimport](@/docs/feeder-import.de.md) · [Inbetriebnahme und Wiedergabe](@/docs/feeder-replay.de.md) · [Live-Telemetrie](@/docs/telemetry.de.md) · [Flexibilitätsmarkt](@/docs/flexibility-market.de.md)

## Entwicklungslabor {#development-lab}

`fms-lab` stellt eine IEC-104-Unterstation, eine Control-Measures-Steuerung mit Empfänger, lokale TLS-Identitäten und eine OpenADR-Probe für eine Anschlussobergrenze bereit. `fms-lab --help` listet die Unterbefehle auf. [Anleitungen zum Protokolllabor](@/docs/protocol-lab.de.md)
