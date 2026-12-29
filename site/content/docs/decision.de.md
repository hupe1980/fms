+++
title = "Entscheidung"
description = "Wie das FMS eine Reduzierung nach § 14a mit einer benannten Aufteilungsregel verteilt, Leistung schrittweise freigibt und ein verbleibendes Defizit meldet."
weight = 31

[extra]
seo_title = "Wie eine Reduzierung nach § 14a verteilt und freigegeben wird"
group = "engine"
+++

## Eine Tiefe für alle, auf die zugegriffen wird {#one-depth-for-everyone-drawn-on}

Ist ein Kabel oder der Transformator überlastet, berechnet sein Regler eine Tiefe α zwischen 0
und 1. Jede SteuVE, auf die er zugreift, darf dann

```text
allowed = floor + (1 − α) · (installed − floor)
```

beziehen. α = 0 bedeutet keine Reduzierung; α = 1 setzt jede SteuVE auf ihre Mindestleistung. Die
Formel hängt nicht davon ab, was ein Haushalt gerade bezieht, denn das sieht der Netzbetreiber
meist nicht. Sie behandelt Wärmepumpe und Wallbox gleich und misst genau das „installiert −
zulässig“, das die Veröffentlichung ausweist.

α wird in jedem Zyklus gegen die *unbegrenzte* Prognose gelöst: den gemessenen Fluss plus das, was
jeder reduzierte Haushalt nach einer Freigabe wieder beziehen würde. Das Ziel ist
`trigger · rating · (1 − margin)`. Das Betriebsmittel am weitesten hinten im Strang ist zuerst an
der Reihe. Was dessen Begrenzungen schon bringen, zählt für das Kabel und den Transformator davor;
andere Haushalte werden nur für den Rest herangezogen. Wollen mehrere Regler denselben Haushalt,
gilt die tiefste Reduzierung.

## Entlastung, die ankommt {#delivered}

Ein Auftrag ist noch keine Reduzierung. FMS vergleicht für jeden Regler die Last, die es unter
seinen Begrenzungen erwartet, mit der gemessenen:

- **Ein Haushalt hat fünf Minuten Zeit zu folgen**, so viel wie Anlage 1 Ziff. 4.2 einem Auftrag
  gibt. Ein Messwert aus der Zeit davor oder aus diesen Minuten wird ihm nicht vorgehalten.
- **Eine nicht eingehaltene Begrenzung** löst einmal `limit-not-kept` aus, mit Begrenzung und
  Messwert. Der Desk führt sie als *Begrenzung nicht eingehalten*. Der Haushalt zählt nicht als
  Entlastung, bis ein Messwert die Begrenzung einhält (`limit-kept`). Den Grund kann FMS nicht
  kennen: ein Auto, das am Energiemanager vorbei lädt, eine falsche Zählerzuordnung und ein
  verlorener Auftrag sehen gleich aus.
- **Wo kein Zähler den einzelnen Haushalt zeigt**, zeigt der Stationswert, wie viel insgesamt
  angekommen ist. FMS teilt den verbleibenden Bedarf durch diesen Anteil.

Was fehlt, wird von den anderen verlangt, nie unter ihrer Mindestleistung.

## Die Regel, benannt {#the-rule-named}

Die Formel oben ist eine Aufteilungsregel, Kalai–Smorodinsky: Zwischen einem *Rückfallpunkt*, den
das Gesetz garantiert (der Mindestleistung), und einem *Idealpunkt*, den jede SteuVE beanspruchen
würde, wenn das Netz nicht geteilt werden müsste, behält jede denselben Anteil λ = 1 − α der Lücke
(Shilov, Matt und Bolognani, arXiv 2612.08945). Faire Aufteilungsverfahren unterscheiden sich nur
in diesen beiden Punkten. Den Rückfallpunkt legt § 14a fest; den Idealpunkt wählt der
Netzbetreiber, und das Bundle benennt ihn:

```json
"curtailment": {"utopia": "demand", "version": "2026-12-12"}
```

- **`installed`** (Standard): derselbe Anteil der installierten Leistung über der Mindestleistung,
  ob ein Haushalt sie bezieht oder nicht. Ein Haushalt mit geringem Bezug wird erst begrenzt, wenn
  der Anteil seinen Bezug erreicht.
