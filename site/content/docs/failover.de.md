+++
title = "Ausfallsicherheit"
description = "fmsd monitor auf drei Knoten mit einem gemeinsamen Journal: Fällt einer aus, kostet das wenige Sekunden, keine Entscheidung und keinen doppelten Auftrag."
weight = 14

[extra]
seo_title = "Ausfallsicherheit für § 14a-Steuerung auf drei Knoten"
group = "operate"
+++

Ein einzelner `fmsd monitor` entscheidet nicht mehr, wenn seine Maschine ausfällt. Bereits gesendete Begrenzungen enden zu ihrer eigenen Endzeit, und auf eine neue Überlast reagiert niemand, bis der Prozess wieder läuft. Mit `--cluster FILE` teilen sich drei Knoten ein Journal, und ein anderer Knoten übernimmt in Sekunden.

## Was die Gruppe zusichert {#what-the-group-guarantees}

| Wenn | Dann |
|---|---|
| Einer von drei Knoten ausfällt | Nach etwa fünf Sekunden führt ein anderer. Er hat jeden Messwert, jede Entscheidung, jeden Auftrag und jede Antwort, die gezählt haben. |
| Der führende Knoten nach dem Senden eines Auftrags und vor der Antwort ausfällt | Der neue wiederholt den Auftrag und nennt die erste Transaktion als `initialTransactionId`. Der MSB erkennt denselben Auftrag. |
| Der MSB während des Wechsels antwortet | Er erhält erst dann 202, wenn eine Mehrheit die Antwort festgehalten hat, sonst 503, und liefert erneut. |
| Ein Knoten von den anderen getrennt ist | Er entscheidet nichts und sendet nichts. |
| Zwei von drei Knoten ausfallen | Niemand entscheidet oder sendet. Bereits gesendete Begrenzungen enden zu ihrer Endzeit. Sobald zwei Knoten einander sehen, geht es von selbst weiter. |

Das Journal enthält die geordneten Eingaben: Messwerte, Entscheidungstakte und die Belege jedes Auftrags. Eine Zeile zählt, sobald eine Mehrheit sie auf der Platte hat. Jeder Knoten führt denselben Entscheidungskern auf denselben Zeilen aus und schreibt deshalb dasselbe Nachweisprotokoll mit demselben Kopf-Hash. Die Datensätze und ihre Hash-Kette sind die eines einzelnen Knotens.

## Proben {#rehearse-it}

