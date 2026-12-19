# Caelumora: Konzepte, Spezialisierung und Benennung

**Teil 2 des Stilvergleichs** ([Teil 1](stilvergleich-flowman-caelumora.md)). Bestandsaufnahme
der Konzepte in Caelumora, der Spezialisierung in den Runtimes und eine Prüfung deiner Vermutung,
dass die Benennung nach Anwendungsfällen zu spezialisiertem Code führt. Stand: 2026-12-19, Code
auf `main`, der Entwurf zur Service-Architektur vom 2026-12-18 (Epic 692) berücksichtigt. In
Caelumora wurde nichts geändert.

---

## 0. Was bisher feststeht

Aus den ersten beiden Runden, als Kandidaten für das überarbeitete Regelwerk:

1.  **Der Code spricht für sich.** Doc-Kommentare sagen treffend, was gilt; sie verweisen nicht
    auf Issues. Wie etwas entstanden ist, steht im Issue, nicht im Code.
2.  **Benannt wird nach dem Konzept, nicht nach dem Anwendungsfall.**
3.  **Möglichst wenige Konzepte.** Ein neues Konzept braucht einen Grund; wo zwei dasselbe
    leisten, werden sie zusammengelegt.
4.  **Gleicher Name für dasselbe Konzept ist erlaubt**, auch in mehreren Modulen. Verboten ist
    derselbe Name für verschiedene Konzepte.
5.  **Erreichbarkeit ist eine bewusste Entscheidung.** An einer Vertrauensgrenze ist das API die
    Liste der Freigaben. Caelumoras Runtimes bleiben dafür das Vorbild.
6.  **Der Sprachduktus der Kommentare wird einfacher** (Form noch offen).

Noch Vermutung, in §4 geprüft: **Methoden sind generisch, die Spezialisierung für den
Anwendungsfall leistet der Aufrufer.**

---

## 1. Datengrundlage und Vorbehalte

*   Alle Zählungen sind **namensbasiert** (Skripte in `analyse-skripte/`): Eine Methode gilt als
    aufgerufen, wo ihr Name als `.name(` oder `::name(` steht. Aussagekräftig ist das nur für
    Namen, die im Projekt genau einmal definiert sind (1.062 von 2.931 öffentlichen Methoden).
    Diese Teilmenge ist zu spezifischen Namen hin verzerrt, denn `new`, `id` oder `channel` sind
    mehrfach definiert und fallen heraus.
*   Erwähnungen in Kommentaren werden in den Zählskripten mitgezählt; in den Stichproben habe ich
    sie herausgenommen.
*   Einen Vergleich der Aufrufzahlen mit Flowman habe ich verworfen: Scala ruft Methoden innerhalb
    der Klasse ohne Punkt auf, und die Sichtbarkeiten sind nicht vergleichbar abgegrenzt.
*   Die Einstufungen in §2.4 und §4.3 sind meine Urteile anhand von Signatur, Doku und Aufrufstelle,
    nicht anhand vollständiger Lektüre. Sie sind als Diskussionsgrundlage gedacht.

---

## 2. Bestandsaufnahme der Konzepte

### 2.1 Was der Katalog enthält

`PATTERNS.md` hat 36 Einträge. Etwa die Hälfte davon sind **Regeln**, keine Konzepte: One writer,
Whoever changes announces, One holder per fact, Records are not recomputed, Refusals do not
reveal, Who acts enforces, Ask ahead/ask again, Offering is not permitting, In whose name, Users
and agents alike, Generic over kinds, Services are held, Types over flags, Tests assert outcomes,
Deleting is an event, Two kinds of events, One instance per session, Stage then commit, Steps
read/the machine writes. Sie führen keinen neuen Begriff ein und sind kein Problem der
Konzeptmenge.

Die andere Hälfte sind **Konzepte**: Entity and store, Manager, Controller, State controller,
Spec, Loop, Follower, Reconciled as it starts, Procedure, Entry point, Building block, View,
Kernel and library, Component and facet, System service, A plugin extends, Optional capability.

Dazu kommen Begriffe, die der Code und die Dokumente benutzen, ohne dass der Katalog sie führt:
`Lifecycle`, Register, Runtime (vier Arten), `Situation`, `Turn`, `Work`, Reader/Writer,
`Companion`, `KeptBehind`, Holder, `LiesIn`, `Within`, `Cascaded`, `Compensation`, `Key`,
`SessionAt`/`ChannelAt`, Moderator, `Doing`/`Moving`/Machine und andere. **Ein Leser, der den
Kernel verstehen will, trifft also auf etwa 40 Begriffe, nicht auf 17.**

Die Service-Architektur (Epic 692) ersetzt einige davon (Building block → Step, Procedures →
Orchestrator, Library als Agentenseite → Plugin im Circle `Agent`, die Tabelle *Layers* → Role)
und führt neue ein: Microkernel, Service, Interface, API, Step, Orchestrator, Circle, Role, Reach,
Client. Manager, Controller und View bleiben als innere Struktur eines Service. **Netto wächst
die Zahl der Begriffe, die man oben kennen muss**, auch wenn die Struktur klarer wird. Das sollte
bewusst entschieden sein (Frage 1 in §6).

