# Regelvorschläge (Schritt 2)

Grundlage: [Teil 1](stilvergleich-flowman-caelumora.md) und [Teil 2](caelumora-konzepte.md).
Betroffen sind die Dokumente, die vor jeder Arbeit gelesen werden: `AGENTS.md`,
`docs/CODING-GUIDELINES.md`, `docs/PATTERNS.md` und `.claude/agents/reviewer.md`. Die Dokumente
zu einzelnen Themen bleiben, wie sie sind.

**Umfang heute:** ≈ 27.000 Tokens (AGENTS 6.400, CODING-GUIDELINES 14.400, PATTERNS 5.200,
reviewer 1.000), dazu ≈ 55 Issue-Verweise und ≈ 37-mal „but“ oder „except“. **Ziel:** ≤ 16.000
Tokens, ohne eine Regel zu verlieren, die nicht ein Werkzeug prüft oder ein anderes Dokument
festhält.

Die Regeltexte unten sind Entwürfe auf Englisch, so knapp formuliert, wie sie später im
Regelwerk stehen sollen.

## 0. Konflikte mit Regeln, die bleiben

Drei Stellen, an denen die neuen Regeln mit bestehenden kollidieren. Sie sind in den Entwürfen
unten aufgelöst:

1.  **N3 gegen „extend the owner“.** AGENTS.md verlangt: „When a caller needs something an
    owner does not offer, extend the owner rather than computing it at the caller“, außerdem
    „do not expose internals that make callers rebuild logic“ und „No repeated logic … before
    the second use“. Wörtlich genommen erzeugen diese Regeln die spezialisierten Methoden. Die
    Grenze ziehe ich so: **Der Eigentümer bietet an, was über sein Konzept gilt**, also Regeln,
    Prüfungen und Ableitungen, die überall gleich ausfallen müssen. **Der Aufrufer setzt
    zusammen, was nur sein Fall braucht**: ein festes Argument, eine Auswahl unter
    Alternativen, eine Abbildung vorweg. Kommt ein zweiter Aufrufer mit demselben Bedarf, wird
    die Methode des Eigentümers allgemeiner. Eine zweite, spezielle Methode kommt nicht dazu.
2.  **N4 gegen meinen Vorschlag Z4.** Mein erster Entwurf wollte, dass `Situation` und `Turn`
    die `WorkRuntime` herausgeben, statt ihre Methoden weiterzureichen. Das war falsch: Wer eine
    `Situation` bekommt (Komponenten, Prompt-Teile, Tools), bekäme damit `admit_tool_call`,
    `commit_staged` und `create_content`. **Die weitergereichte Teilmenge ist dort die Liste der
    Freigaben.** N4 sagt das jetzt ausdrücklich; Z4 in Teil 2 ist korrigiert.
3.  **N3 gegen schon entschiedene Namen.** `Locked` und `Acting` (Service-Architektur, Frage 14,
    vom 2026-12-18) und mein eigenes `DependsOn` sind Partizipien oder Präpositionen.
    `_for`, `_named` und `Filter::said_by` sind Konventionen für Methoden und nicht betroffen.
    Vorschlag: N3 gilt für **neue** Typnamen. Bestehende werden umbenannt, wenn ihr Code ohnehin
    angefasst wird, also vor allem in Epic 692. Für `Locked`, `Acting` und `DependsOn` frage ich
    dich unten.

---

## A. Neue oder geschärfte Regeln

**N1 Code sagt, was gilt.** *Ersetzt:* den Issue-Teil von „What goes where“, und `reason`
mit Issue-Nummer in `#[expect(…)]`.

> Comments and doc comments say what holds. No issue numbers, no history ("was", "no longer",
> "now"), no callers ("used by …"). A reason is given where the code would look wrong without
> it, as the reason itself. History belongs to issues and git. An `#[expect(…, reason)]` states
> the reason, not an issue.

In `docs/` gilt weiter: Ein Issue wird nur verlinkt, wo eine Regel sonst willkürlich wirkte.

