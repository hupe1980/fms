+++
title = "fms"
description = "Open-Source-Flexibilitätsmanagement für Verteilnetzbetreiber: FMS begrenzt Wärmepumpen, Wallboxen und Speicher nach § 14a EnWG nur, wenn das Niederspannungsnetz es braucht, binnen fünf Minuten und mit Nachweis."
template = "index.html"

[extra]
badge = "Experimentell · vor 1.0 · Schattenbetrieb"
h1 = "Flexibilitätsmanagement nach § 14a für das <em>Niederspannungsnetz</em>"
lede = "FMS hilft Verteilnetzbetreibern, Engpässe kommen zu sehen, zuerst den Flexibilitätsmarkt zu fragen und steuerbare Verbrauchseinrichtungen nur dann zu begrenzen, wenn das Netz es braucht: nie unter die garantierte Mindestleistung, innerhalb der fünf Minuten, die die Regeln erlauben, und jede Entscheidung zurückverfolgbar bis zu ihren Messwerten."
cta_primary = "Einen Referenztag rechnen"
cta_secondary = "Den Desk ansehen"
install = "brew install hupe1980/tap/fms && fms sim cold-snap"
chart_sub = "Trafoauslastung, {households} Haushalte, Seed {seed}: derselbe Tag mit und ohne FMS"
chart_aria = "Simulierte Trafoauslastung über 24 Stunden, bezogen auf den Bemessungswert"
legend = ["ohne FMS", "mit FMS", "geschätzte Auslastung", "Bemessungswert"]
replay = "Diesen Strang in Chronix abspielen →"
stats = ["Engpassminuten", "höchste Betriebsmittelauslastung", "Begrenzungen unter der Mindestleistung", "Schätzfehler bei {share} % Messabdeckung"]
how_title = "Wie eine Begrenzung zustande kommt"
how = [
  { t = "Messen", d = "Stations-RTU über IEC 104, Smart-Meter-Gateways, Profile für den Rest." },
  { t = "Schätzen", d = "Auslastung und Spannung jedes Strangs mit ihrer Unsicherheit, oder „nicht ermittelbar“." },
  { t = "Den Markt fragen", d = "Ein Engpass am Vortag wird zur UFTP-Anfrage an Aggregatoren." },
  { t = "Begrenzen", d = "Nur die Reduktion, die das Netz braucht, nie unter die Mindestleistung." },
  { t = "Nachweisen", d = "Jede Eingabe und jeder Befehl im signierten Nachweisprotokoll; jeder Datensatz einzeln beweisbar." },
]
features_title = "Mit einem Strang arbeiten"
features = [
  { title = "Das Netzmodell in Betrieb nehmen", page = "@/docs/feeder-import.md", d = "Einen radialen CGMES-Strang mit Geografie importieren, seine Bemessungswerte prüfen und jeden Zweig bis zum Betriebsmittel zurückverfolgen." },
  { title = "Eine vorgeschlagene Begrenzung prüfen", page = "@/docs/telemetry.md", d = "Einem IEC-104-Messwert über IEC 62351-3 von der Ortsnetzstation bis zur Entscheidung, zur geschützten Mindestleistung und zum Ablauf folgen." },
  { title = "Zuerst den Markt fragen", page = "@/docs/flexibility-market.md", d = "Eine Engpassprognose am Vortag in eine UFTP-Anfrage verwandeln, die günstigsten deckenden Angebote beauftragen und das Gelieferte abrechnen." },
  { title = "Schweigen, wenn der Blick fehlt", page = "@/docs/grid-state.md", anchor = "determined-or-not", d = "Unter der Messabdeckung, die VDE FNN verlangt, begrenzt FMS niemanden und sagt, warum." },
  { title = "Binnen fünf Minuten senden", page = "@/docs/telemetry.md", anchor = "send-limits-to-a-commissioned-msb", d = "Signierte Control-Measures-Aufträge über gegenseitiges TLS an den Messstellenbetreiber, gemessen vom Netzergebnis bis zur Antwort." },
  { title = "Jede Maßnahme dokumentieren", page = "@/docs/evidence.md", anchor = "document-each-measure", d = "Anlass, Adressaten und Intensität nach BK6-22-300, zwei Jahre aufbewahrt, mit dem präventiven Zeitfenster je Netzbereich." },
]
days_title = "{n} Referenztage"
days_lede = "Jede Zeile rechnet denselben synthetischen Tag mit und ohne Steuerung gegen einen AC-Lastfluss des Strangs. `fms sim all` gibt diese Tabelle aus; `fms bench` prüft die Schätzung gegen die Genauigkeitsgrenzen des FNN."
days_head = ["Tag", "Was passiert", "Engpassminuten", "Spitze %", "Begrenzte Haushalte", "Unter Mindestleistung"]
build_title = "Betreiben oder selbst bauen"
build = "`fmsd` ist der Referenzdienst: Desk, REST, MCP, signierte Webhooks und der Markt in einem Binary. Seine Teile sind Crates: `fms-core` entscheidet, `fms-adapters` spricht CGMES, IEC 104, Control Measures und OpenADR, `fms-events` benennt die Ereignisse mit ihren Schemata, und `fms-service` bringt Secrets, Standard Webhooks, Probes und eine Inbox."
build_link = "Einen Dienst bauen"
faq_title = "Häufige Fragen"
keywords = "§ 14a EnWG, BK6-22-300, steuerbare Verbrauchseinrichtungen, SteuVE, Mindestleistung, Netzzustandsermittlung, Verteilnetzbetreiber, Niederspannungsnetz, Flexibilitätsmanagement, Engpassmanagement, netzorientierte Steuerung, Control Measures, UFTP, OpenADR, Nachweisprotokoll, RFC 9162, Lastprognose"

