+++
title = "Live-Telemetrie aus dem Strang"
description = "IEC-104-Stationen über IEC 62351-3 lesen, Vorschläge im Schattenbetrieb verfolgen und Begrenzungen binnen fünf Minuten per Control Measures an den MSB senden."
weight = 13

[extra]
seo_title = "IEC-104-Telemetrie und § 14a-Begrenzungen an den MSB"
group = "operate"
+++

`fmsd monitor` liest eine Station nach IEC 60870-5-104, führt die Entscheidungslogik in jedem Takt aus und zeichnet jede Eingabe und jede Entscheidung für die Wiedergabe auf. Ohne `--msb` schlägt der Monitor nur vor; mit `--msb` gehen Begrenzungen an den Messstellenbetreiber (MSB).

## Woher die Daten kommen {#where-the-data-comes-from}

Der Netzbetreiber (VNB) liefert das Stations- und Strangregister, die Topologie, die Bemessungswerte der Betriebsmittel und die in Betrieb genommenen Steuerungszuordnungen. Laden Sie den Strang als Modell der Version 2 mit leeren oder fehlenden `rows`. Eine zweite Datei ordnet die gemeinsame Adresse (Common Address) und die Informationsobjektadresse (IOA) der Fernwirkstation einem Betriebsmittel, einem Anschluss oder einer Phase der Sammelschiene in dieser Strangrevision zu. Die Messwerte kommen über IEC 104. Ein Energiemanagementsystem im Haushalt kann Begrenzungen über einen gesondert in Betrieb genommenen Zustellweg erhalten; Topologie liefert es nicht.

## Eine Überlastung im Labor verfolgen {#follow-an-overload-in-the-lab}

Bauen Sie beide Programme und starten Sie die Entwicklungsunterstation in einem Terminal. Sie wartet auf die Steuerung, meldet 8 kW, erhöht die Last auf 25 kW und trennt die Verbindung. `--sample-age-secs 295` datiert die Messwerte zurück, damit die Fünf-Minuten-Grenze für die Aktualität innerhalb der Übung erreicht wird.

```sh
cargo build --locked --release -p fmsd -p fms-lab
target/release/fms-lab iec104-station --port 24040 --sample-age-secs 295
```

Legen Sie in einem zweiten Terminal im Wurzelverzeichnis des Workspace ein neues Aufzeichnungsverzeichnis an und starten Sie den Monitor. Geben Sie auf Nachfrage ein privates Passwort für den Desk ein.

```sh
run="$(mktemp -d)"
target/release/fmsd example telemetry-model --out "$run/model.json"
target/release/fmsd example telemetry-map --out "$run/points.json"
printf 'Local desk password: '
read -rs FMS_REVIEW_TOKEN
echo
export FMS_REVIEW_TOKEN
target/release/fmsd monitor --model "$run/model.json" --map "$run/points.json" \
  --station 127.0.0.1:24040 --recording "$run/recording" \
  --port 0 --tick-seconds 1 --ticks 12
```

Öffnen Sie die ausgegebene **Telemetry**-URL im Leitstand-Desk und melden Sie sich als `operator` mit diesem Passwort an. Transformator **T1** und Anschluss **H1** sehen dieselbe Last an verschiedenen Punkten. Nach der Trennung bleiben die letzten gültigen Messwerte aktuell, bis sie fünf Minuten alt sind; die Entscheidungsuhr läuft weiter. Ein Neustart der Station auf demselben Port liefert frische Werte.

![T1 und H1 zeigen unmittelbar nach der Trennung der Station noch aktuelle Messwerte von 25 kW.](../../../images/live-telemetry.png)

## Aktuelle Messwerte prüfen {#inspect-recent-measurements}