### 2.2 Konzepte nach Bereich

Spalte *schützt*: **V** = Vertrauensgrenze, **N** = Nebenläufigkeit/Konsistenz,
**P** = Persistenz, **E** = Erweiterbarkeit, **–** = nichts davon (reine Strukturierung).

| Bereich | Konzepte | schützt | Bemerkung |
|---|---|---|---|
| Speichern | `EntityStore`, `StateStore`, `HistoryStore`, `TranscriptStore`, `PersistenceBackend`, `DocumentStorage`, `Persistence`, `CheckedStore` | P, V | Prüfung einmal für alle Backends (V). `HistoryStore` und `TranscriptStore` lesen Teile von Zuständen seitenweise; je eine Implementierung im selben Crate. |
| Was jede Art hat | `Stored` (20 Impl.), `Secured`, `Scoped`, `Named`, `Described`, `Field`, `Filter<F>` | – | Gute Generik; das ist „Generic over kinds“ eingelöst (Issues 637, 638 erledigt). |
| Wer eine Entität ändert | Manager (14), `Lifecycle<T>`, Controller (14), `SharedController`, State controller, `StoredDocument`/`LiveDocument`, `Writing`, Register | N | Drei Begriffe für „der eine Schreiber“: Manager (Lebenszyklus), Controller (Attribute), State controller (Zustand). In der Service-Architektur werden sie Innenleben eines Service. |
| Was mit einer Entität mitgeht | `Companion`, `KeptBehind`, `KeepsBehind`, Holder, `LiesIn`, `Within`, `Cascaded`, `ScopedEntities`, `ScopeHolders` | N | Neun Begriffe für Beziehungen beim Löschen, Wiederherstellen und Purgen (mit `ScopedKind` zehn). Issue 639 hat Mechanik und Begriffe am 2026-12-05 so gewählt. Zusammenlegen ist entschieden, Entwurf in §5. |
| Strukturänderungen | Procedure (17 Impl.), `InSession` (13), `ProcedureExecutor`, `Key`, `Compensation`, `SessionAt`/`ChannelAt`, Entry point, Building block | N | Saga mit Sperren: inhärent. Entry point und Building block sind Rollen ohne Typ; Building block wird zu Step. |
| Abgleich | Follower, `Follows`, Reconciled as it starts | N | Zwei Mechanismen für dieselbe Aufgabe (Abgeleitetes in Einklang bringen), je nach Auslöser: Ereignis oder Start. |
| Was läuft | `SessionLoop`, `ChannelLoop`, `SessionRegister`, Moderator, `ResponderPolicy`, `Actor`, `Turns` | N | Moderator: Facette mit einer Implementierung (offen: Issue 660). |
| Runtimes | `ChannelRuntime`, `ParticipantRuntime`, `ActorRuntime`, `WorkRuntime` (+ `AgentRuntime`, `AgentWork` als Implementierungen) | V | Bewusst, siehe Teil 1 §9. |
| Agentenseite | `Situation`, `Turn`, `Work`, `TurnUnderWay`, `Doing`, `Moving`, `Machine`, `Effects` | – | `Situation` und `Turn` sind Hüllen über `Work` und `WorkRuntime` (§3). |
| Lesen | Views (`EntityView` 6 Impl., `ChannelView`, `SessionView`, `ParticipantView` …), Reader (8 Traits), Writer (5 Traits), Views-Erweiterungen der Plugins | V | Zwei Lesemodelle für dieselben Entitäten im Namen von jemandem: Views für Frontends, Reader für die Agentenseite. |
| Rechte | `SecurityContext`, `AccessPolicy`, `ConfidentialityPolicy`, `PrivacyPolicy`, `Policies`, `AccessQuestions`, `ConfidentialityQuestions`, `Enforcement`, `Memberships`, Participation | V | Fragen (`may`) und Durchsetzen (`require`) getrennt, gewollt durch „Offering is not permitting“. |
| Erweiterung | Plugin, Library, `LibraryBuilder`, Component, Facet/Provider (7 Arten), `Params` (34), System service | E | Plugin und Library werden in der Service-Architektur ein Begriff. |
| Operationen | `Operation` (84 Impl.), `Tool` (44), `ChannelCommand` (25), `TerminalCommand` (13), `Function` | E | Issue 645 erledigt; 646 und 647 (weitere Zusammenlegung) abgelehnt. |
| Nachrichten | `Envelope`, `ActorEvent`, `HistoryEntry`, Recorded/Heard/Audience, Digest, Event bus, `EventSender`/`EventReceiver`, Chain, Ledger | N, P | Issue 650 (Historie kopierte das Ereignis) erledigt. |

### 2.3 Traits nach dem Grund ihrer Existenz

| Grund | Zahl | Bewertung |
|---|---:|---|
| Erweiterungspunkt: mindestens zwei Implementierungen im Produktivcode | 73 | in Ordnung |
| Grenze zwischen Crates: definiert in einem Crate, implementiert in einem anderen (`ActorRuntime`, `WorkRuntime`, Reader der Agentenseite, Modell-Clients) | 22 | in Ordnung, die Grenze selbst |
| Naht für Tests: im Produktivcode eine Implementierung, in Tests weitere | 5 | in Ordnung |
| eine Implementierung im selben Crate | 27 | genauer ansehen |