[extra.day_titles]
cold-snap = "Kältewelle im Januar: Wärmepumpen überlasten den Trafo"
wallbox-evening = "Oktoberabend: ein Neubaugebiet steckt seine Autos ein"
single-phase-evening = "Oktoberabend: die Autos des Gebiets laden auf einer Phase"
pv-noon = "Mittsommer, Mittag: viel PV, kein Grund zu handeln"
voltage-dip = "Mittsommer, Mittag: ein Spannungseinbruch trennt alle Wechselrichter"
channel-outage = "Kältewelle mit ausgefallenem CLS-Kanal an Zweig 2"
lying-sensor = "Ein milder Abend und ein Sensor, der lügt"
beyond-14a = "Strenger Frost in dichter Bebauung: mehr, als § 14a geben kann"
dark-station = "Kältewelle bei dunkler Ortsnetzstation: der Netzzustand ist nicht ermittelbar"
blind-feeder = "Kältewelle an einem Strang ohne Messung: präventive Steuerung"

[[extra.faq]]
q = "Was ist FMS?"
a = "FMS (Flexibilitätsmanagementsystem) ist Open-Source-Software für Verteilnetzbetreiber. Es schätzt den Zustand eines Niederspannungsstrangs, fragt zuerst den Flexibilitätsmarkt und begrenzt steuerbare Verbrauchseinrichtungen nach § 14a EnWG nur, wenn das Netz es braucht. Jede Entscheidung steht in einem hashverketteten Nachweisprotokoll."

[[extra.faq]]
q = "Was verlangt § 14a EnWG vom Netzbetreiber?"
a = "Seit 2024 darf ein Netzbetreiber steuerbare Verbrauchseinrichtungen (Wärmepumpen, Wallboxen, Speicher, Klimaanlagen über 4,2 kW) nur reduzieren, wenn der Netzzustand eine Gefährdung zeigt, nur so weit wie nötig und nie unter die Mindestleistung von 4,2 kW je Gerät (BNetzA-Festlegung BK6-22-300). Jede Maßnahme ist zu dokumentieren."