Der **Messverlauf** über den Messpunktkarten behält die Werte von 8 kW und 25 kW, auch wenn Sie den Desk erst nach dem Anstieg öffnen. **Verlauf ansehen** auf einer Messpunktkarte zeigt deren Kanal und Quellzeiten. **Aktualisierung anhalten** hält die Ansicht an, während der Monitor weiter aufzeichnet; jeder Zustand auf dem Bildschirm sagt dann, dass er beim Anhalten galt. Verliert der Desk seine Daten, sind die aktuellen Werte bis zur Rückkehr ausgeblendet, und was Sie geöffnet hatten, bleibt offen. Öffnen Sie die Aufzeichnung erneut, um dieselben Zeilen offline zu prüfen. [Einen vorzeichenbehafteten Leistungsverlauf lesen](@/docs/operator.de.md#inspect-a-measurement-trend)

## Offene Meldungen beobachten {#watch-the-open-alarms}

**Offene Meldungen** zeigt, was der Entscheidungskern meldet und nicht zurückgenommen hat: einen nicht ermittelbaren Netzzustand, einen Engpass, den die Mindestleistungen übrig lassen, Einspeisung über dem Bemessungswert, eine Station, deren Werte allem anderen widersprechen, oder eine Spannung außerhalb von 230 V ± 10 %. Jede Zeile nennt den Gegenstand, seit wann und den Nachweisdatensatz. Eine Meldung bittet um einen Blick; sie begrenzt niemanden. Mit `--ops-listen` überträgt `fms_open_alarms` die Anzahl an Prometheus.

## Eine vorgeschlagene Begrenzung erklären {#explain-a-proposed-limit}

Klappen Sie unter **Vorgeschlagene Begrenzungen** ein Ziel auf.

| Frage im Betrieb | Wo nachsehen |
|---|---|
| Warum schlägt FMS eine Begrenzung vor? | Vergleichen Sie die Schätzung der Entscheidung mit ihrer Auslöseschwelle. Hier hat der Transformator einen Bemessungswert von 18 kW und eine 90-%-Schwelle bei 16,2 kW; T1 und H1 melden beide 25 kW. Thermische Schätzungen sind in kW angegeben, Spannungsschätzungen in p.u. |
| Was würde das Ziel erhalten? | Die vorgeschlagene Obergrenze, die geschützte Mindestleistung, den Grund und das Ablaufdatum. Ohne `--msb` sind das Vorschläge im Schattenbetrieb; die Reaktion der Anlage bestätigt erst ein Zustellungsdatensatz. |
| Welche Beobachtungen haben sie gestützt? | Quelle, Ziel, gemessene kW, Messzeitpunkt und Eingangszeit beim Empfänger. Diese Werte bleiben an die Entscheidung gebunden, auch wenn die Messpunktkarten veralten oder neue Werte erhalten. |

Der Desk behält die letzten 20 Vorschläge. Jeder zeigt bis zu 12 referenzierte Beobachtungen, das begrenzende thermische Betriebsmittel und den adressierten Anschluss zuerst. Ist eine Beobachtung nicht mehr verfügbar, bleiben ihre Kennung und Quellzeit sichtbar; der Nachweisdatensatz enthält die vollständige Liste.

![Datensatz 6 schlägt 9,326 kW für ems-1 bei 7,56 kW Mindestleistung vor. Die geschätzte Transformatorlast liegt bei fast 25 kW gegenüber der Schwelle von 16,2 kW. Beide ursprünglichen Zählerwerte betragen 25 kW.](../../../images/proposal-evidence.png)

## Einen Spannungsabfall lokalisieren {#locate-a-voltage-drop}

Öffnen Sie mit gesetztem `FMS_REVIEW_TOKEN` wie oben das Beispiel mit zwei Ästen.

```sh
run="$(mktemp -d)"
target/release/fmsd example voltage-drop --out "$run/west.json"
target/release/fmsd serve --bundle "$run/west.json" --port 0
```

Öffnen Sie unter **Vorfälle** die Begrenzung für **ems-west**. **H1** hat 25 kW Wirkleistung gemeldet. FMS schätzt **0,9033 p.u. an west-end**, unter der Auslöseschwelle von **0,91 p.u.**, und schlägt **18,66 kW** für ems-west mit einer geschützten Mindestleistung von **4,2 kW** vor. Öffnen Sie den Knoten in der Strangtopologie, um seinen Versorgungsweg über **L-west** zu sehen; der zweite Ast endet an **east-end**. Eine unabhängige AC-Lastflussrechnung mit denselben Eingaben ergibt 0,9031 p.u. an west-end und 1,0000 p.u. an east-end. [pandapower: Ergebnisse je Knoten](https://pandapower.readthedocs.io/en/stable/elements/bus.html#result-parameters)

![Befehlsnachweis für ems-west. Der Spannungsknoten verweist auf west-end im selben Strang. Die Ansicht trennt geschätzte Spannung und Schwelle von vorgeschlagener Begrenzung und geschützter Mindestleistung.](../../../images/voltage-location.png)

Um die Entscheidung aus Live-Eingaben über IEC 104 nachzuvollziehen, starten Sie die Laborstation erneut. Führen Sie in einem weiteren Terminal mit demselben `FMS_REVIEW_TOKEN` den Monitor aus; `jq` entfernt die aufgezeichneten Eingaben, sodass die Station sie liefert.

```sh
run="$(mktemp -d)"
target/release/fmsd example voltage-drop --out "$run/example.json"
jq 'del(.rows)' "$run/example.json" > "$run/model.json"
target/release/fmsd example voltage-map --out "$run/points.json"
target/release/fmsd monitor --model "$run/model.json" --map "$run/points.json" \
  --station 127.0.0.1:24040 --recording "$run/recording" --port 0 --tick-seconds 1 --ticks 12
```

Klappen Sie den Live-Vorschlag auf, notieren Sie Knoten und Datensatznummer und prüfen Sie dann die Aufzeichnung wie unten beschrieben. Spannungsnachweise ohne aufgezeichneten Knoten werden als nicht aufgezeichnet markiert.

## Die Übergabe prüfen {#verify-the-handoff}

Öffnen Sie nach **Aufzeichnung abgeschlossen** den **Nachweiskopf** und wählen Sie **Nachweiskopf kopieren**. Bewahren Sie ihn zusammen mit der Datensatznummer des Vorschlags auf; der Kopf eines früheren Zwischenstands weicht vom abgeschlossenen ab. Drücken Sie Strg-C, führen Sie dann im selben Terminal Folgendes aus und fügen Sie den Kopf ein.

```sh
printf 'Completed evidence head: '
read -r expected_head
target/release/fmsd replay-input "$run/recording" --expect-head "$expected_head" \
  --evidence "$run/evidence.jsonl" > "$run/report.json"
```

Ein übereinstimmender Kopf erzeugt den Laufbericht und eine neue Nachweisdatei. Bei Abweichung bricht der Befehl mit einem Fehler ab, bevor er eines von beiden schreibt. Um eine einzelne Entscheidung zu prüfen, lesen Sie ihren Datensatz aus der geprüften Datei.

```sh
printf 'Proposal record number: '
read -r seq
jq -c --argjson seq "$seq" 'select(.seq == $seq) | .event' "$run/evidence.jsonl"
```

Der Befehl hält Ziel, Mindestleistung und Ablauf fest; seine Eingabereferenzen stehen unter `reason.inputs`. Die Zeilen der Aufzeichnung geben die lokale Zeit an, zu der die Entscheidungslogik jede Eingabe übernommen hat; der Live-Desk zeigt zusätzlich, wann der Empfänger sie von der Leitung gelesen hat. `target/release/fmsd serve --bundle "$run/recording" --port 0` öffnet Netzmodell und Abdeckung im Wiedergabe-Desk. Um auch die exakten Eingabebytes zu prüfen, übergeben Sie einen unabhängig festgehaltenen SHA-256 mit `--expect-sha256`.

## Eine Quelle in Betrieb nehmen {#commission-a-source}

Die Beispiele verwenden die gemeinsame Adresse 1, IOA 100 für T1 und IOA 101 für H1. Jede Zuordnung einer Leistung legt W, kW oder MW sowie die Vorzeichenkonvention für Bezug oder Einspeisung fest. Eine Station, die ihre Niederspannungs-Sammelschiene misst, ergänzt bis zu drei Spannungspunkte, Leiter gegen Neutralleiter in Volt und ohne Vorzeichenkonvention. Liegen alle drei vor, gehen spannungsbedingte Begrenzungen von der [gemessenen Sammelschiene](@/docs/grid-state.de.md#voltage-band) aus:

```json
{"ca": 1, "ioa": 110, "target": {"busbar": "L1"}, "unit": "V"}
```

Vor dem Verbindungsaufbau prüft der Monitor eindeutige Adressen, eindeutige Ziele und die exakte Strang- und Topologierevision. Ein Monitor beobachtet eine Station. Eine Zuordnungsdatei enthält 1 bis 512 Messpunkte, jeder auf einem eigenen in Betrieb genommenen Ziel. Ein Strangmodell umfasst einen Transformator, bis zu 256 Leitungsabschnitte und bis zu 128 Anschlüsse.

Senden Sie Werte als Gleitkommazahl mit Zeitmarke (M_ME_TF_1), periodisch oder spontan, mit gültiger Qualität. CP56Time2a wird als UTC gelesen, sofern die Zuordnungsdatei kein `"time_zone"` setzt: `"cet-cest"` liest MEZ, bzw. MESZ bei gesetztem Sommerzeitbit (SU); ein fester Versatz wie `"+01:00"` gilt ganzjährig. Eine Zeitmarke, deren SU-Bit die Stationsuhr zu diesem Zeitpunkt nicht hätte schreiben können, wird als `invalid-time` zurückgewiesen: SU bei UTC oder festem Versatz, fehlendes SU im Sommer oder eine Ortszeit, die bei der Umstellung im Frühjahr übersprungen wird. `fms-lab iec104-station --tz cet-cest` probt eine Station mit Ortszeit.

Der Desk zeigt den Messzeitpunkt der Quelle und die Zeit, zu der der Empfänger den Messpunkt gelesen hat; die Aufzeichnung ordnet Eingaben nach lokaler Übernahmezeit. Eine neue unbrauchbare Beobachtung zieht den vorherigen Wert des Messpunkts zurück, ältere oder wiederholte Werte frischen ihn nicht auf. Nach einem Verbindungsverlust verbindet sich der Monitor nach 1 s neu, verdoppelt bis 60 s, mit zufälliger Hälfte jeder Wartezeit, damit die Stationen eines Gebiets nicht alle in derselben Sekunde zurückkehren. Er sendet nie eine Generalabfrage: Eine Antwort ohne Zeitmarke würde einen gültigen Wert zurückziehen. Für den Feldeinsatz braucht es die in Betrieb genommene Fernwirkstation, die Datenpunktliste und die Uhrzeitkonvention des Netzbetreibers. [Implementierung des Protokolls IEC 60870](https://github.com/hupe1980/iec60870)

## Über IEC 62351-3 verbinden {#connect-over-iec-62351-3}

Um eine Station über das Netz zu lesen, geben Sie dem Monitor seine IEC-62351-3-Identität: ein Verzeichnis mit den Vertrauensankern (`ca.pem`), der Zertifikatskette des Masters (`cert.pem`) und seinem Schlüssel (`key.pem`). Das Zertifikat der Station muss zu den Ankern verketten und `--tls-server-name` tragen (Standard: die IP-Adresse der Station). Beide Seiten authentisieren sich, ausschließlich mit TLS 1.2 oder 1.3 und AEAD-Verfahren, auf dem registrierten Port 19998. Über TLS 1.3 bietet der Monitor zuerst das Post-Quanten-Hybridverfahren X25519MLKEM768 an und fällt auf X25519 zurück.

```sh
target/release/fms-lab iec104-identities --out ids
target/release/fms-lab iec104-station --port 19998 --tls-dir ids/station &
target/release/fmsd monitor --model feeder.json --map map.json --station 127.0.0.1:19998 \
  --tls-dir ids/master --tls-server-name station.localhost --recording recording --port 0
```

![Desk der Station North über IEC 62351-3. Unter Station connected · Recording nennt die Sitzung TLSv1_3, TLS13_AES_256_GCM_SHA384, den Post-Quanten-Schlüsselaustausch X25519MLKEM768 und CN=station; T1 und H1 zeigen aktuelle Werte von 8 kW.](../../../images/live-telemetry-tls.png)

Der Status im Desk nennt die Sitzung, etwa `IEC 62351-3 · TLSv1_3 · TLS13_AES_256_GCM_SHA384 · X25519MLKEM768 · CN=station`, oder den Grund, aus dem der letzte Verbindungsaufbau vor dem ersten IEC-104-Telegramm abgelehnt wurde. Unverschlüsseltes IEC 104 ist nur zu einer numerischen Loopback-Adresse zulässig, etwa dem lokalen Ende einer geschützten Weiterleitung. Der Monitor empfängt nur: Seine Sitzung kann keinen Befehl senden. [Abweichungen vom Profil](https://docs.rs/iec60870/0.7.0/iec60870/tls/index.html)

## Begrenzungen an einen in Betrieb genommenen MSB senden {#send-limits-to-a-commissioned-msb}

Mit `--msb FILE` sendet der Monitor jede Begrenzung und Freigabe über die BDEW-API Control Measures an den Messstellenbetreiber und hält jeden Schritt als Beleg im Nachweisprotokoll fest:

```json
{
  "destination": "https://msb.example.de/api",
  "identity": {"cert": "emt/cert.pem", "key": "emt/key.pem"},
  "trust": ["sm-pki/root.pem"],
  "signing": {"cert": "emt/signing.pem", "key": "emt/signing.key"},
  "callback": {
    "listen": "0.0.0.0:8443",
    "origin": "https://fms.example.de",
    "identity": {"cert": "emt/cert.pem", "key": "emt/key.pem"},
    "trust": ["sm-pki/root.pem"]
  }
}
```

- **Transport.** Nur HTTPS, gegenseitiges TLS mit `identity`, das Zertifikat des MSB zu `trust` verkettet, keine Umleitung, kein Proxy, 10 s je Anfrage. Eine Vertrauensdatei darf Wurzel und Sub-CAs enthalten; eine Datei ohne Zertifikat verhindert den Start. Private Schlüssel dürfen nur für ihren Eigentümer lesbar sein (`chmod 600`), sonst startet der Monitor nicht.
- **Signatur.** Jede Anfrage trägt eine Inhaltssignatur nach TR-03116-3 (`X-BDEW-SIGNATURE`, ECDSA brainpoolP256r1) über die URL und ihre Header. Das Signaturzertifikat ist ein SM-PKI-Zertifikat für Inhaltssignaturen (Schlüsselverwendung digitalSignature, keine erweiterte Schlüsselverwendung). Eine Wiederholung trägt eine neue `transactionId` und nennt die erste als `initialTransactionId`, den Idempotenzschlüssel des Auftrags.
- **Fünf Minuten.** Eine Begrenzung geht binnen fünf Minuten nach dem Netzergebnis, auf das sie antwortet, hinaus (Anlage 1 Ziff. 4.2) oder gar nicht; danach wird sie als *withheld* (zurückgehalten) festgehalten. Eine Freigabe wird bis fünf Minuten nach ihrer Entscheidung gesendet. So lange wiederholt der Monitor einen gescheiterten Versuch, zuerst nach einer halben Sekunde, dann nach bis zu 32 s. Ein Auftrag, den bis dahin niemand angenommen hat, ist *unresolved* (ungeklärt), und die Entscheidungslogik erfährt nicht, dass er angekommen ist. Ein neuerer Auftrag für dasselbe Ziel ersetzt einen, der noch wiederholt wird.
- **Antworten.** Die Rückrufe des MSB kommen auf `callback.listen` an. Jeder braucht ein Client-Zertifikat und eine Inhaltssignatur über `callback.origin` samt Pfad, beide zu `callback.trust` verkettet; eine unsignierte Antwort erhält 401, eine mit Nachrichtenrumpf 413. Eine Antwort verweist auf die erste Transaktion des Auftrags. Eine positive Antwort schließt den Vorfall ab; `unable` und `overload` sind Ablehnungen; die Entscheidungslogik fragt dieses Ziel erst fünf Minuten nach der abgelehnten Entscheidung wieder. `communicationFailure` heißt, dass der MSB die Steuerbox nicht erreicht: Die Begrenzung kann trotzdem gelten, also ist der Auftrag *unresolved*, und eine spätere Antwort klärt ihn noch.

Der Status im Desk nennt das Ziel und zählt gesendete, angenommene, bestätigte, abgelehnte, zurückgehaltene und ungeklärte Aufträge; ohne `--msb` lautet er *Shadow only · nothing is sent*. Jeder Vorfall listet seine Belege mit der Zeit vom Netzergebnis bis zur ersten Ausgabe und von der ersten Ausgabe bis zur Antwort. `fms timing evidence.jsonl` liest dieselben Zeiten aus dem Protokoll und endet mit Status 1, wenn eine erste Ausgabe länger als 300 s gedauert hat. Mit `--ops-listen` übertragen die Metriken `fms_dispatch_issue_seconds`, `fms_dispatch_answer_seconds`, `fms_dispatch_unresolved_total` und `fms_dispatch_release_failed_total` sie an Prometheus. Beobachten Sie die letzte: Eine gescheiterte Freigabe lässt einen Kunden begrenzt, bis der Auftrag endet.

Gegen den Labor-MSB proben:

```sh
read -rs FMS_REVIEW_TOKEN && export FMS_REVIEW_TOKEN    # das Passwort für den Desk
target/release/fmsd example telemetry-model --out feeder.json
target/release/fmsd example telemetry-map --out map.json
target/release/fms-lab msb-identities --out msb-ids
target/release/fms-lab msb-peer --tls-dir msb-ids/msb &
target/release/fms-lab iec104-station --port 24041 --hold-secs 600 &
target/release/fmsd monitor --model feeder.json --map map.json --station 127.0.0.1:24041 \
  --recording recording --msb msb-ids/controller/msb.json --port 0
```

Die Station erhöht ihre Last, FMS begrenzt das EMS-Ziel **ems-1**, und der Status im Desk zählt einen gesendeten, angenommenen und bestätigten Auftrag. Das zweite Ziel des Strangs, **bay-1**, hat eine direkte Steuerbox; der Monitor meldet, dass seine Begrenzung nicht als zusammengefasster EMS-Auftrag hinausgehen kann.

Damit auch beim Ausfall einer Maschine entschieden und gesendet wird, betreiben Sie drei Knoten: [Ausfallsicherheit](@/docs/failover.de.md).

Ein Ziel im Feld ist eine Inbetriebnahmeentscheidung, die Menschen treffen: die Adresse des MSB, seine SM-PKI-Wurzeln und das Zertifikat, mit dem er antwortet.

## Zugang zum Desk {#access-the-desk}

Der Desk und `GET /api/v1/telemetry` verlangen dieselbe private Zugangsberechtigung; Clients verwenden sie als Bearer-Token. Die Schnittstellenbeschreibung liegt unter `/openapi.json`.

## Jahrelang aufzeichnen {#recording}

`--recording DIR` beginnt eine Aufzeichnung oder setzt die in `DIR` fort. Ein Monitor, der angehalten oder aktualisiert wurde oder den Strom verlor, macht weiter, wo er stand: Geltende Begrenzungen behalten ihr Ende, offene Aufträge werden unter ihrer ersten Transaktion wiederholt, das präventive Budget läuft weiter, und es bleibt ein Nachweisprotokoll.

| Datei | Inhalt |
|---|---|
| `000001.jsonl` | das Strangmodell, dann je Zeile eine Eingabe |
| `000002.jsonl` … | das Modell und der Zustand, in dem die Datei davor endete, dann die folgenden Eingaben. Eine neue Datei beginnt nach 10.000 Zeilen oder 8 MiB und bei jedem regulären Anhalten |
| `evidence.jsonl` | alle Nachweisdatensätze als eine Hash-Kette ab Datensatz 1. `fms verify`, `fms checkpoint` und `fms prove` lesen sie, während der Monitor läuft |

- **Was sicher auf der Platte liegt.** Eine Zeile ist geschrieben, bevor etwas das Haus verlässt, das sie ausgelöst hat. Nach einem Stromausfall fehlen höchstens die Eingaben seit dem letzten Takt.
- **Prüfen.** `fmsd replay-input DIR` leitet das ganze Nachweisprotokoll neu ab und vergleicht es mit `evidence.jsonl`. Es prüft auch, dass jede Datei mit dem Zustand beginnt, in dem die davor endet. `--since 2027-03-01T00:00:00Z` beginnt bei der Datei, die diesen Zeitpunkt enthält; `fmsd serve --bundle DIR --since …` öffnet denselben Teil im Desk. Eine Wiedergabe fasst bis zu eine Million Zeilen, etwa zwei Monate mit Fünf-Sekunden-Takten.
- **fmsd aktualisieren.** Halten Sie den Monitor mit SIGTERM an und starten Sie die neue Version. Nach einem Absturz wird eine Version, die anders entscheiden könnte, abgelehnt, bis die alte die Datei geschlossen hat.
- **Den Strang ändern.** Ein anderes Modell oder eine neue Fassung des Regelwerks beginnt eine neue Aufzeichnung in einem neuen Verzeichnis.
- **Aufbewahren.** Die Dateien sind die Dokumentation des Netzbetreibers und nennen Anschlüsse: Bewahren Sie alle auf, lesbar nur für das Dienstkonto.

Schlägt das Schreiben fehl, zeigt der Desk die Ursache, und alles bis dahin Aufgezeichnete bleibt.