Von den 27 sind etwa 14 **Erweiterungs-Traits**, die Rust braucht, um Methoden an fremde Typen zu
hängen (`AccessQuestions`, `Enforcement`, `ConfidentialityQuestions`, die Views-Erweiterungen der
Plugins), oder Reader/Writer eines Plugins, die die Agentenseite über `reader::<T>()` erreicht.
Das ist Sprache oder Grenze. **Echte Kandidaten bleiben etwa 13:** `Announcing`,
`ChannelAnswering`, `Fold`, `Follows`, `KeptPart`, `ScopedKind`, `Within`, `StoreResultExt`,
`HistoryStore`, `TranscriptStore`, `FunctionProvider`, `AgentNotesBoard`, `SessionAgentNotes`.
Jeder davon ist ein Begriff mit einem einzigen Träger. Die Prüffrage ist jeweils, ob er eine
Methode des Typs sein könnte, der ihn implementiert.

### 2.4 Kandidaten zum Zusammenlegen

Ohne Vorschläge, die schon entschieden sind (639, 645 erledigt; 646, 647 abgelehnt).

| # | Kandidat | Begriffe heute → danach | Kosten | Zuversicht | Berührt |
|---|---|---|---|---|---|
| Z1 | **Beziehungen einer Entität als ein Begriff**: was mit ihr mitgeht, mit einer Art der Beziehung (enthält, Begleiter, zurückgelassen) statt eigener Traits und Namen | 10 Namen aus 4 Wortfamilien → 1 Begriff in 3 Formen | mittel | **entschieden**, Entwurf in §5 | revidiert Teile von 639 und von Frage 13 in Epic 692 |
| Z2 | **Ein Abgleich mit zwei Auslösern**: Follower und „Reconciled as it starts“ als ein Konzept, das beim Ereignis und beim Start dieselbe Funktion ruft | 3 → 1 | gering | mittel | 658, 659 |
| Z3 | **Entry point streichen**: Wer eine Procedure in Auftrag gibt, ist einfach ihr Aufrufer | 1 → 0 | gering | hoch | Service-Architektur (Step/Orchestrator) |
| Z4 | **Keine abgeleiteten oder doppelten Methoden an der Grenze der Agentenseite**: `label_having_*`, `time_zone`/`session_time_zone`, `classification`/`channel_classification` (§3; das Weiterreichen selbst ist die Freigabe und bleibt) | ≈ 10 Methoden in zwei Schichten | mittel | hoch | 211, 644 (erledigt), Epic 692 |
| Z5 | **Teilnahme als ein Konzept über Session, Channel und Thread** | mehrere Prozeduren und Methodenfamilien → eine | mittel | hoch | **offen: 662** |
| Z6 | **Delegation einmal verfolgen**: die Familie `follow_deferred`, `follow_given`, `follow_giver`, `follow_read`, `follow_refused` auf `ChannelState` und `follow_*` auf `Delegation` | 2 × 5 → 1 × 5 | mittel | hoch | **offen: 661** |
| Z7 | **Manager, Controller und State controller als ein Begriff „Schreiber“** einer Art, mit Lebenszyklus und Attributen als zwei Teilen | 3 → 1 | hoch | gering | Service-Architektur (Innenleben eines Service) |
| Z8 | **Views und Reader als ein Lesemodell** pro Thema, dessen Reach entscheidet, wer es bekommt | 2 → 1 | hoch | gering | Epic 692 („API into a circle“) |

Z5 und Z6 sind offene Issues und decken sich mit meinen Funden; ich würde mit ihnen anfangen.
Z7 und Z8 sind groß und berühren die gestern entschiedene Service-Architektur; sie gehören
dort diskutiert, nicht nebenher.

---

## 3. Spezialisierung in den Runtimes

### 3.1 Wie oft jede Fähigkeit vorkommt

`ActorRuntime` und `WorkRuntime` bieten zusammen 31 Fähigkeiten. Jede existiert mindestens
zweimal: als Methode des Traits in `caelumora-api` und als Implementierung im Kernel. Das ist die
Grenze selbst.

**11 der 31 werden auf der Agentenseite ein drittes Mal angeboten**, in `Situation` oder `Turn`,
die die Methode gleichen Namens weiterreichen. `channel` kommt viermal vor (mit
`ParticipantRuntime`):

| Fähigkeit | Schichten |
|---|---|
| `channel` | `WorkRuntime`, Kernel-Implementierung, `Situation`, `ParticipantRuntime` |
| `session`, `secrets`, `may_publish` | `WorkRuntime`, Kernel-Implementierung, `Situation` |
| `copy_attachment`, `can_keep_content` | `WorkRuntime`, Kernel-Implementierung, `Turn` |
| `load_attachments` | `ActorRuntime`, Kernel-Implementierung, `Turn` |
| `session_id`, `channel_id` | `ActorRuntime`, Kernel-Implementierung, `Situation` |
| `threads`, `origin_of` | `ActorRuntime`, Kernel-Implementierung, `ParticipantRuntime` |

