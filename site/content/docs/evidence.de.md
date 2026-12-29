+++
title = "Nachweis"
description = "Das hashverkettete Nachweisprotokoll prüfen, Begrenzungen eines Anschlusses erklären, Maßnahmen nach BK6-22-300 dokumentieren, einen Berichtsmonat prüfen."
weight = 16

[extra]
seo_title = "Nachweisprotokoll und Maßnahmendokumentation nach § 14a EnWG"
group = "operate"
+++

Jede Begrenzung, die FMS setzt, muss sich nachträglich begründen lassen: gegenüber dem Kunden,
gegenüber der Regulierungsbehörde und in der monatlichen Veröffentlichung. All das wird aus einem
einzigen, nur fortschreibbaren, hashverketteten Nachweisprotokoll abgeleitet.

## Das Protokoll {#the-log}

Jede Ausgabe der Engine ist ein Datensatz: Befehle (Entlastung, Verlängerung, Rückführung),
Freigaben, Alarme, zurückgewiesene Messwerte, Zustandswechsel, ignorierte Quittungen und
Zustellquittungen. Jeder Datensatz trägt seine laufende Nummer, seine Zeit, den SHA-256 des
vorigen Datensatzes und seinen eigenen Hash.

```console
$ fms verify evidence.jsonl
✓ 1274 records, chain intact
  head       70f414fc7db6b2ba6b657a5a382de951332880c649d629a268da3ecafcef7b9d
  tree head  1274:31b06253ffb9ef5c1dcaa6e884e7b978a351e743fd73d2d8a4362d3b25a79609
$ fms verify evidence.jsonl --expect-head 9f3a…
✗ the anchored head is not in this log — records were removed from its end, or it is another log
```

Die Prüfung meldet das erste gebrochene Glied. Eine Kette beweist ihren Anfang, nicht ihr Ende:
Um ein gekürztes oder ersetztes Protokoll zu erkennen, bewahren Sie seinen Kopf-Hash an anderer
Stelle auf und übergeben ihn an `--expect-head`.

Jede Begrenzung hält `decided_at` fest, den Zeitpunkt der ursprünglichen Entscheidung der Engine;
eine Wiederholung behält ihn bei. Eine Zustellquittung hält fest, wann die Prüfung vor dem Senden
lief; die Stufe `withheld` bedeutet, dass für diesen Auftrag keine HTTP-Anfrage gesendet wurde,
mit dem lokalen Grund.

