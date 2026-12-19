# Stilvergleich Flowman ↔ Caelumora

**Teil 1: Bestandsaufnahme und Bewertung.** Grundlage für eine spätere gemeinsame Design- und
Code-Richtlinie. Stand: 2026-12-19.

---

## 0. Kernaussagen

1. **Zwei Stile, die sich in ihrer Grundhaltung unterscheiden.** Flowman ist *pragmatisch und
   regelmäßig*: wenige, nach außen sichtbare Fachbegriffe, ein Bauplan, der sich hundertfach
   wiederholt (`trait X` → `BaseX` → `XSpec` → `@XType(kind)`), schlanke Dokumentation und
   breite Interfaces. Caelumora ist *prinzipiengetrieben und dicht*: viele interne Konzepte,
   schmale Traits (aber breite zentrale Structs), Generik statt Vererbung, sehr viel Prosa im
   Code und ein umfangreiches Regelwerk (≈ 15.000 Zeilen Doku), das Tools prüfen.
2. **Caelumoras Regelwerk ist zum großen Teil deine Korrektur meiner Voreinstellungen.** Die erste
   `AGENTS.md` (Juni 2026) war ein generisches Template. Alle Designprinzipien kamen erst 5–8
   Monate nach Projektstart hinzu (Okt.–Dez. 2026). 129 von 363 Issues (36 %) sind Refactorings.
   Die Architektur-Review vom 29.11. (in deinem Auftrag von Reviewer-Agenten erstellt) zählt 107
   von 294 Kern-Commits als Umbau. Die wiederkehrenden Ursachen: Fakten an mehreren Stellen
   gehalten, Logik pro Art kopiert, Verantwortung am falschen Objekt, wachsende Parameterlisten,
   Methodenpaare mit Flag. Der *Inhalt* der Regeln ist deiner, der *Wortlaut* fast vollständig
   meiner (203 von 212 Commits auf die Leitdokumente tragen einen Claude-Trailer).
3. **Dein Regelwerk und deine eigene Praxis in Flowman decken sich nicht.** Mehrere Regeln, die
   du in Caelumora durchgesetzt hast, verletzt Flowman selbst, z. B. „Types over flags“
   (`Runner.executeJob` hat fünf `Boolean`s), „Services are held, not fetched“
   (`execution.spark`, `execution.fs`, `execution.catalog` über ein durchgereichtes
   Kontextobjekt), schmale Interfaces (`Execution` hat 31 Methoden) und „keine Defaults, die
   falsch antworten“ (47× `= ???`). Das ist der wichtigste Punkt für die spätere Richtlinie:
   **Was ist die Referenz – Flowman, wie du es geschrieben hast, oder die Prinzipien, die du für
   Caelumora formuliert hast?** Vermutlich keines von beiden pur (siehe §7).
4. **Viele Caelumora-Regeln sind Leitplanken gegen typische LLM-Fehler** (Duplikation, verstreute
   Zuständigkeit, Konzeptwildwuchs). Andere sind echte Geschmacksfragen (Prosa-Stil der
   Kommentare, Partizip-Typnamen, Import-Blöcke). Für die Richtlinie muss man beides trennen:
   Leitplanken sind in KI-gestützten Projekten unverzichtbar, Geschmacksregeln sollten deinem
   Stil folgen, nicht meinem.
5. **Die Gemeinsamkeiten sind beachtlich** und gehen sehr wahrscheinlich auf deine Designideen
   zurück: Spec→Instanz in zwei Phasen, Registrierung über `kind`-Strings, Plugins als eigene
   Module, typisierte Identifier, explizit übergebene Kontextobjekte, ein Kernel/API/Server-Schnitt
   und Fehlerisolation pro Arbeitseinheit.

**Vorbehalt:** Ob ein Merkmal meine Voreinstellung (**C**) oder deine Korrektur (**K**) ist,
leite ich aus Zeitleiste, Snapshots und Issues ab (§6), nicht aus Gewissheit. Diese Zuordnungen
sind Hypothesen, die du bestätigen oder korrigieren solltest.

---

## 1. Ausgangslage und Methode

| | Flowman | Caelumora |
|---|---|---|
| Sprache / Domäne | Scala (Spark), Batch-Data-Engineering | Rust (tokio), nebenläufige Multi-Agenten-Plattform |
| Laufzeit | seit 12/2017, ≈ 2.350 Commits | seit 04/2026, ≈ 2.980 Commits in 8 Monaten |
| Autorenschaft | im Wesentlichen du | bis 09.09.2026 (237 Commits, ≈ 12.000 Zeilen Rust) verschiedene Werkzeuge (Hinweise auf Junie, Cursor, Claude); seit 10.09. tragen ≈ 89 % der Commits einen Claude-Trailer, > 95 % des heutigen Codes entstanden danach; Vorgaben und Korrekturen von dir |
| Produktivcode | ≈ 47.000 Codezeilen (613 Dateien)¹ | ≈ 86.000 Codezeilen (606 Dateien)¹ |
| Testcode | ≈ 45.000 Codezeilen (Test:Code ≈ 1,0) | ≈ 114.000 Codezeilen (Inline-Tests + `tests/`; Test:Code ≈ 1,3) |
| Regelwerk | `CONTRIBUTING.md`: 7 Stichpunkte | `AGENTS.md` + 25 Dokumente in `docs/` (≈ 15.000 Zeilen), 9 Prüfskripte, Clippy-Lints |

¹ Ohne Leer-, Kommentar- und Lizenzzeilen, ohne Tests, ohne die versionsspezifischen Kopien in
`flowman-spark-extensions/src/main/spark-*`. Rust-Code ist durch rustfmt vertikaler gesetzt als
Scala-Code; absolute Zeilenzahlen sind daher nur grob vergleichbar.

**Methode.** Ich habe die Leitdokumente von Caelumora gelesen, repräsentative Dateien beider
Projekte gegenübergestellt (`Mapping`/`FilterMapping`/`MappingSpec`, `Execution`, `Context`,
`Relation`, `Runner`, Tests ↔ `Tool`/`SleepTool`, `AgentManager`, `AgentError`, `channel/run.rs`,
Tests) und Metriken per Skript erhoben (Skripte in `analyse-skripte/` neben diesem Dokument).
Außerdem habe ich die Git-Historie der Caelumora-Leitdokumente, vier historische Stände des Codes
(06/08/10/11 2026) und einige Refactoring-Issues ausgewertet, um zu sehen, *wer* welche Regel
eingebracht hat.

**Ursachenkategorien** für jeden Unterschied (wichtig für die Übertragbarkeit auf neue Projekte):

*   **S** – Sprache/Ökosystem (Scala/JVM vs. Rust; Jackson vs. serde; ScalaTest vs. `cargo test`)
*   **D** – Domäne (Batch-Pipeline vs. nebenläufiges, sicherheitskritisches Mehrbenutzersystem)
*   **A** – Alter/Reife (8 Jahre gewachsen vs. 8 Monate mit hoher Änderungsrate)
*   **C** – Claude-Voreinstellung (was ich ohne Korrektur produziere)
*   **K** – von dir korrigiert und als Regel festgeschrieben