`situation.rs` ist mit 19 reinen Weiterreichern die Datei mit den meisten in ganz Caelumora.
Weiterreichen an sich ist nicht ungewöhnlich (Flowman hat anteilig sogar mehr: 7,9 % gegenüber
5,9 % der Methoden, vor allem in den Dekoratoren von `Execution`). Ungewöhnlich ist, dass
**dieselbe Fähigkeit über drei Schichten wiederholt wird**, die alle zur Agentenseite gehören.

### 3.2 Was die Methoden tun

Die Methoden von `ActorRuntime`, `WorkRuntime`, `Situation` und `Turn` (≈ 75) lassen sich in
vier Gruppen teilen:

| Gruppe | Beispiele | Bewertung |
|---|---|---|
| Koordinaten und Identität | `actor_id`, `channel_id`, `session_id`, `thread_id`, `turn_id`, `agent`, `personality`, `initiator` | generisch, nötig |
| Generischer Zugang | `reader::<T>()`, `writer::<T>()`, `session()`, `channel()`, `secrets()`, `prompts()`/`texts()`, `profile()` | generisch, das Vorbild |
| Akte des Kernels an der Grenze | `admit_tool_call`, `rule_denying`, `address_questions`, `copy_attachment`, `create_content`, `commit_staged`, `load_channel_state`/`store_channel_state`, `may_publish`, `can_keep_content` | spezialisiert, aber als Freigaben gewollt |
| Vom Aufrufer ableitbar oder doppelt | `label_having_read` (= `label_having_seen` nach Abbildung der Wissensquellen auf ihre Einstufung), `label_having_seen` (= `label` mit den Einstufungen verbunden), `time_zone` neben `session_time_zone`, `classification` neben `channel_classification`, `attachment_named`, `given_already`, `last_known`, `planned_steps`, `calling_message` | Kandidaten |

Ein Beispiel aus der letzten Gruppe:

```rust
// heute, in Work und noch einmal in Situation weitergereicht
pub fn label_having_read(&self, knowledge: &[KnowledgeRef]) -> Classification {
    let channel = &self.classification;
    self.label_having_seen(knowledge.iter().map(|k| k.classification.as_ref().unwrap_or(channel)))
}
```

Für ein Konzept (die Einstufung dessen, was die Arbeit schreibt) gibt es drei Methoden in zwei
Schichten, also sechs. Generisch wären `label()` plus `Classification::join_within`; die
Abbildung von Wissensquellen auf Einstufungen ist die Sache des einen Aufrufers, der
Wissensquellen hat.

### 3.3 Hebel, die die Grenze nicht antasten

1.  **Weiterreichen ist hier die Freigabe, keine Doppelung.** `Situation` geht an
    Komponenten, Prompt-Teile und Tools zum Lesen. Dass es nur eine Teilmenge von `WorkRuntime`
    weiterreicht und die Runtime selbst nicht herausgibt (`Turn::work_runtime` ist
    `pub(crate)`), ist die Grenze. Korrektur zum ersten Entwurf: Die Runtime herauszugeben würde
    `admit_tool_call`, `commit_staged` und `create_content` erreichbar machen. Zu kürzen sind
    nur die abgeleiteten und doppelten Methoden (2. und 3.).
2.  **Abgeleitete Werte rechnet die Domäne aus Daten**, nicht die Runtime: Etiketten,
    Zeitzonen, „schon gegeben?“. Die Runtime liefert die Daten, ein Domänentyp oder der Aufrufer
    rechnet.
3.  **Ein Name je Konzept über alle Schichten**: `time_zone`/`session_time_zone` und
    `classification`/`channel_classification` sind jeweils dasselbe Konzept, einmal mit
    Zeitbezug („wie es zu Beginn der Arbeit war“). Wenn der Zeitbezug der Unterschied ist, gehört
    er in den Typ (ein Schnappschuss), nicht in den Namen.

---

## 4. Prüfung der Vermutung

> Benennung nach dem Anwendungsfall statt nach dem Konzept führt zu spezialisierten Methoden;
> die Spezialisierung sollte der Aufrufer leisten.

### 4.1 Wie viele Aufrufer eine Methode hat

Nur eindeutig benannte Methoden, Aufrufe im Produktivcode:

| Sichtbarkeit | Methoden | 0 Aufrufer | 1 Aufrufer | 2 | ≥ 3 | nur von Tests gerufen |
|---|---:|---:|---:|---:|---:|---:|
| `pub` | 555 | 8 % | 32 % | 21 % | 39 % | 37 |
| `pub(crate)`/`pub(super)` | 378 | 3 % | 41 % | 25 % | 31 % | 10 |
| Trait-Methoden | 129 | 2 % | 42 % | 19 % | 37 % | 3 |

Ein einzelner Aufrufer ist für sich kein Befund: Ein `pub(super)`-Helfer mit einem Aufrufer ist
einfach Zerlegung. 37 öffentliche Methoden, die nur Tests aufrufen, widersprechen allerdings der
eigenen Regel „Nothing without a user“.

### 4.2 Namensform und Zahl der Aufrufer

