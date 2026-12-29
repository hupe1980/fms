+++
title = "Steuerbarkeitscheck für Erzeugungsanlagen und Speicher"
description = "Einen synthetischen Steuerbarkeitscheck prüfen: Sollwert, Zählerwerte und Istwertabruf einer Anlage, mit datierten Wiederholungsprüfungen je Anlage."
weight = 15

[extra]
seo_title = "Steuerbarkeitscheck: Sollwerte und Wiederholungen prüfen"
group = "operate"
+++

Nach § 12 EnWG prüft ein Netzbetreiber jährlich, ob Erzeugungsanlagen und Speicher einem
Sollwert folgen und ihre Ist-Einspeisung melden. Der Desk prüft einen solchen Test anhand der
Originaldaten: die Anweisung, die Messwerte des Anlagenzählers und den separaten Abruf des Istwerts.

## Anlage auswählen {#choose-a-plant}

Öffnen Sie in einem mitgelieferten Strang-Desk **Anlagenprüfungen** und suchen Sie nach Name,
Anlagen-ID oder Typ. Jeder Treffer zeigt die ID neben dem Namen, sodass zwei gleichnamige Anlagen
unterscheidbar bleiben. Die Auswahl öffnet Anweisung, Zählerwerte und Istwertabruf der Anlage.

| Diese Anlage ausprobieren | Worauf Sie achten sollten |
|---|---|
| **Linden solar park** · `PV-17` | Erzeugung. Vergleichen Sie die drei Aufzeichnungen einer Einspeiseanweisung auf 60 kW. |
| **Hafen battery** · `BESS-04` | Speicher. Die Anweisung ändert eine Ausgangslage von +20 kW Einspeisung auf −80 kW Laden. Vergleichen Sie die eingeschwungenen Messwerte von −79,5 und −80,2 kW mit dem abgerufenen Wert. |

Führen Sie in einem Checkout `just desk` aus oder starten Sie mit einem installierten Dienst
direkt bei einer Anlage und öffnen Sie die ausgegebene lokale Adresse:

```sh
fmsd serve --demo plant-battery --port 0
```

## Den Test am Solarpark Linden lesen {#read-the-linden-solar-park-test}

Um 12:03 (Berliner Zeit, wie im Desk) weist der Netzbetreiber den Solarpark Linden an, die Einspeisung von gemessenen
120 kW auf 60 kW zu senken. Die Anlage bestätigt drei Sekunden später. Das synthetische Profil
lässt zwei Minuten Einschwingzeit und eine Toleranz von ±3 kW zu. Prüfen Sie die Messwerte um
12:05 und 12:07 Uhr am Einspeisepunkt der Anlage, danach die separate Anfrage nach dem Istwert
von 12:07 Uhr. Positive kW bedeuten Einspeisung.

![Die Liste der Anlagen neben der Prüfansicht des Netzbetreibers für die gewählte Anlage.](../../../images/plant-check.png)

| Öffnen mit `fmsd serve --demo` | Was der Zähler belegt | Istwertabruf der Einspeisung |
|---|---|---|
| `plant-response` | 60,5 und 59,8 kW liegen im angeforderten Band. | Die Antwort verweist auf den Messwert 59,8 kW. |
| `plant-no-response` | Die Anlage bestätigt dieselbe Anweisung. Die eingeschwungenen Messwerte von 119,5 und 120,4 kW bleiben nahe der Ausgangslage. | Die Antwort verweist auf den Messwert 120,4 kW. |
| `plant-missing` | Ausgangslage und Rückkehr sind aufgezeichnet, aber das Intervall, das über die Reaktion entscheidet, enthält keine verwertbaren Messwerte. | Zur Anfrage ist keine Antwort aufgezeichnet. |