**N2 Form der Doc-Kommentare.** *Ersetzt:* „Document parameters, return values and potential
errors“ (das Javadoc-Gerüst aus der Vorlage vom Juni) und „mirror the comment frequency“.

> First sentence: what it is or does, standing alone. Then only what the signature does not
> say: preconditions, invariants, order, errors. One statement per sentence, main clause
> first. No asides between dashes (` - … -`); a list instead of a chain of semicolons. A doc
> comment longer than its code is a sign the concept is not clear.

Vorher und nachher, am Beispiel `Tool::accesses`:

> *Heute:* What a call with `arguments` reads and writes (issue 667): no call of a turn's step
> runs before an earlier one it conflicts with has ended. By default what the tool's
> description declares (`OperationDescription::accesses`); a tool that knows more of the call -
> the file it writes - says better.
>
> *Neu:* What a call with `arguments` reads and writes. A call waits for every earlier call of
> its step it conflicts with. Default: what the description declares
> (`OperationDescription::accesses`); a tool that knows more from the arguments overrides it.

Dieselbe Form gilt für das Regelwerk selbst (siehe B).

**N3 Namen nach dem Konzept.** *Fasst zusammen:* „Concepts are named“ und „A clear and
consistent public API“, ohne deren Klauseln zu verlieren.

> One concept, one name: its type in the code, its word in the documents. The same name for the
> same concept in several modules is fine; one name for two concepts is not. A changed meaning
> renames everywhere, in the same change. A method says what it does to its concept, not what a
> caller needs it for. The owner offers what holds of its concept (rules, checks, derivations
> that must agree everywhere); the caller composes what only its case needs (a fixed argument,
> a choice, a mapping in front). A second caller with the same need makes the owner's method
> more general, not a second one. A new type name is a noun of a thing or a role
> (`ChannelView`, `Lifecycle`), not a participle or preposition (`KeptBehind`, `LiesIn`); enum
> variants may name states (`Deleted`). No name found for a new concept: it is probably none.

Ausnahme ist eine Freigabe an einer Vertrauensgrenze (N4).

**N4 Erreichbarkeit wird entschieden.** *Neu*, verallgemeinert „The actor's runtime is its
interface“.

> Reachability is decided, not given. At a trust boundary (a runtime, the views, the API of a
> plugin or a library) the API is the list of grants: each method one grant, nothing handed out
> that reaches past it. A layer that passes on a subset of another's methods is drawing that
> boundary, not repeating code. Inside a boundary a broad, stable API is fine. What can be
> derived from data already granted is derived by the domain, not granted again.

**N5 Konzepte brauchen einen Grund.** *Geht auf in:* „Existing cuts are not fixed“ und „Few
generic types“.

> A new concept needs a reason: what it protects (a trust boundary, concurrency, persistence)
> or opens (an extension point). Otherwise it is a method or a value of an existing one.
> Before adding one, check whether two existing ones merge. A rule that needs an exception
> ("but …") signals a cut that is wrong: question the cut before writing the exception.

**N6 Ein Test ist kein Nutzer.** *Ergänzt:* „Nothing without a user“ (entschieden
2026-12-19).

> A test is no user. A public method only tests call either belongs to its concept's API
> (generic, what a reader of the type expects there) and stays, or serves tests alone and moves
> to the type's testing block.

Für die 37 Methoden, die heute nur Tests aufrufen, wird je einzeln entschieden, welcher Fall
vorliegt (ein Issue in Schritt 4).

**N8 Das Regelwerk wächst nicht von selbst.** *Ergänzt:* „Corrections become rules“, das heute
nur hinzufügt.

> A new rule replaces, sharpens or merges an existing one where it can. The rulebook (AGENTS.md,
> CODING-GUIDELINES.md, PATTERNS.md) has a budget; a change that exceeds it removes as much as
> it adds.

Dazu ein Skript `scripts/rules-size.sh` im Pre-commit-Hook, das das Budget prüft (in Tokens,
geschätzt als Zeichen/4). Ein zweites Skript prüft N1 auf den Zeilen, die eine Änderung
hinzufügt: keine `issue N` in Kommentaren. So arbeitet auch `wrapping.sh`, deshalb schlagen die
heutigen 5.460 Verweise nicht an.