| Namensform | Methoden | Aufrufer im Mittel | höchstens 1 Aufrufer |
|---|---:|---:|---:|
| ein Wort (`label`, `channel`, `restore`) | 273 | 8,5 | 28 % |
| zusammengesetzt mit Präposition (`label_having_seen`, `channel_view_or_named`, `channels_taken_part_in`) | 166 | 2,4 | 43 % |
| sonstige zusammengesetzte | 494 | 2,5 | 49 % |

Je spezifischer der Name, desto weniger Aufrufer. Das ist zum Teil zwangsläufig, passt aber zur
Vermutung: Methoden mit einem Begriff als Namen werden breit genutzt, Methoden mit einem
beschriebenen Fall als Namen selten.

### 4.3 Stichprobe: 40 öffentliche Methoden mit ein oder zwei Aufrufern

Aus Kernel, API, Agents, Domain, Security und Store (ohne Terminal-UI und Testmodule), zufällig
gezogen, jeweils mit Signatur, Doku und Aufrufstelle gelesen:

| Einstufung | Zahl |
|---|---:|
| (a) nach dem Konzept benannt, generisch | 32 |
| (b) auf den Aufrufer zugeschnitten (Name oder Doku nennt den Fall) | 6 |
| (c) spezialisiert wegen der Vertrauensgrenze oder der Regel „ein Schreiber“ | 1 |
| Testhilfe im Produktivcode | 1 |

Die Fälle (b), jeweils mit der generischen Alternative:

| Heute | Generisch, Spezialisierung beim Aufrufer |
|---|---|
| `ParticipantView::may_retry()`, `may_read_components()`, `may_read_context()` (je eine Methode pro Verb) | `participant.may(Verb::…)`, auf der Linie der bestehenden Regel, dass eine reine Zugriffsfrage `may` mit einem Verb ist |
| `CommandContext::channel_view_or_named(command, wanted)` | Aufrufer: `match wanted { Some(name) => context.channel_named(name), None => context.channel_view() }` |
| `ChannelView::unread()` = `unread_in` für die Linie | `unread_in(<Linie>)` beim Aufrufer |
| `ActorEvent::is_waited_for()`: „what a frontend shows of a thread other than the one it shows“ | Bedeutung nach dem Konzept (eine offene Anfrage) benennen; was das Frontend daraus macht, entscheidet das Frontend |
| `ToolError::reason()`: Doku nennt den einen Aufrufer (`ActivityFailed`) | Doku nach dem Konzept, ohne Aufrufer |

Weitere (b)-Fälle aus einer ersten, breiteren Stichprobe (mit `pub(super)` und Terminal-UI):

| Heute | Generisch |
|---|---|
| `SessionController::set_project(…)` „as `update` does“ | `update` mit dem Projekt als Änderung |
| `Lifecycle::restore_deleted(…)` „for a procedure that read it already“ | `restore`, das ein schon gelesenes Dokument annimmt |
| `Work::label_having_read(…)` | `label_having_seen` (oder `label` + `join_within`), Abbildung beim Aufrufer |

Und ein Fall (c), der deine Vermutung nicht stützt: `SessionView::channels_taken_part_in(actor)`
liest „in the kernel's name“, was der Aufrufer (ein Plugin) nicht darf. Hier ist die
Spezialisierung eine Freigabe.

### 4.4 Ergebnis

**Die Vermutung trifft zu, aber nicht flächig.** In der Domäne und im Großteil des Kernels sind
Methoden nach dem Konzept benannt und generisch (80 % der Stichprobe). Die Zuschnitte auf den
Aufrufer **häufen sich an Übergängen**: in den Views (eine `may_…`-Methode pro Verb), im
`CommandContext`, in den Hüllen der Agentenseite (`Situation`, `Turn`), bei Varianten mit festem
Argument (`unread` neben `unread_in`, `restore_deleted` neben `restore`) und in Methodenfamilien
nach Situation (`follow_*`, `announce_*`). Genau dort entsteht für jeden neuen Aufrufer eine
neue Methode.

Ob der Name die Spezialisierung verursacht oder umgekehrt, lässt sich aus dem Code nicht
ablesen. Beides hat dieselbe Wurzel: **Die Methode wurde vom Bedarf eines Aufrufers her
entworfen, nicht vom Konzept her.**

Zwei Einschränkungen:

*   **Rust kennt weder Überladung noch Default-Parameter.** Eine Variante braucht deshalb einen
    eigenen Namen (`label` und `label_having_seen`). Flowman hat 260 Überladungen
    (`evaluate` sechsmal, `describe` zweimal, `withConfig` dreimal); dort verschwinden Varianten
    unter einem Namen. Ein Teil des Unterschieds ist also Sprache.
*   **Methodenfamilien gibt es in beiden Projekten.** Flowman hat `startJob`, `startTarget`,
    `startMapping` …, also eine Variante pro Art. Meine Vermutung aus Teil 1, Flowmans Varianten
    liefen entlang der Art und Caelumoras entlang der Situation, ließ sich automatisch nicht
    sauber belegen. Sie stützt sich nur auf Beispiele.

**Regelkandidat:** *Eine Methode sagt, was sie über ihr Konzept leistet, nicht wozu ein Aufrufer
sie braucht. Braucht nur ein Aufrufer eine Variante, bildet er sie selbst. Eine Variante mit
festem Argument oder vorgeschalteter Abbildung ist keine eigene Methode.* Ausgenommen sind
Freigaben an einer Vertrauensgrenze.