- **`demand`**: derselbe Anteil dessen, was jeder Haushalt nach Schätzung tatsächlich über seiner
  Mindestleistung bezieht. Die Entlastung beginnt mit dem ersten Schritt, und keine Begrenzung
  liegt über dem Bezug des Haushalts.

Jeder andere Rückfallpunkt als `mindestleistung` wird beim Laden des Bundles abgewiesen. Bei einer
anderen als der Standardregel nennt jede Begrenzung sie in ihrer Begründung
(`kalai-smorodinsky/mindestleistung→demand@2026-12-12`), `fmsd commission` weist sie aus, und
**Warum diese Begrenzung?** sagt, welche Regel die Reduzierung verteilt hat.

## Schrittweise zurück {#back-step-by-step}

α steigt sofort, wenn das Netz es braucht. Es sinkt höchstens einmal je 15-Minuten-Slot, um
`release_step` (Standard: die Hälfte) des verbleibenden Rests, und nur, wenn das Betriebsmittel
unter `trigger · rating · (1 − hysteresis)` bliebe. Die letzten Prozent werden erst freigegeben,
wenn diese Reserve vorhanden ist. Jeder Schritt ist ein `restore`-Befehl, der letzte eine Freigabe.

Nach einem Schritt zurück bewegt eine Schätzung, die um das Ziel schwankt, nichts: Solange das
Betriebsmittel nicht überlastet ist, wird eine Begrenzung erst bei einer ebenso großen Änderung
wieder tiefer, wie das Lockern sie brauchte. Ist es überlastet, zählen alle fehlenden 50 W.

Eine Begrenzung endet spätestens mit ihrem Auftrag, und früher, wenn die Gültigkeit des Regelwerks,
ein präventives Budget oder die Zuordnung des Haushalts endet. Fallen die Daten aus, laufen
Begrenzungen ab und keine wird verlängert; kehren sie zurück, beginnt die Tiefe bei null.

Ein abgelehnter Auftrag ändert im Haushalt nichts. Die frühere Begrenzung gilt bis zu ihrem eigenen
Ende weiter, und das FMS rechnet mit ihr.

## Kein Massenschalten {#no-mass-switching}

Höchstens `max_switch_share` der Ressourcen eines Strangs (Standard: die Hälfte) wechseln in einem
Zyklus ihren Zustand. Tiefere Reduzierungen gehen vor, weil das Netz vorgeht, dann
Rücknahmeschritte, dann Freigaben. Der Rest wartet auf den nächsten Zyklus, und ein
`Deferred`-Alarm nennt die Anzahl. Eine Freigabe, weil ein präventives Budget aufgebraucht ist,
ist rechtlich geboten und wird nie zurückgestellt.

## Wenn die Mindestleistungen nicht reichen {#when-the-floors-are-not-enough}

Kann selbst α = 1 ein Betriebsmittel nicht innerhalb seines *Bemessungswerts* halten, bleibt der
Regler bei den Mindestleistungen und meldet das verbleibende thermische Defizit in kW. Ein
Spannungsdefizit hält den betroffenen Knoten und das verbleibende Defizit in per unit fest. Die
Monatsvorschau der Simulation schlägt *Netzausbau* für ein Betriebsmittel mit mindestens einer
Stunde Defizit vor; der Tag `beyond-14a` zeigt das.

## Eingriffe des Netzbetreibers {#operators}

Eine Anweisung des Netzbetreibers ist eine Eingabe mit Urheber und Notiz. Sie wird wie jeder andere
Befehl auf die Mindestleistung begrenzt, gilt, bis der Netzbetreiber sie aufhebt oder
ihr Auftrag endet, und wird aufgezeichnet. Ist das präventive Budget aufgebraucht, wird eine
Anweisung zum Begrenzen mit Begründung abgelehnt.

## Warum, aus der Aufzeichnung {#why-from-the-record}

Jeder Befehl trägt seine Begründung: die Auslöseschwelle, Schätzung und Grenzwert des
Betriebsmittels, die benötigte Entlastung, die Eingaben hinter der Schätzung und die
Mindestleistung mit ihrer Fundstelle. **Warum diese Begrenzung?** im Desk,
`GET /api/v1/incidents/{id}/explanation` und das MCP-Werkzeug `explain_limit` lesen sie auf Deutsch
und Englisch zurück; sie berechnen sie nie neu.
[Nachlesen, warum eine Begrenzung gesetzt wurde](@/docs/operator.de.md#read-why-a-limit-was-set)