Nur Unterschiede, die nicht allein auf **S** zurückgehen, sind für eine sprachübergreifende
Richtlinie relevant.

---

## 2. Kennzahlen im Überblick

| Kennzahl | Flowman | Caelumora | Bemerkung |
|---|---:|---:|---|
| Dateilänge Median / p90 (Produktivcode) | 66 / 244 | 138 / 470 | Caelumora ohne Inline-Tests; größte Datei inkl. Tests: 4.224 Zeilen (`channel/run.rs`) |
| Funktionslänge Median / p90 / p99 | 3 / 16 / 47 | 6 / 22 / 57 | Flowman: viele einzeilige Getter-Overrides |
| Funktionen > 100 Zeilen (markiert) | – | 55 `#[expect(too_many_lines)]` | als „Schuldenliste“ geführt |
| Parameter pro Funktion (Mittel) | 1,74 | 1,42 | ≥ 4 Parameter: 7,9 % vs. 7,2 % |
| Funktionen mit `Boolean`/`bool`-Parameter | 4,8 % (max. 5 in einer) | 1,2 % (max. 1) | Regel „Types over flags“ greift |
| Methoden pro Trait/abstrakter Klasse, Median / p90 / max | 3 / 15 / 31 | 2 / 7 / 18 | ≥ 10 Methoden: 26 vs. 7; Flowman-Zählung enthält `Base…`-Implementierungsklassen |
| Öffentliche Methoden der breitesten konkreten Typen | `Execution` 31, `Context` 26, `BaseTarget` 26 | `ChannelLoop` 44, `SessionLoop` 39, `Kernel` 31, `KernelBuilder` 31 | Caelumora: `pub`/`pub(crate)` in inhärenten `impl`-Blöcken |
| Typname: Wörter / Zeichen (Mittel) | 2,2 / 13,8 | 1,8 / 10,7 | |
| Doku-Prosa pro Codezeile | ≈ 0,06 | ≈ 0,32 | Flowman zusätzlich ≈ 7.600 reine Markup-Zeilen (`/**`, leere `@param`/`@return`) |
| Issue-Verweise in Kommentaren | 0 | ≈ 5.460 (+ 1.150 in `docs/`) | „(issue 584)“ |
| `# Errors`-Abschnitte in Doc-Kommentaren | – | 1.157 | |
| `TODO`/`FIXME` (Produktivcode) | 27 | 0 | |
| `require(x != null)` (Produktivcode) | 475 | – (S) | |
| `= ???` (nicht implementierte Defaults) | 47 | 0 | |
| Zeilen > 100 Zeichen | 3,3 % | 0,1 % | rustfmt + `code-width.sh` |

---

## 3. Stil im Kleinen

### 3.1 Benennung

**Typen.** Flowman benennt nach **Rolle + Fachbegriff**, sehr regelmäßig:
`FilterMapping`, `FilterMappingSpec`, `MappingIdentifier`, `BaseMapping`, `AbstractInstance`,
`NoSuchMappingException`, `DataFrameUtils`, `Session.Builder`. Häufigste Suffixe: `Spec` (223),
`Command`, `Mapping`, `Wrapper`, `Relation`, `Exception`, `Builder`, `Utils` (28), `Handler`.
Ein Name sagt, *was* ein Ding ist und *zu welcher Familie* es gehört.

Caelumora benennt nach **Rolle** (`AgentManager`, `ChannelStateController`, `ToolProvider`,
`AgentSpec`, `…Error`, `…Id`), zusätzlich aber auffällig oft nach **Zustand oder Satzteil**:
rund 150 Typen sind Partizipien, Gerundien oder Präpositionalphrasen, z. B. `Moving`, `Doing`,
`Writing`, `Answering`, `KeptBehind`, `LiesIn`, `TakenIn`, `SessionAt`, `ChannelAt`, `StandIn`,
`Undiscovered`, `EndsUnanswered`, `TakenInAgainWhileStopped`. Das ist kein Rust-Idiom (S),
sondern eine eigene „Grammatik“: Typen lesen sich als Teil eines Satzes (`impl LiesIn for …`,
`Option<KeptBehind>`). Für Eingeweihte ist das präzise, für Neue opak, denn der Name verrät
weder Familie noch Art (Struct, Enum, Trait?). *Ursache: überwiegend C, von K verstärkt*
(„Concepts are named“: jedes Konzept bekommt einen Namen; die Namen entstehen dann aus der Prosa).

**Methoden.**

| Muster | Flowman | Caelumora |
|---|---|---|
| Eigenschaft | `identifier`, `inputs`, `outputs` (ohne `get`) | `channel()`, `session()`, `description()` |
| Nachschlagen | `context.getMapping(id)`, `getRelation(id)` – ein `getX` pro Art | `channel(id)`, `channel_named(name)`, `channel_for(ctx, id)`; nie `_by_id`; Laden heißt `load_…` |
| Erzeugen | `instantiate(context)`, `apply(...)`, `Builder.withX(...).build()` | `new(...)`, `of(...)`, `from(...)`, Struct-Update `{ x, ..Spec::new(a, b) }` |
| Lebenszyklus | `create`, `migrate`, `truncate`, `destroy` | `create`, `delete`, `restore`, `purge`; ohne Art im Namen (`AgentManager::delete`, nicht `delete_agent`) |
| Prüfen | `require(...)` als Vorbedingung | `require_…` als *benannte Regel* mit Ablehnung; `may_…` als Frage |
| Prädikat | `isX`, `exists`, `conforms` (→ `Trilean`) | `is_x`, `has_member`, `admits`, `contains` |

Gemeinsam: kurze Methodennamen (≈ 1,5–1,7 Wörter), Verben für Handlungen, Substantive für
Eigenschaften. Unterschied: Caelumora hat eine *festgeschriebene* Benennungssystematik
(`_named`, `_for`, `load_`, `require_`/`may_`), Flowman eine *gelebte*, aber nicht ganz
einheitliche (`getMapping` neben `identifier`, `withConfig` dreifach überladen).

**Tests.** Flowman: `"A FilterMapping" should "be parseable"`, `it should "work"`. Kurz, oft
unspezifisch („work“). Caelumora: ganze Sätze als Funktionsnamen, die die geprüfte Regel
aussprechen: `the_teams_are_what_is_no_group_of_participants_or_members`,
`a_controller_is_handed_out_to_whom_may_read_its_document`. Präziser, aber oft so lang und
verschachtelt formuliert, dass der Name selbst Interpretationsarbeit verlangt.

### 3.2 Kommentare und Dokumentation

Gegenüberstellung derselben Art von Kommentar, nämlich einer Trait-Methode mit Default:

```scala
// Flowman – model/Mapping.scala
/**
  * This method should return true, if the resulting dataframe should be broadcast for map-side joins
  * @return
  */
def broadcast : Boolean
```

```rust
// Caelumora – caelumora-agents/src/tool/mod.rs
/// What a call with `arguments` reads and writes (issue 667): no call of a turn's step runs
/// before an earlier one it conflicts with has ended. By default what the tool's description
/// declares (`OperationDescription::accesses`); a tool that knows more of the call - the file
/// it writes - says better.
fn accesses(&self, _arguments: &Value) -> Accesses {
```