---

## 5. Entwurf zu Z1: ein Begriff für das, was mit einer Entität geht

**Entschieden am 2026-12-19:** Die Begriffe dafür, was mit einer Entität mitgeht, werden zu
einem zusammengelegt. Das revidiert zwei Entscheidungen: Issue 639 hat am 2026-12-05 drei
Beziehungen ausdrücklich gewählt (*liegt in*, *Begleiter*, *liegt dahinter*) und eine einzige
Registrierung verworfen; die Service-Architektur hat am 2026-12-18 (Frage 13) `Companion`,
`ScopedKind<H>` und `Within` als Erweiterungspunkte eines Halters festgelegt. Der Entwurf muss
beide Begründungen beantworten (§5.4).

### 5.1 Was heute dazu gehört

Zehn Begriffe in drei Schichten, dazu eine Namenskollision:

| Schicht | Begriffe | wer implementiert |
|---|---|---|
| Domäne | `Holder` (hält einen Scope), `LiesIn<H>` (die Bedingung, was in einem Halter liegt) | Session, Channel, Projekt |
| Schnittstelle für Plugins | `KeptBehind<T>` (wird beim Purge entfernt), `KeepsBehind` (Marker: Arten, deren `Lifecycle` nach den Plugins gebaut wird) | Plugins und Kernel |
| Kernel intern | `Companion<T>`, `Within<H>`, `ScopedKind`, `ScopedEntities`, `Cascaded`, `ScopeHolders` | Kernel |

Die Kollision: Der assoziierte Typ `Stored::Within` ist „die Art, in der eine Entität liegt“
(bei einem Channel die Session), der Trait `Within<H>` dagegen „was in einem Halter liegt“
(bei einem Projekt seine Sessions). **Derselbe Name zeigt in entgegengesetzte Richtungen.**

Was in den Begriffen tatsächlich verschieden ist:

* **in wessen Namen:** Begleiter und Purge im Namen des Kernels; Inhalte eines Scopes im
  Namen des Aufrufers, soweit er darf, und was übrig bleibt, hält den Halter (`ScopeNotEmpty`);
* **Reihenfolge:** Begleiter werden vor dem Halter gemacht und wiederhergestellt (damit, wer
  über die Gruppe liest, davon hört), Inhalte nach ihm;
* **welche Verben:** Was „dahinter liegt“, kennt nur den Purge.

`Within` und `ScopedKind` haben schon heute dieselben drei Verben mit derselben Bedeutung
(löschen soweit der Aufrufer darf und zählen, was bleibt; wiederherstellen; purgen). Sie
unterscheiden sich nur darin, ob sie den Halter oder seinen Scope bekommen. `Cascaded` ist
`Holder` plus der Zugriff auf seinen `Lifecycle`. `KeepsBehind` gibt es nur wegen der
Reihenfolge, in der der `KernelBuilder` baut.

### 5.2 Vorschlag: ein Begriff in drei Formen

Ein Begriff, **Abhängiges** (`Dependent`): *was von einer Entität abhängt und mit ihr geht*.
Es gibt ihn in drei Formen, weil es drei Verträge wirklich gibt. Jede Form ist ein Typ der
Familie, keine eigene Vokabel, und jede hält ihre Garantie in der Signatur:

```rust
/// What depends on an entity of kind `H` and goes as it is purged, in the kernel's name;
/// a failure leaves the entity's purge begun, for the next purge to retry.
/// The form a plugin implements.
#[async_trait]
pub trait Dependent<H: Stored>: Send + Sync {
    async fn purge(&self, holder: &H) -> StoreResult<()>;
}

/// A dependent made with its entity, which goes and comes back with it as one, in the
/// kernel's name: made and restored before it, deleted right after its mark, purged last.
#[async_trait]
pub(crate) trait DependentPart<H: Stored>: Send + Sync {
    async fn make(&self, holder: &H) -> StoreResult<()>;
    async fn delete(&self, holder: &H, removal: &Removal) -> StoreResult<()>;
    async fn restore(&self, holder: &H, removal: &Removal) -> StoreResult<()>;
    async fn purge(&self, holder: &H) -> StoreResult<()>;
    async fn follow(&self, _had: &H, _holder: &H) -> StoreResult<()> { Ok(()) }
    async fn holds(&self, _holder: &H) -> StoreResult<Vec<Scope>> { Ok(Vec::new()) }
}

/// What lies in the scopes an entity holds: deleted and restored after it, on behalf of the
/// caller and as far as the caller may; what is left keeps the entity. Purged in the
/// kernel's name.
#[async_trait]
pub(crate) trait DependentContent<E>: Send + Sync {
    fn kind(&self) -> EntityKind;
    async fn delete(&self, kernel: &Kernel, ctx: &SecurityContext, scopes: &[Scope],
        removal: &Removal) -> Result<usize, E>;
    async fn restore(&self, kernel: &Kernel, ctx: &SecurityContext, scopes: &[Scope],
        removal: &Removal);
    async fn purge(&self, kernel: &Kernel, scopes: &[Scope]) -> Result<(), E>;
}
```