**Demofälle vergleichen** wechselt das Szenario im laufenden Desk; die Zurück-Taste des Browsers
führt zum vorigen Fall. Jeder Fall zeigt die ursprünglichen Kennungen der Aufzeichnungen und die
aufgezeichnete Feststellung des Netzbetreibers neben den Zählerdaten. Alle drei verwenden dieselbe
Anlage, Anweisung, Reaktionszeit und Vorzeichenkonvention. Zeitfenster und Toleranz sind Annahmen
dieser synthetischen Übung; im Feld legt sie das anzuwendende Verfahren des Netzbetreibers fest.
[ÜNB-Leitlinien 2026, Abschnitte 6.1–6.4](https://www.netztransparenz.de/xspproxy/api/staticfiles/ntp-relaunch/dokumente/systemdienstleistungen/betriebsf%C3%BChrung/leitlinien%20steuerbarkeitscheck/leitlinien_steuerbarkeitscheck_2026.pdf)

## Ein privates Anlagenverzeichnis öffnen {#open-a-private-plant-directory}

Exportieren Sie beide Beispieldatensätze in ein neues Verzeichnis und starten Sie mit gesetztem
`FMS_REVIEW_TOKEN` einen authentifizierten Desk für beide Anlagen:

```sh
fmsd example plant-response --out linden.json
fmsd example plant-battery --out hafen.json
fmsd serve --plant-check linden.json --plant-check hafen.json --port 0
```

`--plant-check FILE...` nimmt bis zu 128 Dateien mit je einem Prüfversuch. Die erste Datei
bestimmt die Startanlage; hat diese mehrere Prüfversuche, öffnet der Desk das Anlagenverzeichnis.
**Fall-Link kopieren** teilt Anlage, Prüfversuch und Prüfsumme mit einer anderen prüfenden Person am
selben Dienst.

Für eine größere Sammlung verwenden Sie `fmsd serve --plant-check-dir ./checks --port 0`. Der
Desk öffnet das durchsuchbare Anlagenverzeichnis unter `/plants`. Der Dienst liest beim Start die
regulären `.json`-Dateien der obersten Ebene, je Datei einen Prüfversuch, und überspringt
Unterverzeichnisse und symbolische Links. Grenzen: 10.000 Dateien, 64 Prüfversuche je Anlage,
1 GiB aufbereiteter Prüfungen. Änderungen wirken nach einem Neustart.

Für eine Integration, jeweils mit den Zugangsdaten des privaten Arbeitsbereichs:

- `GET /api/v1/plants?q=storage&offset=0` liefert bis zu 25 Anlagenübersichten mit der Größe des
  Katalogs (`total`), der Zahl der Treffer (`matched`) und `next_offset`; wiederholen Sie die
  Abfrage mit diesem Offset für die nächste Seite. Die Suche trifft Anlagen-ID, Name, Art oder
  Auftragsreferenz. Jede Anlage erscheint einmal, auch wenn ein gemeinsamer Auftrag mehrere ihrer
  Prüfversuche trifft.
- `GET /api/v1/plant-attempts?plant=PV-17` listet die datierten Prüfversuche einer Anlage.
- `GET /api/v1/plant-check?plant=PV-17&attempt=linden-retest` öffnet einen Prüfversuch. Ohne
  `attempt` antwortet eine Anlage mit mehreren Prüfversuchen mit HTTP 409.

Kodieren Sie IDs für die URL.

## Einen Fall unabhängig wieder öffnen {#reopen-a-case-independently}

`fmsd example plant-response --out linden.json` schreibt eine portable synthetische Eingabe und
gibt ihre SHA-256-Prüfsumme aus. Starten Sie mit gesetztem `FMS_REVIEW_TOKEN`
`fmsd serve --plant-check linden.json --port 0`; mit `--expect-sha256 DIGEST` verlangen Sie eine
unabhängig beschaffte Prüfsumme (nur bei genau einer Eingabedatei). Melden Sie sich als `operator`
mit dem Token als Passwort an.

`GET /api/v1/plant-check` liefert mit denselben Zugangsdaten die Nachweise, die SHA-256-Prüfsumme
der Originalbytes, den zählerbasierten Befund und den Status des unabhängigen Istwertabrufs. Die
Falldatei enthält die aufgezeichnete prüfende Person, Zeit und Begründung; der Desk öffnet sie nur
lesend.

### Nachweisregeln dieser Übung {#evidence-rules-for-this-rehearsal}

Jede Aufzeichnung nimmt bis zu 1 MiB JSON und 512 vorzeichenbehaftete Zählerzeilen an. Das
Fenster der Ausgangslage umfasst höchstens 15 Minuten vor der Anweisung, der Test höchstens
60 Minuten. Der letzte Wert der Ausgangslage und mindestens zwei eingeschwungene Messwerte des in
Betrieb genommenen Anlagenzählers tragen den Vergleich. Eine nur teilweise Änderung, ein fehlender
eingeschwungener Messwert oder eine Leistung, die schon im angeforderten Band liegt, lassen den
physikalischen Befund unvollständig.

Der Istwertabruf muss auf einen verwertbaren Messwert desselben Zählers verweisen, der in diesem
Fall zum oder nach dem Zeitpunkt der Anfrage erfasst wurde und zur Antwort vorlag. Eine gemessene
Anpassung und ein fehlender Istwertabruf können daher zusammen auftreten. Diese Regeln beschreiben
das installierte synthetische Profil; nach den Leitlinien 2026 bewerten Netzbetreiber den
Istwertabruf entsprechend der eingesetzten Lösung.
[ÜNB-Leitlinien, Abschnitte 5–6](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)

## Warum ein Netzbetreiber das braucht {#why-a-grid-operator-needs-this}

Die erste bundesweite Berichtsrunde umfasste rund 120.000 Erzeugungsanlagen und Speicher ab
100 kW. Bei dieser Menge muss eine prüfende Person die Fälle mit fehlenden Nachweisen finden und
für jede Einzelentscheidung die ursprünglichen Beobachtungen wieder öffnen können.
[Zusammenfassung der Ergebnisse 2025 durch die Bundesnetzagentur](https://www.bundesnetzagentur.de/DE/Fachthemen/ElektrizitaetundGas/Versorgungssicherheit/SteuerbarkeitAnlagen/artikel.html)

## Zwei Entscheidungen, die ein Netzbetreiber auseinanderhalten muss {#two-decisions-an-operator-needs-to-distinguish}

| Entscheidung | Umfang |
|---|---|
| Jährlicher *Steuerbarkeitscheck* | § 12 Abs. 2a–2b EnWG erfasst netzgekoppelte Erzeugungsanlagen und Speicher ab 100 kW sowie, ab dem 1. Januar 2026, Anlagen unter 100 kW, die ein Netzbetreiber jederzeit fernsteuern kann. Geprüft werden die Leistungsanpassung und der Abruf der Ist-Einspeisung. Verteilnetzbetreiber melden die Ergebnisse zur Plausibilisierung an den vorgelagerten Netzbetreiber. |
| Erster erfolgreicher Test der *Ansteuerbarkeit* | § 9 Abs. 2 EEG knüpft anlagenbezogene Übergangspflichten an den ersten erfolgreichen Test über die neu eingebaute intelligente Mess- und Steuerungstechnik und verbindet dessen Zeitpunkt mit dem nächsten jährlichen Check. Ein älterer Test über einen anderen Kanal kann nicht belegen, dass der neue Weg funktioniert. |

Die jährlich zu prüfende Gesamtheit umfasst Speicher und Erzeugungsanlagen auch außerhalb des EEG.
Halten Sie den jährlichen Prüfstatus einer Anlage getrennt vom ersten erfolgreichen Test einer
bestimmten Installation und ihres Steuerungswegs.
[§ 12 EnWG](https://www.gesetze-im-internet.de/enwg_2005/__12.html) · [§ 9 EEG](https://www.gesetze-im-internet.de/eeg_2014/__9.html)

Eine PV-Anlage kann einen niedrigeren Sollwert binnen Sekunden bestätigen, und ein Zähler für den
ganzen Standort kann auch sinken, weil der Verbrauch gestiegen ist. Um die Reaktion einer Anlage
zu beurteilen, braucht es daher ihre in Betrieb genommene Messgrenze, eine eindeutig zuordenbare
Anweisung und verwertbare Messwerte im Reaktionszeitraum. Die gesetzliche Feststellung trifft der
Netzbetreiber. Die mitgelieferten Beispiele üben den jährlichen Einzelfall für Wirkleistung; für
den ersten erfolgreichen Test über neue Technik braucht es Nachweise zu genau dieser Installation
und ihrem Steuerungsweg.
[ÜNB-Leitlinien 2026](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)

## Wenn die Anlage erneut geprüft werden muss {#when-the-plant-needs-a-retest}

SWM Infrastruktur wiederholt einen Check, wenn die Steuerbarkeit wiederhergestellt ist oder eine
Anlage beim ersten Test nicht eingespeist hat. Der private Desk führt je Anlage eine datierte
Historie. Ein optionaler `work_order` ist eine Klartextreferenz aus dem Quellsystem, mit der
Mitarbeitende den Auftrag in ihrem Auftragssystem finden.
[Hinweise der SWM Infrastruktur für Anlagenbetreiber](https://www.swm-infrastruktur.de/einspeisung/pflichten-sanktionen/steuerbarkeitscheck)

Beginnen Sie mit gesetztem `FMS_REVIEW_TOKEN` in einem neuen Verzeichnis:

```sh
mkdir linden-checks
fmsd example plant-no-response --out linden-checks/annual.json
fmsd example plant-retest --out linden-checks/retest.json
fmsd serve --plant-check-dir linden-checks --port 0
```

1. Fügen Sie **WO-2026-017** in **Anlage finden** ein. Wählen Sie **PV-17 · Linden solar park**
   und prüfen Sie die Referenz an beiden datierten Prüfversuchen. Eine Anlage öffnet sich mit
   ihrer vollständigen Historie, einschließlich Prüfversuchen unter anderen Aufträgen.
2. Öffnen Sie den Jahrescheck vom **16. Juli**. Die Anlage hat die Anweisung bestätigt, ihre
   eingeschwungenen Messwerte blieben nahe dem vorherigen Niveau, und der Istwertabruf der
   Einspeisung war erfolgreich.
3. Kehren Sie zu den Prüfversuchen zurück und öffnen Sie die Wiederholungsprüfung vom
   **23. Juli**. Die eingeschwungenen Messwerte lagen bei **60,5 kW** und **59,8 kW** für einen
   Sollwert von **60 kW**. Der Istwertabruf nennt `retest-meter-5` mit **59,8 kW**.
4. Kopieren Sie den Fall-Link vom 16. Juli und öffnen Sie ihn in einem zweiten authentifizierten
   Browser. Er zeigt weiterhin den ursprünglichen Befund ohne Reaktion, obwohl ein späterer
   Prüfversuch erfolgreich war.

![Historie des Solarparks Linden zu WO-2026-017: keine gemessene Reaktion am 16. Juli, eine gemessene Reaktion am 23. Juli und erfolgreicher Istwertabruf an beiden Tagen.](../../../images/plant-attempts.png)

Die Historie zeigt die jüngste Anweisung zuerst; bei gleichem Zeitstempel entscheidet die
Prüfversuch-ID. Jeder Prüfversuch hat eigene Anweisung, Messgrenze, Beobachtungen und
SHA-256-Prüfsumme. Bewahren Sie beide Eingabedateien auf, damit beide Prüfversuche einen Neustart
überdauern. Eine erneut verwendete Prüfversuch-ID bei derselben Anlage oder zwei widersprüchliche
Aufzeichnungen derselben Anweisung zum selben Zeitpunkt werden beim Start abgewiesen. Die
Szenarien unter **Demofälle vergleichen** sind alternative Ausgänge eines einzigen Abrufs, keine
Historie; für die Übung einer Nachprüfung verwenden Sie die datierte Wiederholungsdatei.

## Vom Einzelfall zur Jahresmeldung {#from-one-case-to-an-annual-return}

Der Desk prüft einen einzelnen synthetischen Fall. Für die Jahresmeldung gelten die ÜNB-Leitlinien
und der Erhebungsbogen des Berichtsjahres: Sie legen die zu prüfenden Anlagen, die Ausnahmen und
die Nachweise für Einzel- oder Gruppentests fest. Ein Gruppenmesswert kann die Reaktion einer
Gruppe belegen und die Reaktion einer einzelnen Anlage dennoch offenlassen.
[ÜNB-Leitlinien und Erhebungsbogen](https://www.netztransparenz.de/en/Ancillary-Services/System-operations/Guidelines-Contrabillity-Check-in-accordance-with-12-para-2-d-EnWG)