[[extra.faq]]
q = "Wie entscheidet FMS, ob es begrenzt?"
a = "In jedem Zyklus schätzt es die Auslastung jedes Trafos und jeder Leitung und die Spannung jedes Knotens mit einer Unsicherheit, aus Stationsmessungen, Smart-Meter-Gateways und Profilen. Es begrenzt nur, wenn die Schätzung die Auslöseschwelle des Regelwerks überschreitet, verteilt die Reduktion über den Netzbereich und sendet nie eine Begrenzung unter die Mindestleistung eines Geräts."

[[extra.faq]]
q = "Was geschieht, wenn der Netzzustand nicht ermittelbar ist?"
a = "Unter der Messabdeckung, die der VDE-FNN-Hinweis Netzzustandsermittlung verlangt (70 % ohne Stationsmessung, 30 % mit Trafomessung, 15 % mit Messung jedes Abgangs), begrenzt FMS niemanden und löst einen Alarm aus."

[[extra.faq]]
q = "Wie erreicht eine Begrenzung das Gerät?"
a = "Als Control-Measures-Auftrag an den Messstellenbetreiber, über gegenseitiges TLS mit einer Inhaltssignatur nach TR-03116-3, binnen fünf Minuten nach dem Netzergebnis. Eine Begrenzung, die später ankäme, wird zurückgehalten und protokolliert. Für das Labor gibt es zusätzlich OpenADR 3.1 und EEBUS."

[[extra.faq]]
q = "Was, wenn einphasig ladende Autos eine Phase überlasten?"
a = "Ein Auto an einer Phase bezieht 3,7 kW, weniger als die 4,2 kW, die § 14a garantiert; keine Begrenzung erreicht es. fms rotation liest die Ströme der Ortsnetzstation je Phase, nennt die Ladeeinrichtungen, die auf eine andere Phase gehören, oder die, die zuerst zu messen sind, druckt das Arbeitsblatt und prüft danach die Wirkung."

[[extra.faq]]
q = "Wie prüft ein Kunde eine Begrenzung, ohne die anderer zu sehen?"
a = "Mit fms prove gibt der Netzbetreiber genau diesen Datensatz heraus, mit einem Inklusionsbeweis nach RFC 9162 gegen einen signierten C2SP-Checkpoint. fms check-proof prüft ihn offline mit dem veröffentlichten Schlüssel des Netzbetreibers; kein anderer Datensatz wird offengelegt."

[[extra.faq]]
q = "Wie gut ist die Day-ahead-Lastprognose von FMS?"
a = "Auf 37 FeederBW-Strängen, auf die sie nicht abgestimmt wurde, deckt ihr 80-%-Intervall 80 % der Viertelstunden ab. Mit demselben Day-ahead-Wetter ist das Foundation-Modell Chronos-3 beim WIS 13 % besser und an der Tagesspitze gleichauf. fms bench forecast rechnet den Vergleich auf drei der Stränge nach."

[[extra.faq]]
q = "Ist FMS im Feld im Einsatz?"
a = "Noch nicht. FMS ist vor 1.0 und läuft im Schattenbetrieb: Es berechnet und protokolliert Begrenzungen an synthetischen Strängen und Labor-Gegenstellen. An einen echten Messstellenbetreiber zu senden, ist eine Inbetriebnahmeentscheidung von Menschen."

[[extra.faq]]
q = "Entscheidet eine KI über die Begrenzungen?"
a = "Nein. Begrenzungen, Mindestleistungen, Aufträge und Marktanfragen werden deterministisch berechnet. Ein KI-Agent darf sie über MCP lesen und erklären, aber nie selbst erzeugen."

[[extra.faq]]
q = "Welche Lizenz, welche Sprache?"
a = "MIT oder Apache-2.0. FMS ist in Rust geschrieben; der Entscheidungskern fms-core hat weder Socket noch Datenbank noch Uhr und ist auf crates.io veröffentlicht."
+++