`DependentPart` ist der heutige `Companion` (dort sind `follow` und `holds` auch schon Defaults).
`Dependent` ist der heutige `KeptBehind`. `DependentContent` legt `Within` und `ScopedKind`
zusammen, die schon heute dieselben drei Verben mit derselben Bedeutung haben. Damit die
Zusammenlegung funktioniert, sind drei Entscheidungen nötig:

* **Es bekommt die Scopes, nicht den Halter**, so wie `ScopedKind` heute. Die Kaskade gibt ihm den
  Scope des Halters und die Scopes, die seine Teile halten (`holds`, beim eigenen Projekt einer
  Session). `SessionsOf` findet die Sessions eines Projekts über `Scope::project()`.
* **Die Fehlerart ist ein Parameter (`E`)**, die des Halters. Das ist heute `Cascaded::Error`
  (`SessionError`, `ChannelError`, `ProjectError`); für die Arten mit Scope reicht
  `From<StoreError>`, das `Cascaded::Error` schon verlangt.
* **`&Kernel` bleibt in der heutigen Form ein Parameter**, weil `SessionsOf` laufende Sessions
  über deren Prozedur löscht; ein `Lifecycle` braucht ihn nicht. In Epic 692 ersetzt ihn der
  Nachweis der Sperre.

**Die Reichweite bleibt, wie sie ist:** Ein Plugin implementiert nur `Dependent`, also nur den
Purge. `DependentPart` bekommt weiterhin keinen Kontext des Aufrufers, denn so ist „im Namen des
Kernels“ heute erzwungen.

**Erwogen und verworfen:** ein Trait mit allen Verben, leeren Defaults und einem Wert für die
Form. Dabei würden zwei Garantien aus der Signatur in die Doku wandern: Plugins könnten Teile und
Inhalte sein, und Teile bekämen den Kontext des Aufrufers. Außerdem nutzten neun der dreizehn
Implementierungen im Produktivcode nur ein Verb von sechs. Das widerspricht „Types over flags“.

**Vorher und nachher:**

| Heute | Danach | Art der Änderung |
|---|---|---|
| `KeptBehind<T>` | `Dependent<T>` | Umbenennung |
| `Companion<T>` | `DependentPart<T>` | Umbenennung |
| `Within<H>`, `ScopedKind` | `DependentContent<E>` | **Zusammenlegung** |
| `ScopedEntities` | entfällt: die Liste der Inhalte des Halters | **entfällt** |
| `Cascaded` | entfällt: `Lifecycle`, Inhalte und Fehlerart werden Parameter der Kaskade | **entfällt** |
| `LiesIn<H>` (Domäne) | `DependsOn<H>`, `dependents_of(holder) -> Filter` | Umbenennung in die Familie |
| `ScopeHolders` | bleibt als Implementierung von `Lifecycle::guarded`, nicht mehr in den Dokumenten | kein Begriff mehr |
| `KeepsBehind` | offen (§5.5) | – |
| `Holder` (Domäne) | bleibt: was einen Scope hält, gehört zum Begriff Scope | – |
| `Stored::Within` | umbenannt, damit die Kollision verschwindet (Name offen) | Umbenennung |

**Ehrlich gezählt:** Aus zehn Namen aus vier Wortfamilien (*companion*, *behind*, *lies
in/within*, *scope/cascade*) werden vier Namen aus einer Familie (`Dependent`, `DependentPart`,
`DependentContent`, `DependsOn`) plus `Holder` und vielleicht `KeepsBehind`. Wirklich
zusammengelegt werden `Within` und `ScopedKind`, zwei Begriffe fallen weg, der Rest wird
umbenannt. Für den Leser bleibt **ein** Begriff mit drei Formen. Die drei Verträge bleiben, weil
sie echt sind.

### 5.3 Abnahmeprobe: jede heutige Implementierung im neuen Schnitt

| Heute | Danach |
|---|---|
| `ParticipantGroups` (Session, Channel, Projekt), `OwnProject` (Session) | `DependentPart` |
| `States` (Agent, Channel), `NotesManager` (Agent, Channel), `MemoryManager` (Agent), `AttachmentManager` (Channel), Inhalte der Artefakte und Orte der Workspaces (`NamedBackends<…>`) | `Dependent` |
| `Lifecycle<Channel>` für Session | `Dependent` |
| `SessionsOf` (Projekt) | `DependentContent<ProjectError>` |
| `Lifecycle<T>` jeder Art mit Scope (Agent, Workspace, Skill, Artefakt, Personality, Vorlage, Bundle) | `DependentContent<E>` für jedes `E: From<StoreError>` |
| Testattrappen `Kept`, `Logged` | wie ihre Vorbilder |
| Testattrappe `Told` (heute `Companion` und `KeptBehind` derselben Art, um die Reihenfolge zu prüfen) | zwei Attrappen, eine `DependentPart`, eine `Dependent` |

Jede Form wird nur mit den Verben implementiert, die sie hat. Leere Defaults gibt es nur dort, wo
sie heute schon bestehen (`follow`, `holds`).