**N9 Testnamen.** *Schärft:* „Naming: use descriptive names“.

> A test's name is the statement it checks, in at most about ten words.

**N10 Viele Methoden sind ein Indiz.** *Schärft:* „A large type orchestrates its parts“
(entschieden 2026-12-19: keine harte Grenze, Maß ist die Zahl der Methoden).

> A type with more than about 25 methods is looked at: groups of methods on data of their own
> are parts to cut out; methods that differ in a kind, a flag or a fixed argument are one
> generic method. A type whose methods all serve one concept stays as it is. The number is a
> pointer, not a limit.

Gemessen über die inhärenten Methoden im Produktivcode (627 Typen): Median 2, 90 % haben
höchstens 12, 97 % höchstens 24. Mehr als 25 haben etwa 20 Typen, darunter `ChannelLoop` (98),
`Followed` im Terminal (57), `ChannelView` (50), `AgentMachine` (40), `KernelBuilder` (38),
`ParticipantView` (36), `UserActor` (36), `SessionLoop` (33), `Kernel` (32), `SessionView` (31).
(`Filter` mit 38 ist eine Summe über alle Arten und gehört nicht dazu.) Die Dateigröße als Maß
entfällt. Ein Skript `scripts/type-size.sh` listet die Typen über der Schwelle, die eine Änderung
berührt; der Reviewer liest die Liste, der Hook bricht nichts ab.

**N7 Werkzeuge prüfen, Regeln verweisen.** *Neu*, als Regel für das Regelwerk.

> A rule a tool checks is stated in one line, with the tool; the tool's message gives the
> details. Rules are terse, one statement each, without examples that the code shows anyway.

---

## B. Kürzungen

| # | Was | Wie | grob gespart |
|---|---|---|---:|
| K1 | Die Regeln, die Werkzeuge prüfen (Imports, Blöcke der Imports, Tupel-Bindungen, Umbruch, rustfmt und Zeilenbreite, Lints, lange Funktionen) | ein Abschnitt „Checked by tools“, eine Zeile je Regel mit ihrem Skript; die Hintergründe zu rustfmt und den Lints entfallen. Was kein Werkzeug prüft, bleibt als Regel: ob Werte einer Tupel-Bindung zusammengehören, die Lücken von `unreachable_pub`, `expect` statt `allow`, das Umbrechen von Makros von Hand | 4.000 |
| K2 | Issue-Verweise in den Regeln | streichen, außer wo eine Regel sonst willkürlich wirkte | 600 |
| K3 | PATTERNS-Einträge, die eine Regel aus AGENTS oder CODING wiederholen: *Generic over kinds*, *Services are held*, *Types over flags*, *Tests assert outcomes* | streichen; die Tabelle „Where to start“ verweist auf die Regel | 700 |
| K4 | Doppelungen PATTERNS/CODING: *Manager* und *Spec* gegenüber „A module's manager“, *Loop* gegenüber „Running objects“ | an einer Stelle; PATTERNS behält den Satz der Regel, CODING das Nötige dazu | 1.200 |
| K5 | „Running objects and their entities“ (≈ 1.500 Tokens, viele Ausnahmen) | in N4 und drei Regeln für Loops verdichten | 900 |
| K6 | AGENTS: Workflow, Findings (die Geschichte zu Issue 616/690), Branches, Fork, Abschnitt zur IDE | auf die Regeln verdichten, ohne Beispielgeschichten | 2.000 |
| K7 | Testing (≈ 2.800 Tokens) | die Regeln behalten, mit den Namen der Helfer (`TestKernel`, `make_*`, `testing`-Module); Begründungen und Aufzählungen kürzen | 1.200 |
| K8 | „Rules for every change“ | bleibt die Liste der am häufigsten verfehlten Regeln, eine Zeile je Regel; alles von Werkzeugen Geprüfte als ein Punkt | 800 |
| K9 | Fehler, Logging, Async | knapper fassen, Inhalt unverändert | 800 |
| K10 | `ARCHITECTURE.md` (≈ 15.000 Tokens): *Crates* 3.400, *Managers and controllers* 2.800, *Principles* 1.400 | wird die Karte: je Crate eine Zeile mit Verweis auf CRATES.md; je Konzept zwei, drei Sätze mit Verweis auf das Dokument zum Thema (STORAGE, CHANNELS, SECURITY, PLUGINS). Was nur hier steht, wird dorthin verschoben, nicht gestrichen. *Managers and controllers* wird die eine Stelle für Manager, Controller und Procedure; „A module's manager“ in CODING und die Einträge in PATTERNS verweisen darauf (K4) | 7.000 |