Das Labor erzeugt drei Knoten auf Loopback mit Identitäten für 24 Stunden. Die Gruppe braucht eine Station wie unter [Live-Telemetrie](@/docs/telemetry.de.md#follow-an-overload-in-the-lab).

```sh
read -rs FMS_REVIEW_TOKEN && export FMS_REVIEW_TOKEN    # das Passwort für den Desk
target/release/fms-lab cluster-identities --out nodes
target/release/fms-lab iec104-station --port 24040 --hold-secs 600 &
target/release/fmsd example telemetry-model --out model.json
target/release/fmsd example telemetry-map --out points.json
node() { target/release/fmsd monitor --model model.json --map points.json \
  --station 127.0.0.1:24040 --cluster "nodes/node-$1/cluster.json" --port "878$1" "${@:2}"; }
node 2 & node 3 &
node 1 --form-cluster
```

Beenden Sie Knoten 1 mit Strg-C und beobachten Sie die Desks auf den Ports 8782 und 8783: Einer zeigt **Knoten 2 von 3 · führt** oder **Knoten 3 von 3 · führt**, der andere **Bereitschaft**.

## Drei Maschinen einrichten {#set-up-three-machines}

Jeder Knoten erhält eine eigene `cluster.json`. Die Dateien unterscheiden sich in `node`, `data`, `listen` und `tls_dir`; `members` ist überall gleich.

```json
{
  "node": 1,
  "data": "/var/lib/fmsd/north",
  "listen": "10.0.0.1:9441",
  "tls_dir": "/etc/fmsd/north",
  "members": {
    "1": "fms-1.example.de:9441",
    "2": "fms-2.example.de:9441",
    "3": "fms-3.example.de:9441"
  }
}
```

- **Anzahl der Knoten.** Drei Knoten überstehen den Verlust eines Knotens, fünf den von zweien. Eine gerade Anzahl wird abgelehnt, denn sie bringt eine Maschine mehr und keine Sicherheit. Stellen Sie die Knoten so auf, dass sie nicht gemeinsam ausfallen; bei zwei Standorten muss der mit der Mehrheit überleben.
- **Identitäten.** `tls_dir` enthält `ca.pem`, `cert.pem` und `key.pem` (`chmod 600`). Verwenden Sie einen Aussteller nur für diese Gruppe. Jedes Zertifikat nennt den Host seines Knotens aus `members` und gilt für beide Richtungen von TLS 1.3. Ein Anrufer ohne Zertifikat dieses Ausstellers, das ein Mitglied nennt, wird abgewiesen.
- **Gleiche Inbetriebnahme.** Geben Sie jedem Knoten dasselbe Modell, dieselbe Punktliste, dieselbe `--msb`-Datei und dieselbe fmsd-Version; nur deren letzte Zahl darf abweichen, damit eine Aktualisierung Knoten für Knoten geht. Ein abweichender Knoten wird mit Angabe des Grundes abgelehnt. Die Uhren aller Knoten brauchen NTP.
- **Die Gruppe einmal bilden.** Starten Sie die anderen Knoten und dann einen Knoten mit `--form-cluster`. Danach ist die Option wirkungslos und kann in der Unit-Datei dieses einen Knotens bleiben. Geben Sie sie nie zwei Knoten.
- **Die Aufzeichnung** ist das Verzeichnis `recording` im `data`-Verzeichnis jedes Knotens; `--recording` ist nicht nötig. Ein Knoten, der neu startet, setzt sie fort und liest nur den Rest aus dem Journal. [Aufzeichnung](@/docs/telemetry.de.md#recording)

### Den führenden Knoten erreichen {#reach-the-leader}

Nur der führende Knoten liest die Station und öffnet `callback.listen` für den MSB. Die Station muss eine Verbindung von jedem Knoten annehmen. Der MSB muss den jeweils führenden Knoten erreichen: Setzen Sie einen TCP-Lastverteiler vor die drei Callback-Adressen, der prüft, ob der Port offen ist, oder lassen Sie eine Adresse dem führenden Knoten folgen. Das Zertifikat nennt `callback.origin`, deshalb verwenden alle Knoten dieselbe. Beenden Sie TLS nicht am Lastverteiler; fmsd prüft das Zertifikat des MSB selbst.

### Überwachen {#watch-it}

| Metrik | Alarm, wenn |
|---|---|
| `fms_cluster_leading` | die Summe über alle Knoten eine Minute lang nicht 1 ist |
| `fms_cluster_spare_nodes` | der führende Knoten 0 meldet: Der nächste Ausfall beendet alle Entscheidungen |

`/readyz` antwortet mit 503, solange ein Knoten keinen führenden Knoten kennt. Der Desk nennt den führenden Knoten und wie viele noch ausfallen dürfen.

## Eine Maschine ersetzen {#replace-a-machine}

1. Halten Sie die übrigen Knoten an, tragen Sie bei jedem die neuen `members` ein und starten Sie sie wieder. Der Eintrag des verlorenen Knotens wird durch die neue Maschine unter einer **neuen Nummer** ersetzt. Verwenden Sie eine Nummer nie wieder: Das alte Journal unter ihr hat bereits abgestimmt.
2. Starten Sie die neue Maschine mit leerem `data`-Verzeichnis und ohne `--form-cluster`. Sie erhält das ganze Journal von den anderen, egal wie lang es ist.
3. Warten Sie, bis `fms_cluster_spare_nodes` wieder 1 ist.

## Auf eine Version wechseln, die anders entscheidet {#renew-the-journal}

Das Journal einer Gruppe gehört zu einer Art zu entscheiden. Eine Version, die anders entscheidet, lehnt es mit Angabe des Grundes ab. Geben Sie der Gruppe ein neues Journal, das ihre Aufzeichnung fortsetzt:

1. Halten Sie alle Knoten mit SIGTERM an und aktualisieren Sie fmsd auf jedem. Geltende Begrenzungen bleiben in Kraft und behalten ihr Ende.
2. Suchen Sie den Knoten mit den meisten Zeilen: Die erste Zeile seiner letzten Datei in `recording` nennt sie als `start.position.rows`. Ersetzen Sie `recording` auf den anderen Knoten durch eine Kopie dieses Verzeichnisses.
3. Löschen Sie `journal` in jedem `data`-Verzeichnis, aber nie `recording`.
4. Starten Sie die Knoten, diesen einen mit `--form-cluster`. Die Gruppe führt dasselbe Nachweisprotokoll weiter. Ein Knoten mit einer anderen Aufzeichnung wird mit Angabe des Grundes abgelehnt.

## Grenzen {#limits}

- Steht ein führender Knoten sekundenlang still, während eine Anfrage unterwegs ist, kann diese eine Anfrage den MSB noch erreichen, nachdem ein anderer Knoten übernommen hat. Sie trägt denselben Auftrag; der MSB sieht eine Wiederholung.
- `fmsd market` und die Webhooks von `fmsd serve` laufen auf je einem Knoten. Ihre Absender liefern nach einem Ausfall erneut.