Bei spannungsbedingten Reduzierungen nennt `reason.voltage_node` den zum Entscheidungszeitpunkt
gewählten Knoten. Schätzung und Schwelle sind in p.u. angegeben; Obergrenze und Mindestleistung
des Empfängers sind Wirkleistung in kW. Ein Protokoll, das ohne dieses Feld aufgezeichnet wurde,
muss mit seinem ursprünglichen Kopf aufbewahrt werden: Spielt man seine Eingaben mit einer
neueren Engine erneut ab, können angereicherte Datensätze und ein anderer Kopf entstehen.
[Spannungsbeispiel](@/docs/telemetry.de.md#locate-a-voltage-drop)

Lesen Sie `reason.needed` in der Einheit der Restriktion: kW bei thermischer Entlastung, die
nötige Änderung der Spannung in p.u. bei Spannungsentlastung. Bleibt ein Knoten trotz aller
zulässigen Reduzierungen unter seiner harten Spannungsuntergrenze, hält ein Alarm
`voltage-shortfall` die verbleibende Lücke als `missing_pu` fest.

Zu jeder Meldung über das Netz oder einen Messwert gibt es eine zweite, die sie beendet, etwa `feed-in` und
`feed-in-cleared`. So sagt das Protokoll auch, wie lange er dauerte. `voltage-band` trägt die
zugrunde liegende Schätzung, den Knoten und die Phase; die Meldung stammt aus dem Messwert der
Sammelschiene, und keine Begrenzung bezieht sich auf sie. `limit-not-kept` nennt den Anschluss, die
Begrenzung und den Messwert darüber, `limit-kept` beendet die Meldung.

## Einen Datensatz beweisen {#prove-one-record}

Fragt ein Kunde nach seiner Begrenzung oder die Regulierungsbehörde nach einer Maßnahme, braucht
es diesen einen Datensatz, nicht das Protokoll: Das Protokoll nennt jeden anderen Anschluss. Über
dieselben, unveränderten Zeilen führt FMS einen Merkle-Baum nach
[RFC 9162](https://www.rfc-editor.org/rfc/rfc9162#section-2.1), den Baum von Certificate
Transparency. `fms verify` gibt seinen **Baumkopf** `SIZE:ROOT` aus. Veröffentlichen oder
hinterlegen Sie ihn wie den Kopf-Hash.

```console
$ fms prove evidence.jsonl --record 1 > limit.json
$ fms check-proof limit.json --head 1274:31b06253…
✓ record 1 is in the log of 1274 records with root 31b06253…
  command 2026-01-15T17:00:00Z  connection=H405c  floor=10.5  limit=10.5  regime=netzorientiert  valid_until=2026-01-15T18:00:00Z
```

Der Beweis enthält die Zeile des Datensatzes und etwa log₂(n) Hashes, elf für dieses Protokoll.
Der Empfänger braucht keinen anderen Datensatz und außer `fms check-proof` keine FMS-Installation.
Geprüft wird gegen den Baumkopf, den er auf anderem Weg von Ihnen erhalten hat. Eine geänderte
Zeile, ein anderer Datensatz oder ein anderer Baumkopf scheitern mit Exit-Code 1.

Dass das Protokoll seit einem hinterlegten Baumkopf nur gewachsen ist, zeigen Sie ohne das
Protokoll herauszugeben:

```console
$ fms prove evidence.jsonl --extends 100 > grew.json
$ fms check-proof grew.json --old 100:ea88… --head 1274:31b06253…
✓ the log of 1274 records extends the anchored first 100: none of them changed
$ fms verify evidence.jsonl --anchor 100:ea88…
✓ extends the anchored tree head; 1174 records after it are not covered by the anchor
```

**Offenlegung.** Ein Beweis legt keinen anderen Datensatz offen, der bewiesene aber ganz. Das Feld
`reason.inputs` einer Begrenzung nennt die Zähler hinter der Entscheidung, darunter
Anschluss-IDs von Nachbarn. Geben Sie den Beweis einer Begrenzung weiter wie den Datensatz selbst.

### Den Baumkopf signieren {#sign-the-tree-head}

Einen bloßen Baumkopf hinterlegen Sie auf einem Weg Ihrer Wahl: datierter Brief, Ticket,
Einschreiben. Ein signierter Checkpoint trägt den Nachweis seiner Herkunft selbst. Er ist ein
[C2SP-Checkpoint](https://c2sp.org/tlog-checkpoint), das Format der Prüfsummendatenbank von Go
und von Sigstore, signiert über [factlog](https://crates.io/crates/factlog) mit ML-DSA-44, das auch
Quantencomputern standhält, und mit Ed25519:

```console
$ fms keygen --out evidence.key --origin fms.example-dso.de/evidence
✓ signing key   evidence.key  secret; keep it off the log's backups
✓ verifier key  evidence.key.vkey  ML-DSA-44; publish it
  For a verifier that cannot check ML-DSA-44 yet, the Ed25519 key of the same log:
  fms.example-dso.de/evidence+9ac752d9+AbVclUtc…
$ fms checkpoint evidence.jsonl --origin fms.example-dso.de/evidence --key evidence.key --state checkpoints/ > checkpoint.note
✓ signed 1274 records as fms.example-dso.de/evidence (new publisher state)
$ fms prove evidence.jsonl --record 1 --checkpoint checkpoint.note --log-key evidence.key.vkey > limit.proof
$ fms check-proof limit.proof --log-key evidence.key.vkey
✓ record 1 is in fms.example-dso.de/evidence's log of 1274 records, as signed
```

Veröffentlichen Sie den Prüfschlüssel einmal, auf Ihrer Website oder im
Kundenvertrag. Mehr braucht der Empfänger nicht. Der Beweis ist ein standardisierter
[C2SP-Detached-Proof](https://c2sp.org/tlog-proof), der den Checkpoint enthält.

- **Zurückrollen.** Das Zustandsverzeichnis merkt sich den letzten Checkpoint. Ein Protokoll, das
  kürzer ist oder in seinen ersten Datensätzen abweicht, wird nicht erneut signiert. Halten Sie
  Verzeichnis und Schlüssel aus den Sicherungen des Protokolls heraus, damit das Wiederherstellen
  eines alten Protokolls nicht auch die Erinnerung daran wiederherstellt.
- **Zeugen.** Unabhängige [Zeugen](https://c2sp.org/tlog-cosignature) zeichnen einen Checkpoint
  nur gegen, wenn er den zuletzt gesehenen fortsetzt; zwei verschiedene Protokolle unter einem
  Schlüssel fallen so auf. Mit `--witnesses DATEI` (je Zeile ein Prüfschlüssel, mit `--quorum N`)
  verlangt `check-proof` ihre Gegenzeichnung.

## Dokumentation für einen Anschluss {#documentation-for-one-connection}

```console
$ fms explain evidence.jsonl H101c
H101c — 5 reductions

  15.01. 18:00–21:05  ≤ 4.200 kW  floor 4.200 kW  relieve · netzorientiert  on T1 · 30 measurements  acknowledged 18:05:00
  15.01. 21:05–21:35  ≤ 7.600 kW  floor 4.200 kW  restore · netzorientiert  on T1 · 30 measurements  acknowledged 21:10:00
  …
```

Für jede Reduzierung zeigt es:

- wann sie begann und endete;
- die Begrenzung und die Mindestleistung, die sie einhielt;
- warum, und unter welchem Regime;
- die Messwerte dahinter;
- wann die Steuerbox sie quittiert hat. Im Simulator ist das die simulierte Steuerbox; im Feld
  muss der Netzbetreiber klären, was die Antwort des Partners belegt.

Zu anderen Anschlüssen erscheint nichts.

Endet eine Aufzeichnung genau im Moment einer Begrenzung, zeigt `fms explain` trotzdem den
ursprünglichen Befehl, Obergrenze, Mindestleistung und Ort der Restriktion, aber das Protokoll
belegt keine Dauer dafür. Zum Ausprobieren:

```sh
fmsd example voltage-drop --out west.json
fmsd replay-input west.json --evidence west.jsonl
fms explain west.jsonl ems-west
```

## Jede Maßnahme dokumentieren {#document-each-measure}

BK6-22-300 Anlage 1 Ziff. 7.1 verlangt vom Netzbetreiber, jede Maßnahme zu dokumentieren: was sie
ausgelöst hat, wen sie betraf und wie tief, und das zwei Jahre nach ihrem Ende aufzubewahren
(Ziff. 7.3). `fms publish document` schreibt diese Dokumentation für einen Berichtsmonat, aus
demselben Manifest, Nachweisprotokoll und Register wie die
[Prüfung](#review-a-reporting-month):

```sh
fms sim wallbox-evening --selection downstream --seed 1 --out day
fms publish document --manifest day/reporting-month.json --out day/measures.md
```

```text
### M001 · 14.10.2026 18:10 – 14.10.2026 22:55 · netzorientiert · Auslastung von L4-01

Anlass: Schätzwert 177,8 kW (σ 1,8) gegen Grenze 171,0 kW; benötigte Entlastung 15,4 kW.
Regelwerk bk6-22-300/netzorientiert/2026-12; 9 Messwerte; Nachweis #1.

| Steuerbare Ressource | SR-ID | tiefste Grenze | Mindestleistung | installiert | Intensität | von | bis | Dauer | Ausgang |
| H401a | – | 7,6 kW | 7,6 kW | 19,0 kW | 60,2 % | 14.10.2026 18:10 | 14.10.2026 22:55 | 4,75 h | bestätigt |
…
```

- **Eine Maßnahme** ist die Episode einer Restriktion: Alle Begrenzungen auf demselben
  Betriebsmittel, demselben Knoten oder derselben Anweisung des Operators unter einem Regime,
  deren Intervalle sich überschneiden, bilden eine Maßnahme. Ihr Anlass ist der Grund der ersten
  Begrenzung, mit der laufenden Nummer im Nachweisprotokoll, um ihn wieder aufzurufen.
- **Betroffene** sind die gesteuerten Ressourcen mit SR-ID, tiefster Grenze, Mindestleistung,
  installierter Leistung, Intensität (dem zurückgehaltenen Anteil der installierten Leistung
  oberhalb der Mindestleistung), Stunden und Ausgang.
- **Ausgang.** Es zählt die Anweisung, denn Ziff. 8.4 fragt nach der „zur Kürzung angewiesenen“
  Leistung:

  | Ausgang | Bedeutung | Stunden und Intensität |
  |---|---|---|
  | bestätigt | vom Empfänger angenommen | zählt |
  | ohne Antwort | gesendet, noch keine Rückmeldung | zählt |
  | ungeklärt | der Empfänger kann gehandelt haben | zählt |
  | abgelehnt | abgelehnt; die frühere Begrenzung galt weiter | aufgeführt, zählt nicht |

  Ein Auftrag, der schon vor dem Versand zurückgehalten wurde, hat niemanden angewiesen und erscheint
  nicht.
- **Aufbewahrung**: Jede Maßnahme nennt den letzten Tag, bis zu dem sie aufzubewahren ist: das
  Berliner Datum ihres Endes, zwei Jahre später. Die Löschung verwendet dasselbe Datum.
- **Präventive** Begrenzungen werden je Netzbereich gegen Ziff. 10.5 geprüft: innerhalb von
  24 Monaten nach dem ersten präventiven Einsatz im Netzbereich, nicht nach dem 31.12.2028,
  höchstens zwei Stunden am Tag. Ein Verstoß oder ein Betroffener, der im Register fehlt, ist ein
  Befund, und der Befehl endet mit Exit-Code 1.

Das Dokument ist deutsches Markdown, bei gleichen Eingaben byteidentisch; `--json` liefert
denselben Inhalt maschinenlesbar. `--out` überschreibt nie eine bestehende Datei. Das Dokument
nennt Anschlüsse: Bewahren Sie es auf wie das Nachweisprotokoll.

## Einen Berichtsmonat prüfen {#review-a-reporting-month}

```sh
fms sim wallbox-evening --selection downstream --seed 1 --out day
fms publish review --manifest day/reporting-month.json
fms publish review --manifest day/reporting-month.json --json
```

Die Prüfung listet die acht BDEW-Felder mit ihren Quellen, was den Export noch blockiert, und
einen SHA-256 der Prüfung. Die CLI liest Nachweisprotokolle bis 1 GiB sowie Manifest und Register
bis je 16 MiB. Im privaten JSON führt `sources.contributing_commands` Reduzierungen auf die
ursprünglichen Aufträge und deren Ausführungsstatus zurück.

Das Beispiel hat in der Spitze 91 registrierte Einheiten und 43 gleichzeitig reduzierte; die
Prüfung zählt außerdem die Einheiten, die zu irgendeinem Zeitpunkt gesteuert wurden. Die Anzahl
der SteuVE ist der höchste registrierte Bestand, wie es die BDEW-Anwendungshilfe vom Mai 2025
verlangt. Die Dauer zählt sich überschneidende Einschränkungen je Netzbereich einmal. Die
Intensität gewichtet den zurückgehaltenen Anteil der registrierten kW des Netzbereichs mit dem
verstrichenen Intervall. Beide werden nach der Aggregation auf zwei Nachkommastellen gerundet.
[BDEW-Format §§2.4–2.6](https://www.bdew.de/media/original_images/2025/02/03/3000-bdew_14a-format_veroffentlichungspflichten.pdf) ·
[BDEW-Anwendungshilfe §§2.4–2.6](https://www.bdew.de/media/documents/1000_Anwendungshilfe_Ver%C3%B6ffentlichungspflicht_14a.pdf)

### Die privaten Eingaben vorbereiten {#prepare-the-private-inputs}

Verwenden Sie die erzeugten Dateien `reporting-month.json` und `register.json` als Vorlage. Jedes
Manifest umfasst einen Netzbetreiber, einen Netzbereich und einen Kalendermonat in
Europe/Berlin. Bewahren Sie diese Eingaben und die private Prüfung im Arbeitsbereich des
Netzbetreibers auf.

| Feld im Manifest Version 1 | Bedeutung |
|---|---|
| `schema_version`, `dso`, `area`, `month` | `1`, die Kennung des Netzbetreibers, die zugewiesene NeBe-ID und `YYYY-MM`. Der Export prüft Typ und Prüfziffer der NeBe-ID. |
| `origin` | `synthetic`, `shadow` oder `field`. Nur ein Feldmonat kann exportiert werden. |
| `evidence`, `expected_head`, `register` | Pfade relativ zum Arbeitsbereich und der erwartete Kopf der Kette. Bewahren Sie den Kopf ab der Übernahme unabhängig auf. |
| `register_complete`, `coverage` | Die Erklärung des Netzbetreibers, dass das Register vollständig ist, und die Nachweisintervalle mit `from` und `until`. Decken Sie den ganzen lokalen Monat ab, ruhige Zeiten eingeschlossen. |
| `plan` | Maßnahme und Abschluss für den Netzbereich, z. B. `{"measure":"netzausbau","completion":"H2 2027"}` oder `{"measure":"keine-massnahme","completion":null}`. Ein fehlender Plan blockiert den Export. |
| `count_policy`, `execution_profile` | `bdew-2025-05-registered-peak` für den Bestand. Nennen Sie für Felddaten das freigegebene Ausführungsprofil (nicht `issued-preview`). |
| `executions` | Für jeden ursprünglichen Auftrag, der den Monat berührt: seine laufende Nummer im Nachweisprotokoll, eine eindeutige private Referenz und sein Status nach dem Profil. |

Das Register enthält je Gültigkeitsintervall eine regulatorische Einheit mit `unit`, `target`,
`area`, fünfstelliger `postcode`, `installed_kw`, `from` und `until`. Halten Sie die Kennungen über
Registeränderungen hinweg stabil. Der Beginn ist eingeschlossen, das Ende ausgeschlossen.
Speichern Sie Postleitzahlen als Zeichenketten, damit führende Nullen erhalten bleiben. Verknüpfen
Sie jedes in Betrieb genommene Steuerziel mit seinen datierten Einheiten.

Ein Ausführungseintrag hat eine dieser Formen. Der ausgeführte Zeitraum muss im Intervall des
ursprünglichen Auftrags liegen; Wiederholungen behalten ihren ursprünglichen Auftrag. Ein Auftrag
ohne Eintrag blockiert den Export.

```json
[
  {"command_seq":12,"reference":"receipt-A","outcome":{"status":"executed","from":"2026-04-01T08:00:00+02:00","until":"2026-04-01T09:00:00+02:00"}},
  {"command_seq":15,"reference":"receipt-B","outcome":{"status":"not-executed"}}
]
```

### Einen abgestimmten Feldmonat exportieren {#export-a-reconciled-field-month}

Der Berichtsverantwortliche prüft die Werte gegen eine unabhängige Referenz für den Monat und
hält das Ergebnis fest. Setzen Sie `FMS_REPORT_APPROVAL_DIR` in der Umgebung der Installation,
außerhalb des Verzeichnisbaums der Eingaben, nur für den Berichtsverantwortlichen beschreibbar und
für den Exporteur lesbar; die CLI weist ein Verzeichnis oder eine Datei zurück, die für Gruppe
oder alle beschreibbar ist. Wer freigeben darf, legen Benutzerkonto und Verzeichnisrechte fest;
die CLI prüft den Datensatz und seinen Hash. Partnerquittungen und das Arbeitsblatt brauchen eine
eigene Prüfung.

Legen Sie einen Prüfdatensatz unter einem einfachen Dateinamen in diesem Verzeichnis ab, mit
`review_sha256` aus der Prüfung genau dieser Eingaben:

```json
{"reviewer":"DSO reporting owner","reference_month_check":"internal worksheet reference","review_sha256":"<64-hex review digest>"}
```

```sh
fms publish export --manifest reporting-month.json --approval april.json --out april.csv
```

Bei Erfolg entsteht eine neue lokale Datei, und ihr SHA-256 wird ausgegeben. Sie enthält die acht
aggregierten Felder in BDEW-Reihenfolge, mit Dezimalkomma und in Anführungszeichen gesetzten
Werten mit mehreren Postleitzahlen; ein vollständiger ruhiger Monat ergibt nur die Kopfzeile.
Jede Änderung an Nachweisprotokoll, Register oder Manifest erfordert eine neue Prüfung. Der
Berichtsverantwortliche reicht das freigegebene Aggregat über den Portalprozess des
Netzbetreibers ein.