Zusammen etwa 19.000 von 42.000 Tokens (mit `ARCHITECTURE.md`). Die Zahl der Regeln sinkt vor
allem durch K3 und K4 (Doppelungen) und durch K1 (aus acht Abschnitten wird einer). Wiederholen
will ich hier nur die Liste „Rules for every change“, weil sie als Checkliste dient.

**Damit keine Regel verloren geht,** führe ich in Schritt 3 eine Liste mit einer Zeile je
bestehender Regel. Jede ist dort als behalten, zusammengelegt mit, von einem Werkzeug geprüft oder
gestrichen (mit Grund) markiert. Verweise auf Abschnitte (`CODING-GUIDELINES.md#…`), die aus
`docs/` und `reviewer.md` kommen, werden mitgezogen.

**Bewusst nicht jetzt:** Die Einträge, die Epic 692 umbaut (die Tabelle *Layers*, *Procedure*,
*Building block*, *Manager*/*Controller*), kürze ich nur sprachlich. Ihren Inhalt ändert 692
ohnehin: Step, Orchestrator, Role.

---

## C. Was bleibt

* Das Ziel („least complexity“), die Grundsätze zu Schnitt, Eigentum, Wiederholung, Umbau
  und Interface-first.
* Der Ablauf der Arbeit (lesen, planen, Interface vorlegen, Selbstreview, Reviewer-Agent,
  Schritte einzeln committen).
* Alle Werkzeuge und Prüfskripte.
* Die Regeln zu Fehlern, Sicherheit, Logging und Tests im Inhalt.

---

## D. Fragen an dich

1.  **N2** (Form der Doc-Kommentare) wie im Beispiel? Das ist die Änderung des Sprachduktus.
2.  **N3 und entschiedene Namen:** Gilt N3 nur für neue Typnamen, mit Umbenennung, wenn der Code
    ohnehin angefasst wird? Und sollen `Locked`, `Acting` (Frage 14 von Epic 692) und
    `DependsOn` (Z1) bleiben oder anders heißen?
3.  **Wo offene Punkte stehen, wenn Issue-Nummern aus dem Code verschwinden (N1):** Heute nennen
    die `reason` der `#[expect(clippy::too_many_lines)]` ihr Issue, und PATTERNS-Einträge sagen
    „Not kept yet … (issue N)“. Mein Vorschlag: `reason` sagt, was zu vereinfachen ist; „Not kept
    yet“ bleibt in PATTERNS (das ist `docs/`, dort sind Links erlaubt); `TODO` bleibt verboten.
4.  **Entry point (Z3):** streichen? Epic 692 ersetzt den Begriff ohnehin durch den Aufrufer
    eines Orchestrators.
5.  **Budget (N8):** höchstens 23.000 Tokens für AGENTS, CODING-GUIDELINES, PATTERNS,
    ARCHITECTURE und `reviewer.md` zusammen (heute ≈ 42.000)?

Entschieden: N6 (Methoden nur für Tests einzeln prüfen), N10 (Zahl der Methoden statt
Dateigröße, keine harte Grenze), K10 (ARCHITECTURE straffen).

**Zu Schritt 4:** Laut `issues/README.md` werden neue Issues auf `main` angelegt und sofort
gepusht, damit die Nummern stimmen. Das mache ich erst, wenn du es ausdrücklich freigibst. Der
Branch `rules-revision` wird nicht gepusht.