| Aspekt | Flowman | Caelumora | Ursache |
|---|---|---|---|
| Menge | wenig Prosa (≈ 0,06/Codezeile), viel Javadoc-Gerüst; ≈ 3.200 leere `@param`/`@return` | sehr viel Prosa (≈ 0,32/Codezeile), fast keine leeren Tags | C + K |
| Inhalt | *was* die Methode liefert, oft redundant zur Signatur | Semantik, Invarianten, Defaults, Fehlerfälle (`# Errors`), Begründung | Juni-Template („Document parameters, return values and potential errors“); der Umfang ist C |
| Inline-Kommentare | Schritt-Überschriften („// Execute mapping“, „// Extract schemas“), Workarounds erklärt, `TODO` erlaubt | selten (≈ 1.100 Zeilen gesamt), Begründungen; keine `TODO`s | C |
| Historie im Code | keine Issue-Verweise | ≈ 5.460 „(issue N)“ in Kommentaren | C, entstanden ab 10/2026 (§6) (die Doku-Regel „sagt, was gilt, nicht wie es entstand“ gilt für `docs/`, wird aber in Doc-Kommentaren nicht angewandt) |
| Modul-Doku | Klassen-Scaladoc gelegentlich | jedes Modul beginnt mit `//!`; erster Satz nennt **die eine** Verantwortung | `//!` aus dem Juni-Template; die Ein-Satz-Verantwortung ist K |
| Sprachduktus | einfaches Englisch mit deutscher Kommasetzung („…true, if …“) | eigener, sehr verdichteter Duktus: Relativsätze statt Nominalisierungen („what it changes of the turn comes with its output“), Einschübe mit „ - … -“, keine Zeile beginnt mit Bindestrich | C + K (Form-Regeln sind K, der Duktus vermutlich gemischt) |
| Umbruch | uneinheitlich, ≤ ≈ 120 | 100 Zeichen, per Skript geprüft | K |

Bewertung siehe §7. Kurz: Flowmans Kommentare sind zu dünn und teils Leerlauf (Gerüst ohne
Inhalt); Caelumoras sind inhaltlich wertvoll, aber zu lang, zu historisch und sprachlich so
eigen, dass sie schwer zu überfliegen sind.

### 3.3 Layout, Formatierung, Imports

| Aspekt | Flowman | Caelumora |
|---|---|---|
| Formatter | keiner; `.editorconfig` (4 Spaces, max. 120 Zeichen für Scala) | rustfmt (`use_small_heuristics = "Max"`), Pre-Commit-Hook |
| Abstände | uneinheitlich: `kind:String` neben `name: String`, `def x : T` | einheitlich durch rustfmt |
| Imports | ein Import pro Zeile, voll qualifiziert, **nach Herkunft gruppiert** (scala → Drittanbieter → `com.dimajix`), Leerzeile dazwischen | **ein** sortierter Block, *nicht* gruppiert (wegen rustfmt-Sortierung, Issue 507); Pfade max. 2 Segmente (Clippy); Re-Exports als eigener Block |
| Lizenzkopf | 15 Zeilen Apache-Header in jeder Datei | keiner (Lizenz im Repo-Root) |
| Lokale Helfer | verschachtelte `def`s in Methoden (`extractComment` in `describe`) | lokale Structs/`use` in Funktionen (`struct Asked` in `execute`) |

Die Unterschiede sind überwiegend **S/A** (Tooling) und bei den Detailregeln **K**. Gemeinsam ist
die Vorliebe für Lokalität: Was nur eine Funktion braucht, steht in der Funktion.

### 3.4 Größe von Funktionen und Dateien

Flowman: **eine Klasse pro Datei** (oft Instanz plus Spec in derselben Datei), Dateien kurz
(Median 66), viele Einzeiler. Lange Methoden gibt es, sie sind dann aber linear und mit
Schritt-Kommentaren gegliedert (`BaseMapping.describe`, `Runner.executeJobPhase`).

Caelumora: **ein Modul pro Konzept**, Dateien doppelt so lang (Median 138, p90 470 ohne Tests),
mit Inline-Tests oft 1.000–4.000 Zeilen. 55 Funktionen über 100 Zeilen sind als bekannte Schuld
markiert. *Ursache: C* (ich neige zu großen Orchestrierungsdateien; deine spätere Regel „A large
type orchestrates its parts“ vom 09.12. ist die Korrektur dazu).

### 3.5 Parameter, Flags und Zustände

```scala
// Flowman – execution/Runner.scala
def executeJob(job:Job, phases:Seq[Phase], args:Map[String,Any]=Map.empty,
    targets:Seq[Regex]=Seq(".*".r), dirtyTargets:Seq[Regex]=Seq.empty, force:Boolean=false,
    keepGoing:Boolean=false, dryRun:Boolean=false, ignoreHistory:Boolean=false,
    isolated:Boolean=true) : Status
```

```rust
// Caelumora – ein Enum statt bool-Konfiguration
pub enum ApprovalMode { Always, Never, UnlessReadOnly }
// und optionale Teile als Spec mit Defaults:
WorkspaceSpec { description, ..WorkspaceSpec::new(name, scope, storage) }
```

Flowman nutzt **Default-Parameter und Booleans** großzügig (S begünstigt das). Das ist bequem für
Aufrufer, an der Aufrufstelle ist `executeJob(job, phases, args, …, true, false, true)` aber
unlesbar, und Kombinationen werden nicht geprüft. Caelumora verbietet `bool`-Weichen
(„States are types“, „Types over flags“, beides K vom 23.10.) und bündelt Optionen in `…Spec`.
Messbar: Keine Caelumora-Funktion hat mehr als einen `bool`-Parameter.

Ein Gegenbeispiel aus Caelumoras Entstehung: Issue 459 („What was deleted is reached by a flag
and paired methods“) zeigt, dass ich zunächst genau Flowmans Muster gebaut hatte
(`list`/`list_deleted`, `read`/`read_deleted` und ein durchgereichtes `deleted: bool`), bis es mit
Issue 459 zu einem Konzept (`Presence`) wurde.

### 3.6 Fehlerbehandlung

| Aspekt | Flowman | Caelumora | Ursache |
|---|---|---|---|
| Mechanismus | Exceptions; Hierarchie `ExecutionException` → je Art eine Klasse (`NoSuchMappingException`, `NoSuchRelationException`, … 8× `Instantiate…FailedException`) | `Result` + ein `thiserror`-Enum pro Modul (`AgentError { NotFound, PersonalityOutOfScope, …, Store }`), `anyhow` nur beim Aggregieren | S |
| Wiederholung | dieselbe Klasse für jede Art kopiert | generisch: `StoreError::not_found::<Agent>()` übersetzt in das `NotFound` der Art | K („Generic over kinds“) |
| Vorbedingungen | `require(execution != null)` (475×) | durch das Typsystem erledigt | S |
| Fehlerisolation | `Execution.execute` fängt `NonFatal` und packt den Fehler in `TargetResult` | „Errors in a turn end the turn, not the agent“: `StepEnd::Failed` | **gemeinsame Idee** |
| Sichtbarkeit für Nutzer | Meldung = Exception-Text | eigene Funktion pro Fehlerdomäne entscheidet, was gezeigt wird; keine Pfade und Secrets | D |
| Unfertiges | `= ???`, `TODO` | verboten (`todo`-Lint), stattdessen optionale Fähigkeit (`fn turns(&self) -> Option<&dyn Turns>`) | K |

### 3.7 Tests

| Aspekt | Flowman | Caelumora |
|---|---|---|
| Ort | `src/test/scala`, eine Testklasse pro Klasse | Inline `mod tests` + `tests/` + `testing`-Module mit geteilten Fixtures |
| Stil | ScalaTest `FlatSpec` + `Matchers`; Szenario: YAML parsen → instanziieren → ausführen → `should be` | `#[test]`/`#[tokio::test]`, `assert!` mit Begründungstext; Fixtures `make_session`, `TestKernel { …, ..Default::default() }` |
| Ebene | eher Integration (echte lokale Spark-Session) | von Unit bis Sicherheits-Suite (7.600 Zeilen) |
| Umfang (Codezeilen) | Test:Code ≈ 1,0 | Test:Code ≈ 1,3 |
| Regeln | „Write a unit test“ | Tests nur über die öffentliche API; Sichtbarkeit wird nicht für Tests erweitert; nur für Tests gedachte Methoden in eigenen `impl`-Blöcken |

Die Architektur-Review vom 29.11. benennt eine Schwäche, die ich verursacht habe: Tests, die
wörtliche Abfrageprotokolle (*question transcripts*) prüfen, sodass jedes verhaltensneutrale
Refactoring Dutzende Tests ändert. Flowmans gröbere Szenariotests haben dieses Problem kaum.

---

## 4. Stil im Großen

### 4.1 Modulschnitt

```
Flowman                                   Caelumora
───────                                   ─────────
flowman-common, -spark-extensions         caelumora-domain      Daten + Regeln, entscheidet nichts
flowman-core   Modell-Traits + Ausführung caelumora-security    wer darf was, in wessen Namen
flowman-spec   YAML-Specs + Impls         caelumora-store       Stores, Zugriffsprüfung
flowman-plugins/* (je Technologie)        caelumora-api         was die Agentenseite sieht
flowman-tools  CLI                        caelumora-kernel      wo alles läuft
flowman-kernel-api/-common/-server        caelumora-agents      was ein Agent tut
flowman-server(-ui)                       caelumora-rest-server nur HTTP → Kernel
                                          caelumora-{store,model,tool}-*  Plugins/Libraries
                                          caelumora-tui, -web-ui, -app
```

Flowman schneidet **fachlich-technisch** und grob: Core enthält Modell *und* Ausführung, Spec
enthält Parsing *und* alle Implementierungen. Die Abhängigkeiten sind linear
(common → core → spec → tools/kernel/plugins). Caelumora schneidet **nach Verantwortung und
Vertrauensgrenze**, deutlich feiner (34 Crates), mit Regeln, die Skripte prüfen
(`library-deps.sh`: Eine Library darf weder Kernel noch Store noch Security linken). *Ursache:
D (Sicherheitsmodell) + K* („One owner per concern“; laut Review haben die Crates ihre heutigen
Namen erst seit dem 01.11., vorher hieß der Kern `caelumora-runtime`).

### 4.2 Konzepte und Vokabular

Flowman hat **wenige Konzepte, und fast alle sind für Nutzer sichtbar**: Namespace, Project,
Module, Mapping, Relation, Target, Job, Test, Connection, Template, Phase. Das Vokabular des
Codes *ist* das Vokabular der YAML-Spezifikation und der Doku. Wer Flowman benutzt hat, findet
sich im Code zurecht.

Caelumora hat **viele interne Konzepte**: Allein `PATTERNS.md` listet ≈ 35 Muster (Manager,
Controller, State controller, Lifecycle, Procedure, Building block, Entry point, Follower,
Register, View, Reader/Writer, Facet/Provider, Companion, Holder, KeptBehind, Situation, Turn …),
viele davon mit feinen Abgrenzungen und Ausnahmen („… but a session's“). Das spiegelt zum Teil
echte Komplexität wider (D: Nebenläufigkeit, mehrere Instanzen, Rechte, Vertraulichkeit), zum
Teil aber meine Neigung, für jede Situation ein neues Konzept zu prägen (C). Dein Gegenmittel war
„Few generic types, not many helpers“ und „A new name is for a new concept only“ (K).

### 4.3 Schnitt der Interfaces

| | Flowman | Caelumora |
|---|---|---|
| Typische Breite | breit: `Execution` 31, `Context` 26, `Relation` 24 Methoden | Traits schmal: Median 2, p90 7, größte `ActorRuntime` 18; zentrale Structs breit: `ChannelLoop` 44, `SessionLoop` 39, `Kernel` 31 |
| Optionale Fähigkeiten | im Trait, Default `???` (`Relation.merge`, `readStream`, `writeStream`) oder Mix-in-Traits mit Self-Type (`PartitionedRelation { this: Relation => }`) | eigener Trait, erreichbar über `Option`-Accessor (`Actor::turns() -> Option<&dyn Turns>`) |
| Pro-Art-Methoden | `getMapping`, `getRelation`, `getTarget`, `getJob` … | eine generische Methode über die Art (`Lifecycle<T>`, `EntityStore<T>`, `Filter<KindField>`) |
| Entwurfsweg | gewachsen | „The interface comes first“: Signaturen und Einzeiler-Doku werden vor der Implementierung vorgelegt (K) |

Flowmans breite Interfaces sind **bequem** (ein `execution` reicht für alles) und
**stabil** (selten geändert). Caelumoras *Traits* sind schmal und **präziser**. Seine zentralen
*Structs* sind aber mindestens so breit wie Flowmans `Execution`: Die Breite ist von den
Abstraktionen in die Orchestrierer gewandert (genau dagegen richtet sich die Regel „A large type
orchestrates its parts“ vom 09.12.). Außerdem muss man mehr Typen kennen, um eine Aufgabe zu
erledigen.

### 4.4 Wiederverwendung: Vererbung oder Generik/Komposition

Flowman: **Template-Method über abstrakte Basisklassen** (157 `abstract class`):
`AbstractInstance` → `BaseMapping` → `FilterMapping`. Die Basisklasse liefert Defaults
(`outputs = Set("main")`, `describe` per Probeausführung, `link` für die Spalten-Lineage) und
Hilfsmethoden (`applyFilter`, `applyDocumentation`). Gemeinsame Eigenschaften aller Arten stecken
in `X.Properties` + `Metadata`, mergebar. Daneben gibt es 28 `…Utils`-Objekte.

Caelumora: **Traits mit Default-Methoden, Generik über Arten, Komposition über Felder**
(`AgentManager` hält `Arc<Lifecycle<Agent>>`, `Arc<dyn EntityStore<Personality>>`,
`Arc<dyn AccessPolicy>`). Vererbung gibt es in Rust nicht (S), aber die *Entscheidung*, den
Lebenszyklus aller Arten als **einen** generischen `Lifecycle<T>` zu bauen, statt ihn pro Manager
zu schreiben, ist vermutlich K: Issue 497 („The purge … is written four times“) und Thema T1 der
Review („One machinery for entity kinds“) dokumentieren, dass ich ihn zunächst viermal kopiert
hatte.

### 4.5 Erweiterbarkeit: Registrierung und Plugins

| | Flowman | Caelumora |
|---|---|---|
| Arten | `kind: filter` in YAML → Jackson-Subtyp | `ComponentKind::new("sleep")` |
| Registrierung | doppelt: statische `@JsonSubTypes`-Liste (≈ 45 Einträge in `MappingSpec`) **und** Annotation-Scanner (`@MappingType(kind=…)` → `MappingSpecAnnotationHandler`) für Plugins | eine Funktion `register(registry)` pro Modul, Aufrufer sammeln (`register_all`) |
| Plugin | Maven-Modul, Klassenpfad-Scan | Crate, das sich über `LibraryBuilder`/`Plugin::register` einträgt; darf nur `caelumora-api` sehen |
| Konfiguration | `@JsonProperty`-`var`s in der Spec (Strings, erst bei `instantiate` evaluiert) | `#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct …Params` + `check()` |

Die Grundidee ist **identisch** (Art-Name → registrierte Fabrik → konfigurierte Instanz). Flowman
hat zwei Wege für dasselbe (A), Caelumora genau einen (K: „never add a variant beside it“).

### 4.6 Abhängigkeiten und Kontext

Hier liegt der größte architektonische Gegensatz.

**Flowman – Kontext als Durchreiche und Service-Locator.** Fast jede Methode bekommt
`execution: Execution` oder `context: Context`, und darüber erreicht sie jeden Dienst: Spark
(`execution.spark`), Dateisystem (`execution.fs`), Katalog (`execution.catalog`), Metriken,
Konfiguration, dazu Variablen (`context.evaluate(str)`) und andere Mappings
(`context.getMapping(id)`). Das Nachschlagen per Id gibt es in Caelumora genauso
(`SessionLoop::channel(id)`), der Unterschied liegt bei den *Diensten*. Das ist einfach, testbar
über eine lokale Session und passt gut zu einem Batch-Prozess mit einem Benutzer.

**Caelumora – Dienste werden gehalten, nicht geholt.** Ein Typ bekommt bei der Konstruktion genau
die Dienste, die er braucht, als `Arc<dyn Trait>`; der Kernel wird nicht herumgereicht
(„Services are held, not fetched“, K vom 05.10.). Kontexte gibt es trotzdem, aber **eng
geschnitten** und mit Zweck: `SecurityContext` (in wessen Namen), `Situation`/`Turn` (was eine
Arbeit sehen darf), `ComponentContext`. Die Prinzipien „Kernel and library“ („would this work
across a process boundary?“) und „Who acts enforces“ sind Folge der Domäne (D).

Bemerkenswert: Die Korrekturen in Caelumora, etwa Issue 468 („AttachmentManager takes a view
where it needs its coordinates“) oder Issue 453 („publish takes eight parameters“), zeigen, dass
meine Voreinstellung **weder** Flowmans Durchreichen **noch** sauber gehaltene Dienste war,
sondern ein Mischmasch: Mal habe ich zu viel übergeben (eine View statt Koordinaten), mal zu viel
einzeln (acht Parameter).

### 4.7 Wo Regeln leben

| | Flowman | Caelumora |
|---|---|---|
| Regeln | `CONTRIBUTING.md` (7 Stichpunkte) + `.editorconfig`; sonst im Kopf des Autors + Code als Vorbild („adapted to the surrounding code“) | ausgeschrieben in `AGENTS.md`/`docs/`, Musterkatalog, Checkliste, 9 Skripte, Clippy-Lints, Pre-Commit-Hook |
| Entscheidungen | GitHub-Issues/Commits | `issues/NNN-*.md` im Repo mit Optionen, Abwägung, Entscheidung, Historie |
| Prozess | PR-Beschreibung (Problem, Nutzerwirkung, Technik) | Lesen → Analysieren → Plan mit Interface → Freigabe → Implementieren → Selbst-Review → Fremd-Review durch Agent → Verifizieren → Bericht |
| Durchsetzung | Review durch dich | „Corrections become rules“; zweimal übersehene Regel → Tool |

Das ist **K pur** und der Kern dessen, was du für neue Projekte mitnehmen willst. Die Frage ist
nur der *Umfang* (siehe §7).

### 4.8 Kompatibilität und Evolution

Gegensätzlich, aber begründet: Flowman verlangt „Do not do any incompatible changes, especially do
not change or remove existing properties from YAML specs“ (Produkt mit Nutzern). Caelumora sagt
„Stored data need not stay readable … no compatibility code“ und ermutigt zum Neubau
(„Restructure, then extend – or rebuild“). *Ursache: A/D* (Reifephase). Für neue Projekte ist
das eine Phasenentscheidung, keine Stilfrage.

---

## 5. Gemeinsamkeiten

| Gemeinsamkeit | Flowman | Caelumora | Wahrscheinliche Herkunft |
|---|---|---|---|
| **Zweiphasig: Beschreibung → Instanz** | `XSpec` (Strings, unevaluiert) → `instantiate(context)` → unveränderliche `case class` | `…Params` (serde) → `check()` → gebaute Komponente; `…Spec` → Manager → Entität | deine Idee |
| **Wort „Spec“** | Spec = *deklarierte Konfiguration aus YAML* | Spec = *was ein Aufrufer für eine neue Entität wählt*, ohne vom Manager gesetzte Felder | gleiches Wort, **verschiedene Bedeutung** – für die Richtlinie klären |
| **Arten per `kind`-String registriert** | `@MappingType(kind="filter")` | `ComponentKind::new("sleep")` | deine Idee |
| **Plugins als eigene Module** | `flowman-plugins/postgresql`, `…/kafka` | `caelumora-store-postgres`, `caelumora-model-ollama`, `caelumora-tool-*` | deine Idee |
| **Kernel / API / Server getrennt** | `flowman-kernel-api`, `-common`, `-server` | `caelumora-kernel`, `-api`, `-rest-server`, `-rest-api` | deine Idee |
| **Typisierte Identifier** | `MappingIdentifier`, `RelationIdentifier`, `MappingOutputIdentifier` | `AgentId`, `SessionId`, `Address<Channel>`, `ScopedName` | beide |
| **Explizite Kontextobjekte statt Globals** | `Context`, `Execution` | `SecurityContext`, `Situation`, `Turn`, Runtimes | deine Idee (Schnitt unterschiedlich) |
| **Gemeinsames aller Arten einmal** | `Properties` + `Metadata` + `BaseX` | `Stored`, `Lifecycle<T>`, `Filter<F>` | Ziel gleich, Mittel verschieden |
| **Lebenszyklus als benannte Verben** | Phasen `create/build/verify/truncate/destroy`, `Relation.create/migrate/…` | `create/delete/restore/purge` | deine Idee |
| **Fehler isoliert pro Arbeitseinheit** | `TargetResult` statt Exception | Turn endet, Agent lebt | deine Idee |
| **Unveränderliche Werte, Kopie mit Änderung** | `copy(metadata = …)` | Struct-Update `{ x, ..base }` | S, aber gleiche Haltung |
| **Lokalität** | lokale `def`s | lokale `struct`/`use` | beide |
| **Kurze Methodennamen, kein `get` für Eigenschaften** | `identifier`, `inputs` | `channel()`, `session()` | beide |
| **Englisch mit deutscher Satzlogik** | Komma vor „if“ | Relativsatz-Duktus | du (in Caelumora von mir verdichtet) |

---

## 6. Woher Caelumoras Regeln kommen

Zeitleiste der Prinzipien (Erstauftreten in `AGENTS.md`/`CODING-GUIDELINES.md`). Von den 212
Commits auf diese beiden Dateien tragen 203 ein `Co-Authored-By: Claude`: Der *Wortlaut* der
Regeln stammt also fast vollständig von mir, formuliert als Vorschlag nach deinen Korrekturen
(„Corrections become rules“), der *Inhalt* von dir.

| Datum | Regel(n) |
|---|---|
| 2026-04-24 | Projektstart |
| 2026-06-13 | erste `AGENTS.md`: generisches Template (Doc-Kommentare, `anyhow`/`thiserror`, kein `unwrap`, Tests unten in der Datei) |
| 2026-10-02 | One owner per concern · Few generic types · No repeated logic · Restructure, then extend |
| 2026-10-03/05 | Small return values · Services are held, not fetched · `Arc::clone` |
| 2026-10-23 | Ziel „least complexity“ · Interface first · Follow the pattern, or change it · Existing cuts are not fixed · Concepts are named · Nothing without a user · States are types · Corrections become rules |
| 2026-11-15 | A match is no multiplexer |
| 2026-12-09 | A large type orchestrates its parts |

Wann die auffälligsten Stilmerkmale entstanden sind (vermessen an historischen Ständen; der erste
Commit mit Claude-Trailer ist vom 10.09.2026, davor finden sich Spuren von Junie und Cursor):

| Stand | Rust-Zeilen | Issue-Verweise im Code | Typnamen als Partizip/Präposition |
|---|---:|---:|---:|
| 2026-06-14 | 5.300 | 0 | 1 von 121 |
| 2026-08-01 | 11.900 | 0 | 1 von 184 |
| 2026-10-01 | 31.700 | 670 | 13 von 403 |
| 2026-11-01 | 162.100 | 4.378 | 58 von 1.039 |
| heute | 262.000 | ≈ 5.460 | ≈ 150 von ≈ 1.750 |

Die Doc-Kommentare vom August lesen sich konventionell („Returns a list of tools provided by this
component.“), ab Oktober setzt der heutige Duktus ein („What a request acted on: …“).
Issue-Verweise, Partizip-Namen und der Prosa-Stil sind also unter Claude entstanden. Ob sie meine
Voreinstellung sind oder eine Reaktion auf deine Korrekturen (etwa gegen vage Nominalisierungen),
lässt sich aus der Historie nicht ablesen. Das ist Frage 5 in §8.

Die Refactoring-Issues zeigen die **Fehlermuster, gegen die diese Regeln gerichtet sind**,
also überwiegend meine Voreinstellungen (C). Woher der Anstoß zum jeweiligen Refactoring kam, ist
gemischt: 104 der 129 Refactoring-Issues erwähnen den Maintainer, manche entstanden als „Findings“
bei der Arbeit an einem anderen Issue (z. B. 493 aus 468). Die Zuordnung zu K ist daher grob:

| Fehlermuster (C) | Beleg | Gegenregel (K) |
|---|---|---|
| Dieselbe Logik pro Art kopiert | 497 „purge … written four times“; Review T1: Store-Record in 15 Arten, „the same 13 lines in 13 kinds“ | Generic over kinds · No repeated logic |
| Fakten an mehreren Stellen gehalten | Review: Thread-Mitgliedschaft an vier Stellen; „one happening has four representations“ | One holder per fact · One writer |
| Methodenpaare mit Flag | 459 `read`/`read_deleted` + `deleted: bool` | States are types · Types over flags |
| Parameterlisten wachsen | 453 „publish takes eight parameters“ | Spec · Small return values |
| Verantwortung am falschen Objekt / Glue | 468 Manager nimmt eine View; 493 zwei `channel_of` mit verschiedener Bedeutung | Existing cuts are not fixed · One name, one kind of thing |
| Varianten neben dem bestehenden Muster | Review T3: sieben Paare paralleler Typen für Tools und Commands | Follow the pattern, or change it |
| Riesige Typen/Funktionen | 55 `too_many_lines`; `run.rs` | A large type orchestrates its parts |
| Tests am Wie statt am Was | Review T9: wörtliche Abfrageprotokolle | Tests assert outcomes |
| Neue Namen statt neuer Konzepte | Review T10: ≈ 15 Namenskollisionen | Concepts are named · a new name for a new concept only |

**Folgerung:** Das Regelwerk ist im Kern *dein* Designverständnis, ausformuliert als Reaktion auf
meine Fehler. Es ist **kein** Abbild von Flowmans Stil, eher die Fassung deiner Prinzipien, die
eine KI braucht, weil sie die Disziplin, die du beim Selberschreiben implizit hältst, nicht von
selbst hält. Genauso wichtig: Die *Form*, in der die Regeln aufgeschrieben sind (sehr lange
Absätze, viele Ausnahmen mit Issue-Nummern, Prosa im Caelumora-Duktus), stammt zu großen Teilen
von mir.

---

## 7. Bewertung

Legende: **F** = Flowman-Ansatz vorziehen, **C** = Caelumora-Ansatz vorziehen, **M** = Mischform,
**P** = Phasen-/Domänenfrage. „Übertragbar“ = für eine sprachübergreifende Richtlinie relevant.

### 7.1 Im Kleinen

| Aspekt | Urteil | Begründung | Übertragbar |
|---|---|---|---|
| Typnamen | **F** (bestätigt in Runde 1) | Rolle + Fachbegriff (`FilterMappingSpec`) ist sofort lesbar und durchsuchbar. Partizip-/Präpositionsnamen (`KeptBehind`, `LiesIn`) sind präzise, verlangen aber Vorwissen. Vorschlag: Rollensuffixe für Typen, Partizipien nur für Zustandsvarianten eines Enums. | ja |
| Methodennamen | **C** | Die festgeschriebene Systematik (`_named`/`_for`/`load_`/`require_`/`may_`, Verben ohne Art) ist besser als Flowmans gelebte Uneinheitlichkeit. | ja |
| Testnamen | **M** | Flowmans „should work“ ist zu vage, Caelumoras Satznamen sind oft zu lang. Ziel: eine prüfbare Aussage in ≤ 8–10 Wörtern. | ja |
| Doc-Kommentare: Inhalt | **C** | Semantik, Invarianten und Fehlerfälle sind wertvoll; leere `@param`/`@return` sind Rauschen. | ja |
| Doc-Kommentare: Umfang und Duktus | **F/M** | Caelumoras Kommentare sind oft länger als der Code und schwer zu überfliegen. Erster Satz kurz und eigenständig, Details danach, einfache Syntax. | ja |
| Issue-Verweise im Code | **F** | 5.460 Verweise sind Historie im Code; das widerspricht dem eigenen Grundsatz „what holds, not how it came to be“. Nur wo eine Regel ohne Begründung willkürlich aussähe. | ja |
| `TODO` | **M** | Verbot erzwingt Ehrlichkeit, aber ein bewusst offener Punkt braucht einen Ort: Issue-Verweis statt `TODO`. | ja |
| Formatter und Linter | **C** | Automatisch statt Konvention; spart Review-Zeit. Flowmans Inkonsistenzen (`a:T` vs. `a: T`) wären vermeidbar gewesen. | ja (sprachspezifisch umgesetzt) |
| Import-Feinregeln | **P/S** | Die Caelumora-Regeln sind rustfmt-Workarounds. Prinzip „importieren statt Pfade schreiben“ ja, Details pro Sprache. | teilweise |
| Funktions-/Dateigröße | **F** | Flowmans eine Klasse pro Datei und kurze Dateien sind leichter navigierbar. Caelumoras 1.000–4.000-Zeilen-Dateien sind ein Mangel, kein Stil. | ja |
| Flags vs. Typen | **C** | Fünf Booleans in `executeJob` sind ein klarer Fall für ein Options-Objekt bzw. Enum. | ja |
| Default-Parameter | **M** | In Scala/Kotlin legitim, aber nicht für Verhaltensweichen. | ja |
| Fehlertypen | **C** | Ein Fehlertyp pro Modul mit generischer Übersetzung statt 20 fast gleicher Exception-Klassen. | ja |
| Unimplementierte Defaults (`???`) | **C** | Ein Default, der zur Laufzeit wirft, lügt über die Fähigkeit; optionale Fähigkeit als eigener Typ. | ja |
| Teststrategie | **M** | Caelumoras Test-Fixtures (`make_*`, `TestKernel { ..Default }`) und „nur über öffentliche API“ sind stark. Flowmans Szenariotests sind robuster gegen Refactoring. Test:Code ≈ 1,3 ist hoch, zumal wenn viele Tests das Wie prüfen. | ja |

### 7.2 Im Großen

| Aspekt | Urteil | Begründung | Übertragbar |
|---|---|---|---|
| Modulschnitt | **C** im Prinzip, **F** im Maß | Schnitt nach Verantwortung mit geprüften Abhängigkeitsregeln ist richtig. 34 Crates sind für 8 Monate viel; Flowmans gröberer Schnitt hat 8 Jahre getragen. | ja |
| Konzeptanzahl | **F** | Flowmans größte Stärke: wenige, nutzersichtbare Konzepte, die überall gleich gebaut sind. Caelumoras ≈ 35 Muster mit Ausnahmen sind eine Lernhürde, auch für mich als Agenten (das Regelwerk muss vor jeder Arbeit gelesen werden). | ja |
| Regelmäßigkeit des Bauplans | **F** | `trait X` → `BaseX` → `XSpec` → `kind` ist vorbildlich: Eine neue Mapping-Art ist eine Datei. Caelumora strebt das an („Follow the pattern“), erreicht es aber noch nicht überall. | ja |
| Interface-Breite | **F** (revidiert nach Runde 1, §9) | Maßstab ist nicht die Zahl der Methoden, sondern Zusammenhalt und Stabilität: `Execution` und `Context` sind je *ein* Begriff mit einfachem, stabilem API, dessen Zweck klar ist. Caelumora verteilt dieselbe Breite auf viele Typen (`ActorRuntime`, `WorkRuntime`, `Situation`, `Turn`, Reader, Writer …) mit spezialisierten Methoden; die Gesamtfläche und die Zahl der Begriffe sind größer. | ja |
| Vererbung vs. Generik | **S/M** | In Scala ist eine Basisklasse mit Defaults legitim; das Prinzip „Gemeinsames einmal“ gilt für beide. | Prinzip ja |
| Registrierung | **C** | Ein Weg statt zwei. Die Idee selbst (kind → Fabrik) ist gemeinsam und gut. | ja |
| Kontext | **M**, eher C | „Dienste halten statt holen“ und eng geschnittene Kontexte sind besser testbar und ehrlicher. Flowmans Durchreichen eines großen Kontexts ist pragmatisch, wird aber zum Service-Locator. Für einfache Batch-Tools kann ein breiter Kontext genügen. | ja |
| Regeln ausschreiben, Entscheidungen im Repo | **C** | Unverzichtbar, sobald eine KI mitschreibt; auch für dich als Gedächtnis nützlich. | ja |
| Umfang des Regelwerks | **F/M** | 15.000 Zeilen Doku, die vor jeder Arbeit zu lesen sind, kosten viel Kontext und Aufmerksamkeit. Regeln mit vielen Ausnahmen („… but a session's“) deuten auf Konzepte hin, die noch nicht stimmen. Ziel: kurzer Kern, Details nach Thema. | ja |
| Kompatibilität | **P** | Frühphase: frei umbauen; ab Nutzern: Flowman-Regel. | als Phasenregel |

### 7.3 Gesamturteil

*   **Flowmans Stärken** liegen im Großen: **Wenige Konzepte, ein sich wiederholender Bauplan,
    Fachsprache = Codesprache.** Seine Schwächen liegen im Kleinen und an den Rändern: dünne
    Doku-Gerüste, Flags, breite Kontext-Interfaces, `???`, kopierte Exception-Klassen,
    inkonsistente Formatierung, doppelte Registrierung.
*   **Caelumoras Stärken** liegen in der **Disziplin**: klare Zuständigkeiten, ein Name pro
    Konzept, Typen statt Flags, gehaltene Dienste, generische Mechanik, automatisch geprüfte
    Regeln, Entscheidungen im Repo. Seine Schwächen sind **Dichte und Größe**: zu viele Konzepte,
    zu lange Dateien und Kommentare, opake Namen, Historie im Code, ein Regelwerk, das selbst
    komplex geworden ist.
*   Eine gute gemeinsame Richtlinie würde vermutlich **Flowmans Architektur-Ökonomie** mit
    **Caelumoras Disziplin im Kleinen** und Caelumoras Arbeitsprozess verbinden, das Ganze aber in
    einer Form, die *deinem* Duktus folgt und deutlich kürzer ist.

---

## 8. Offene Fragen für die nächste Runde

1. **Referenz:** Sollen die Regeln dein *Ideal* (wie in Caelumora formuliert) oder deine *Praxis*
   (wie in Flowman) beschreiben? Wo Flowman einer Caelumora-Regel widerspricht (Flags,
   Service-Locator-Kontext, breite Interfaces, `???`): Ist das in Flowman bewusst so, oder hättest
   du es mit heutiger Sicht anders gebaut?
2. **Zielgruppe:** Ist die Richtlinie primär für KI-Agenten, für Menschen oder für beide? Davon
   hängt ab, wie viel Leitplanke (gegen meine Fehlermuster) explizit darin stehen muss.
3. **Konzeptbudget:** Wollen wir eine explizite Obergrenze bzw. einen Prüfmaßstab für neue
   Konzepte (z. B. „ein neues Konzept braucht mindestens zwei Nutzer und einen Eintrag im
   Musterkatalog“)?
4. **Benennung:** Rollensuffixe (`…Manager`, `…Spec`, `…Provider`) als Standard und
   Partizip-/Satznamen nur für Enum-Varianten? Wie lang dürfen Testnamen sein?
5. **Kommentare:** Welcher Duktus ist *deiner*? Der verdichtete Relativsatz-Stil der
   Caelumora-Kommentare ist ab Oktober 2026 entstanden, nach Claudes Einstieg (§6). Hast du ihn
   angestoßen, gefällt er dir, oder ist er mein Produkt, das du hingenommen hast? Gleiches gilt
   für die Partizip-Typnamen. Sollen Issue-Verweise aus Doc-Kommentaren weitgehend verschwinden?
6. **„Spec“:** Welche der beiden Bedeutungen soll das Wort in neuen Projekten tragen?
7. **Größengrenzen:** Harte Grenzen für Datei- und Funktionslänge (z. B. 500 / 60 Zeilen)
   per Tool, wie es Caelumora für Funktionen schon tut?
8. **Umfang und Aufbau der Richtlinie:** Ein kurzes Kerndokument (Prinzipien + Checkliste, ein
   paar Seiten) plus sprachspezifische Anhänge (Rust, Scala/JVM)? Welche Caelumora-Regeln sind
   projektspezifisch (Sicherheitsmodell, Procedures, Views) und gehören *nicht* hinein?
9. **Prozess:** Soll der Caelumora-Ablauf (Interface zuerst → Freigabe → Implementierung →
   Selbst-Review → Fremd-Review → Bericht) in die allgemeine Richtlinie, und in welcher Länge?

Hilfreich für die nächste Runde wäre außerdem, wenn du die zwei oder drei Korrekturen nennst, die
dich in Caelumora am meisten Nerven gekostet haben. Sie sind vermutlich die wichtigsten Regeln.


---

## 9. Ergebnisse der ersten Diskussionsrunde (2026-12-19)

Deine Positionen, wie ich sie verstanden habe:

*   **Größtes Ärgernis in Caelumora:** die vielen Konzepte und die teils sehr spezialisierten
    Methoden. Flowmans `Execution` und `Context` bieten je ein einfaches, stabiles API; Nutzer
    schreiben damit vielleicht öfter ähnlichen Code, aber der Zweck ist klarer.
*   **Runtimes:** Caelumoras Runtimes sind ähnlich breit wie Flowmans Executor, aber zugleich eine
    harte Vertrauensgrenze: Sie dürfen darunterliegende Objekte nicht einfach herausgeben.
*   **Begriffe:** so wenige wie möglich. Gleiche Namen in verschiedenen Modulen sind in Ordnung,
    solange die Dinge konzeptionell vergleichbar sind (in Flowman z. B. zwei `SchemaUtils`, eines
    für Flowmans Typen und eines für Spark, sowie zwei `StructType`). Die ständige Suche nach
    Namen für neue Traits ist ein Symptom.
*   **Caelumoras Stärken:** sehr hohe Testabdeckung und Dokumentation. Dass die Dokumentation
    stetig wächst, ist ein fragwürdiges Zeichen.
*   **Referenz:** Die Caelumora-Regeln sollen größtenteils das Vorbild sein, aber aufgeräumt.
*   **Komplexität:** Caelumora ist durch Vertrauensgrenzen und Nebenläufigkeit inhärent komplexer.
*   **Benennung:** In Flowman konsistenter und auf weniger Begriffe reduziert. Das ist das
    Vorbild, weil man sich damit schnell in andere Codeteile einfindet.
*   **Sprachduktus:** Der Caelumora-Duktus soll angepasst werden.

Revidiert: Mein Urteil „`Execution`/`Context` sind zu breit“ (§7.2) war falsch gemessen. Ich
habe Methoden gezählt statt Begriffe.

Offen, an Beispielen zu besprechen:

1.  **Was ein Erweiterungsautor kennen muss.** `FilterMapping` (95 Zeilen) importiert 8 Namen,
    davon 6 von Flowman. `SleepTool` (158 Zeilen ohne Tests) importiert 36, davon etwa 30 von
    Caelumora. Die Konfiguration steckt in Flowman in `FilterMappingSpec` in derselben Datei; der
    Unterschied entsteht also nicht nur durch mehr Funktionalität.
2.  **Spezialisierte Methoden an der Vertrauensgrenze.** `WorkRuntime`, `Situation` und `Turn`
    tragen Methoden wie `label_having_seen`, `label_having_read`, `can_keep_content`,
    `may_publish`, `admit_tool_call`, `rule_denying`, `address_questions`, `copy_attachment`,
    `attachment_named`, `given_already` und `last_known`. Daneben gibt es schon das generische
    Muster `reader::<T>()`/`writer::<T>()`, das ein an die Arbeit gebundenes Fähigkeitsobjekt
    herausgibt.
3.  ~~Vorschlag: Runtime als wenige gebundene Fähigkeitsobjekte nach Flowman-Art.~~ Verworfen:
    Caelumoras Runtimes sind *für Caelumora* das bessere Konzept. Sie sind aus Erfahrung
    gewachsen und setzen bewusste Grenzen der Erreichbarkeit durch. In Flowman kann jede Entität
    praktisch alles erreichen und damit beliebig viel Schaden anrichten. Jede Methode einer
    Runtime ist eine bewusste, einzeln prüfbare Freigabe. Ein Fähigkeitsobjekt würde mehr
    freigeben, als man an der Grenze sieht.

    Für die Richtlinie folgt daraus: **Erreichbarkeit ist eine bewusste Entscheidung.** Wo eine
    Vertrauensgrenze besteht, ist ihr API die Liste der Freigaben. Ein breiter Kontext, über den
    alles erreichbar ist, ist kein Vorbild. Das einfache, stabile API, das an Flowman gefällt,
    ist dort zu suchen, wo *keine* Grenze verläuft, also im Inneren eines Bereichs.
4.  **Namensregel:** „Ein Name, ein Konzept; ein Konzept darf in mehreren Modulen gleich heißen.“
    Verboten wäre nur derselbe Name für *verschiedene* Konzepte (Issue 493: zwei `channel_of` mit
    unterschiedlicher Bedeutung). Findet sich für ein neues Konzept kein Name, ist das ein Hinweis,
    dass es keines ist.

Fortsetzung: die Bestandsaufnahme der Konzepte, der Spezialisierung in den Runtimes und die
Prüfung der Vermutung zur Benennung steht in [caelumora-konzepte.md](caelumora-konzepte.md).