**Der schwierige Fall sind die Channels einer Session.** Heute liegt ein Channel in seiner
Session (`LiesIn<Session> for Channel`) und geht doch als „dahinter liegend“
(`KeptBehind<Session> for Lifecycle<Channel>`). Im neuen Schnitt heißt das: Ein Channel hängt von
seiner Session ab (`DependsOn<Session>`), in der Form, die nur den Purge kennt (`Dependent`).
Beim Löschen der Session ist nichts zu tun, weil man einen Channel nur über seine Session
erreicht. Das ist dieselbe Aussage wie heute, aber mit einem Wort statt zwei.

### 5.4 Die Gründe von Issue 639 und Frage 13

| Grund | Antwort |
|---|---|
| 639: drei Verträge (in wessen Namen, was ein Fehlschlag heißt, Reihenfolge) | Bleiben erhalten, als drei Formen eines Begriffs, jede Garantie in ihrer Signatur. |
| 639: eine Registrierung bräuchte späte Bindung, „for nothing that needs it“ | Unberührt: Der Entwurf legt Begriffe zusammen, nicht die Registrierung. `keeps_behind` bleibt (dann: `depends_on`). |
| 639: Die Kaskade gehört nicht in `Lifecycle` (Zyklus zwischen Sessions und Projekten) | Unberührt: `Lifecycle` führt `Dependent` und `DependentPart` aus, die Prozedur des Halters `DependentContent`. |
| 692, Frage 13: `Companion`, `ScopedKind<H>` und `Within` als Erweiterungspunkte eines Halters | Werden zwei: `DependentPart` und `DependentContent`. `KeptBehind` steht dort als Teil der Entitäten-Bibliothek, nicht als Erweiterungspunkt, und wird dort `Dependent`. |

Zwei Dinge habe ich in der Service-Architektur nicht gefunden: was aus der Ablehnung eines Halters
wird, wenn etwas übrig bleibt (`ScopeNotEmpty` kommt dort nicht vor, und Inhalte sollen „whole or
not at all“ gehen), und wie ein Service künftig etwas hinter der Art eines anderen registriert.
Beides betrifft die Formen nicht, wohl aber die Doku von `DependentContent` und das Schicksal
von `KeepsBehind`.

### 5.5 Kosten, offene Punkte, Zeitpunkt

* **Reihenfolge beim Purge** ist Teil des Vertrags und bleibt, wie `Lifecycle::purge_with` und
  `holder::purge` sie heute festschreiben: der Purge wird begonnen, dann `Dependent`, dann
  `DependentContent`, dann `DependentPart`, zuletzt das Dokument.
* **`KeepsBehind`** gibt es nur, weil der `KernelBuilder` die `Lifecycle`s von Agenten und
  Channels erst nach den Plugins baut. Ob der Marker in Epic 692 entfällt, hängt davon ab, wie ein
  Service dort etwas hinter einer fremden Art registriert (siehe oben).
* **Issue 662** (Teilnahme pro Ort, offen) ändert `ParticipantGroups`. Beides berührt dieselbe
  Stelle und sollte nacheinander, nicht parallel geschehen.
* **Umfang:** etwa 170 Stellen in rund 50 Dateien (ohne die 29 von `Stored::Within`), dazu ARCHITECTURE.md, SECURITY.md und
  PATTERNS.md. Fast alles sind Umbenennungen; die eigentliche Arbeit ist die Zusammenlegung von
  `Within` und `ScopedKind` in `procedure/holder.rs`, `procedure/project.rs` und `scoped.rs`.
* **Zeitpunkt:** am besten **in Epic 692**, bevor `Companion`, `ScopedKind<H>` und `Within` als
  Erweiterungspunkte in die APIs der Services geschrieben werden; sonst geschieht die Arbeit
  zweimal. Dafür wäre Frage 13 der Service-Architektur anzupassen. Die reinen Umbenennungen
  gingen auch vorher, am heutigen Kernel.
* **Name:** `Dependent` empfehle ich, weil er die Richtung sagt (es hängt ab und geht mit) und aus
  Datenbanken vertraut ist. `Part` wäre kürzer, kollidiert aber mit `KeptPart` und `ChainPart`.

---

## 6. Fragen an dich

1.  **Begriffe der Service-Architektur:** Sie führt etwa zehn neue Begriffe ein (Microkernel,
    Service, Interface, API, Step, Orchestrator, Circle, Role, Reach, Client) und ersetzt einige.
    Ist dir dieser Zuwachs recht, oder sollen wir dort schon Begriffe zusammenlegen, bevor sie
    sich im Code festsetzen (z. B. Interface/API, Role/Reach, Step/Building block)?
2.  **Reihenfolge:** Mit den offenen Issues 661 und 662 (Z5, Z6) und mit Z4 (abgeleitete und
    doppelte Methoden der Agentenseite) anfangen?
3.  **Beziehungen einer Entität (Z1):** entschieden am 2026-12-19, zusammenlegen (§5). Offen
    ist, ob Z1 als Änderung von Frage 13 in Epic 692 eingeht und welcher Name es wird.
4.  **Regelkandidat aus §4.4:** So übernehmen? Und soll „Nothing without a user“ ausdrücklich
    sagen, dass ein Test kein Nutzer ist (37 öffentliche Methoden ruft nur ein Test)?
