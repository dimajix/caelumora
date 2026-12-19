# Ledger of the rules (step 3)

Every normative statement of the five rulebook files as they stand in `HEAD` (AGENTS.md,
docs/CODING-GUIDELINES.md, docs/PATTERNS.md, docs/ARCHITECTURE.md, .claude/agents/reviewer.md),
and where it is in the working tree. The proposals are those of
[regelvorschlaege.md](regelvorschlaege.md).

Fates: **kept** (same or another rulebook file, section named), **merged** (into the rule named),
**tool** (a script or lint checks it and the new text names the tool), **moved** (a subject
document in `docs/` states it, found by grep, `file:line`), **dropped-intended** (dropped by the
proposal named: K1 to K10, N1 to N10, D4 for Entry point, or as pure rationale, example or
history under N7), **LOST** (stated nowhere now and not covered by a proposal), **CHANGED** (the
new wording changes what the rule says beyond what the proposals intend). A rule only implied by
another counts as LOST. Every LOST and CHANGED row names the grep term that found nothing, or the
text that contradicts it. "(minor)" marks a LOST rule of small effect.

Abbreviations in *Where*: AG = AGENTS.md, CG = CODING-GUIDELINES.md, PA = PATTERNS.md,
AR = ARCHITECTURE.md, RV = reviewer.md; "Rules" = CG "Rules for every change", "Tools" = CG
"Checked by tools".

## AGENTS.md

| Rule (short) | Fate | Where |
|---|---|---|
| [Intro] How code is written is in CG; the rest in docs/ by the table | kept | AG intro, Documentation |
| [Goal] Least complexity; every change leaves the code better | kept | AG The goal |
| [Goal] Minimise complexity, not effort: diff size, files, time never the argument | kept | AG The goal |
| [Goal] Say what a solution costs; choose by what the code looks like afterwards | kept | AG The goal |
| [Goal] Done when the code reads as designed with the change in mind | kept | AG The goal |
| [Documentation] Start with AR and PA; read the subject's document first; the table | kept | AG Documentation |
| [Issues] Issues live in the repository, one file each, fields, reasoning, options, decision | kept | AG Issues |
| [Issues] INDEX.md and OPEN.md made by `issues/generate.sh`, never by hand | kept | AG Issues |
| [Issues] Work an issue covers starts from its file | kept | AG Issues |
| [Issues] File is the one place of status; resolved description never rewritten, History; numbers never reused | kept | AG Issues |
| [Interface first] Public methods, signatures, one-line doc each, before the maintainer before any body | kept | AG The interface comes first |
| [Interface first] One concept, one sentence without "and also"; else the concept is not clear | merged | AG The interface comes first ("describable in one sentence") |
| [Interface first] Similar methods differing by kind or flag hide a generic method | kept | AG The interface comes first |
| [Interface first] ... "or a missing concept" hides behind them | LOST | grep "missing concept": none (minor) |
| [Interface first] Methods on fields or prefixes of their own belong to several types | kept | AG The interface comes first |
| [Pattern] Find the closest thing, name it in the plan, build alike (construction, naming, configuration, errors, place) | kept | AG Follow the pattern |
| [Pattern] Example: commands like tools, `…Provider` facet and an executor that has permissions checked | dropped-intended | N7 example, K2 issues; content in PA Component and facet |
| [Pattern] Pattern does not fit: propose changing it for all uses, never a variant beside it | kept | AG Follow the pattern |
| [Pattern] Two implementations differing without reason are aligned | kept | AG Follow the pattern |
| [Pattern] A deliberate difference states its reason | kept | AG Follow the pattern |
| [Cuts] Ownership, crates and names may be questioned when a simpler design shows | kept | AG Existing cuts are not fixed |
| [Cuts] Change fits only by bending: restructuring proposed first, as architecture decision with cost | kept | AG Existing cuts are not fixed |
| [Cuts] Awkward glue means something sits on the wrong object | kept | AG Existing cuts are not fixed |
| [Cuts] Simpler means fewer: concepts, special cases, pass-through parameters, ways | kept | AG Concepts need a reason |
| [Named] One concept, one name: type in code, word in documents | kept | AG Names follow concepts |
| [Named] A concept that exists only as a convention or a sequence of calls gets a name | LOST | grep "sequence of calls", "only as a convention": none |
| [Named] Changed meaning renames everywhere in the same change | kept | AG Names follow concepts |
| [Named] New name only for a new concept; what is measured on an existing scale takes its type (`Classification`, `Visibility`) | LOST | grep "scale", "measured on": none in the rulebook |
| [Owner] Every crate, module, type described in one sentence; a module's is its first doc sentence | kept | AG One owner per concern |
| [Owner] A change whose description needs "and also" puts something on the wrong object | LOST | grep "description of a change": none; self-review asks only about types and modules |
| [Owner] Data, rules and checks of one subject live together, not where the callers are | kept | AG One owner per concern |
| [Owner] Which crate owns what (domain, security, store, kernel, api, agents, rest-server) | kept | AR Crates (table), linked from AG |
| [Owner] A caller needing what an owner lacks extends the owner | merged | AG Methods are generic, callers specialise (N3, conflict 0.1) |
| [Large type] Groups of methods on data of their own are parts, each owning its data, even with one user | kept | AG A large type orchestrates its parts |
| [Large type] The orchestrator builds the parts, hands each what it needs, decides the order | kept | AG A large type orchestrates its parts |
| [Large type] Parts can be combined by several orchestrators (`Moving`) | dropped-intended | N7 example |
| [Large type] A part is cut by its data, not its code | kept | AG A large type orchestrates its parts |
| [Large type] A would-be part that needs the orchestrator's other parts at every method stays in the orchestrator | LOST | grep "other parts handed": none |
| [Large type] Touchstone: a part testable alone is well cut; one whose test needs the whole is not | kept | AG A large type orchestrates its parts |
| [Large type] A part tested alone is offered by a module of its own whose tests use what it offers | LOST | grep "module of its own, whose": none |
| [Large type] Cutting an existing type is an architecture decision | kept | AG A large type orchestrates its parts |
| [Few types] A type or trait needs a responsibility; bundling parameters, wrapping a call, one call site belong to an existing type | kept | AG Few generic types |
| [Few types] A `…Spec` is no bundle: the entity as asked for; a new optional part changes no caller | kept | AG Few generic types; CG A module's manager |
| [Few types] Before a trait or a family of types, check whether an existing one or one generic type does | merged | AG Few generic types ("check whether an existing one generalises") |
| [Few types] Before a parameter, field or facet, check whether an existing one is meant for it | kept | AG Few generic types |
| [Few types] A narrower interface already composed beats a more powerful one needing wiring | LOST | grep "narrower interface": none |
| [API] Same concept same name everywhere; `…_id`, `load_…`, `…Provider` | kept | AG Names follow concepts |
| [API] Similar things are made, configured and fail alike | kept | AG Methods are generic, callers specialise |
| [API] Visible only what is used from outside, `pub(crate)`, `pub(super)` by default | kept | AG Reachability is decided; CG Tools (`unreachable_pub`) |
| [API] Do not expose internals that make callers rebuild the owner's logic | merged | AG Methods are generic / Reachability is decided (N3, N4, conflict 0.1) |
| [Repeated] Resembling code moves to one place before the second use | kept | AG No repeated logic |
| [User] No parameter, option, method or trait without a caller today | kept | AG Nothing without a user |
| [User] A generic mechanism is welcome, a setting nobody sets is not | LOST | grep "generic mechanism": none (minor) |
| [User] Code a change leaves unused is deleted by it | kept | AG Nothing without a user |
| [Rebuild] A preparing refactoring is a step of its own without behaviour change | kept | AG Restructure, then extend, or rebuild |
| [Rebuild] Code that no longer carries what is asked is rebuilt rather than renovated, given a clear improvement | kept | AG Restructure, then extend, or rebuild |
| [Rebuild] A rebuild may change behaviour and fixes the faults it finds | kept | AG Restructure, then extend, or rebuild |
| [Rebuild] Architecture decision, prototype in `work/`, reviewed steps naming behaviour changed, held by tests | kept | AG Restructure, then extend, or rebuild |
| [Rebuild] No step rebuilds a fault for a later one to fix | LOST | grep "for a later one": none |
| [Workflow 1] Read CG in full even if known; then PA, subject documents, INDEX.md | kept | AG Workflow 1 |
| [Workflow 2] Analyse where it belongs, closest pattern; bending means restructuring first | kept | AG Workflow 2 |
| [Workflow 2] A narrow request showing a missing general capability gets the general mechanism | kept | AG Workflow 2 (example dropped, N7) |
| [Workflow 3] Plan names the PA entry per piece (none: architecture question), interfaces, files, tests | kept | AG Workflow 3 |
| [Workflow 3] A plan changing a public interface or raising an architecture question waits for the maintainer | kept | AG Workflow 3 |
| [Workflow 4] Implement completely, tests included, findings handled | kept | AG Workflow 4 |
| [Workflow 4] "nothing else beside it": no change unrelated to the work | LOST | grep "nothing else beside": none |
| [Workflow 5] Update subject document, AR or README where a concept, rule or fit changes; details in doc comments | kept | AG Workflow 5 |
| [Workflow 5] Check a factual claim against code or data before writing it into a document or issue | kept | AG Workflow 5 |
| [Workflow 6] Self-review questions: simpler, needed, complexity grown, one sentence, pattern, checklist | kept | AG Workflow 6 |
| [Workflow 6] Did a touched type get a method that does not fit its sentence | merged | AG Workflow 6 ("still be described in one sentence") |
| [Workflow 6] Review by an agent that has not seen the work, told issue, pattern, interface | kept | AG Workflow 6 |
| [Workflow 6] Reviewer's findings in the change fixed unless architecture; around it as own findings | kept | AG Workflow 6 |
| [Workflow 6] The reviewer's questions are answered or passed on to the maintainer | LOST | grep "questions are answered", "passed on": none |
| [Workflow 7] All tests and `cargo clippy --workspace --all-targets` pass | kept | AG Workflow 7 |
| [Workflow 8] Issue status updated, dated History entry | kept | AG Workflow 8 |
| [Workflow 9] Report in the working tree: changes, simplified, fixed, findings, data to delete, what was not verified; wait | kept | AG Workflow 9 |
| [Decisions] Architecture questions discussed before implemented (where, who owns, context, types, interfaces) | kept | AG Decisions |
| [Decisions] Options with trade-offs, a recommendation, wait | kept | AG Decisions |
| [Decisions] Assess the maintainer's proposals honestly | kept | AG Decisions |
| [Decisions] Check issues and documents, SECURITY.md included, for decisions; say where a proposal conflicts | kept | AG Decisions |
| [Decisions] A rule in the way of a clean solution: name rule and problem | kept | AG Decisions |
| [Findings] What is not clean is fixed in the current work, by its size | kept | AG Findings |
| [Findings] Small fix goes into the change, no commit of its own | kept | AG Findings |
| [Findings] Refactoring around: own commit, no behaviour change, before the change; a fault in its own commit with a test | kept | AG Findings |
| [Findings] Architecture question or larger subject: summary *Findings* with `file:line`, what, refactoring | kept | AG Findings |
| [Findings] The maintainer decides: a step before, an issue, or nothing | LOST | grep "an issue of its own, or nothing": none (minor) |
| [Findings] In between, ask; summary lists *Fixed along the way* | kept | AG Findings |
| [Findings] A rare case: how it arises (actions, order) and how likely | kept | AG Findings |
| [Findings] Ask why the rules let it arise | merged | AG Findings ("answered by sharpening a rule") |
| [Findings] Rules few, simple, general, independent; none restates or presupposes another | kept | AG Findings |
| [Findings] A harmful rare case is answered by a sharper rule, not a check built around it | kept | AG Findings |
| [Findings] Example of issues 616 and 690 | dropped-intended | K6 |
| [Findings] Where the rules still let a harmful case through, they are questioned again | LOST | grep "questioned again": none (minor) |
| [Findings] A rule is a check of its own, `require_…`, on the type whose data it reads, doc comment states the rule | kept | AG Findings |
| [Findings] ... the rule's doc comment says "and why it holds" | LOST | grep "why it holds": none; N1 asks a reason only where code would look wrong (minor) |
| [Findings] Document and test only where no simpler rule prevents the case and it does no harm | kept | AG Findings |
| [Corrections] An undocumented correction becomes a rule in the subject's document, same work, not agent memory | kept | AG The rulebook |
| [Corrections] A rule missed twice is checked by a tool (lint, test, hook), proposed as a finding | kept | AG The rulebook |
| [Branches] A branch per work from current `main`, named, with issue number | kept | AG Branches and commits |
| [Branches] Already on a branch for the same work: keep using it | LOST | grep "keep using": none |
| [Branches] On `main` only what the maintainer asks there and opening a new issue | kept | AG Branches and commits |
| [Branches] A new issue in a commit of its own, pushed at once | moved | issues/README.md:78 (outside docs/, linked from AG) |
| [Branches] Changing an existing issue belongs to the work on it, on its branch | kept | AG Branches and commits |
| [Branches] Where the maintainer may expect `main`, confirm the target branch before committing | LOST | grep "target branch": none |
| [Commits] Step by step: report each step, commit after acceptance, one commit per step, then the next | kept | AG Branches and commits |
| [Commits] Otherwise commit only when asked; push only when asked, or a new issue | kept | AG Branches and commits |
| [Commits] Message: subject, blank line, body | kept | AG Branches and commits |
| [Commits] `git remote -v`, use the remote's actual name | kept | AG Branches and commits |
| [Commits] Check `git branch -r --contains`; a pushed commit is not rewritten without approval | kept | AG Branches and commits |
| [Merge] Merge only after the maintainer agreed | kept | AG Branches and commits |
| [Merge] When the work is done, ask whether the branch is to be merged | LOST | grep "ask whether", "should be merged": none (minor) |
| [Merge] `git fetch`, `git merge --ff-only @{upstream}` on main, then merge | kept | AG Branches and commits |
| [Merge] Resolve conflicts keeping both intents, or ask | kept | AG Branches and commits |
| [Merge] After a resolved conflict, tests and clippy again before reporting | kept | AG Branches and commits |
| [Fork] Larger work may go to a fork, which inherits plan and decisions | kept | AG Larger work in a fork |
| [Fork] At most one step, same rules; reports changed, verified and not, fixed, found | kept | AG Larger work in a fork |
| [Fork] Its diff is read as own work before anything builds on it | kept | AG Larger work in a fork |
| [Fork] Review, record and report stay with the caller; a fork has seen the work, so it is no reviewer | kept | AG Larger work in a fork |
| [Editing] Markdown within 100 characters; `scripts/wrapping.sh`; the hook refuses | tool | AG Editing; CG Tools (`wrapping.sh`) |
| [Editing] Rewrap by script one paragraph of prose at a time, never list, table, code block; read the diff | kept | AG Editing and shell safety |
| [Editing] Never rewrap across files | LOST | grep "across files": none (minor) |
| [Editing] A change of a few words by hand | kept | AG Editing and shell safety |
| [Editing] A rename across the repository leaves `issues/` alone | kept | AG Editing and shell safety |
| [Editing] Never `pkill -f` a pattern of the current command line; kill the exact PID | kept | AG Editing and shell safety |
| [Editing] IDE rename by `rename_refactoring` at the declaration, check `git diff --stat`, `cargo check`, fix names in text by hand | kept | AG Editing and shell safety |
| [Editing] `get_file_problems`, `get_symbol_info` used; `analyze_calls`, `build_project` not | kept | AG Editing and shell safety |

## docs/CODING-GUIDELINES.md

| Rule (short) | Fate | Where |
|---|---|---|
| [Intro] Rules of one subject live with it (SECURITY, COMPONENTS) | kept | CG intro |
| [Rules] Import by name, call by module, never a longer path, also for one use or in a test | tool | Rules 1st item; Tools (`absolute_paths`); CG Imports |
| [Rules] `mod`, then `pub use`, then one import block; a function's imports at its start | tool | Tools (`import-blocks.sh`) |
| [Rules] A tuple `let` only for values that belong together, on one line of 100 | tool | Tools (`tuple-bindings.sh`); belonging: Tools "What no tool checks" |
| [Rules] Every module begins with `//!` naming its responsibility | kept | Rules |
| [Rules] No `unwrap()`/`expect()` in production code | kept | Rules; Tools (lints) |
| [Rules] A trait method answers a specific error type, never `anyhow`, but the named few | kept | Rules |
| [Rules] An error in a turn ends the turn (`StepEnd::Failed`) | kept | Rules |
| [Rules] Error messages name what failed, no secrets or paths, but startup configuration | kept | Rules |
| [Rules] Log through `tracing`, never `log` or `println!`; content at `trace!`; credentials never | kept | Rules; CG Logging; Tools (`print_stdout`) |
| [Rules] REST handlers return `Result<_, ApiError>`; no bare status; web UI compatible | kept | Rules |
| [Rules] A type takes its services when made | kept | Rules |
| [Rules] Access questions by `AccessQuestions::may`, acts by `Enforcement::require` first, frontends never ask the policy; plugin rules | kept | Rules |
| [Rules] A library links api, domain, libraries, never kernel, security, store (dev-dependency allowed); registers, asks, reads | kept | Rules; Tools (`library-deps.sh`) |
| [Rules] A new act in someone's name comes with its security suite test; a plugin's in its own tests | kept | Rules |
| [Rules] Tests use what the code offers; test-only code in `testing` or a guarded `impl` | kept | Rules; CG Testing |
| [Rules] Stored change without compatibility code; summary names data to delete | kept | Rules |
| [Rules] Prose wraps at 100, no line starts with a dash | tool | Tools (`wrapping.sh`) |
| [Rules] A list condition is a `Filter` constructor, but `LiesIn` | kept | Rules; CG Conditions |
| [Rules] Manager or controller takes a channel by coordinates or document; a loop acts on no other resource | kept | Rules; CG Running objects |
| [Rules] A guarded structural change is a procedure | kept | Rules |
| [Rules] An attribute conflicting only with its own writes is kept apart by revision, but a session's | kept | AR Managers and controllers (last paragraph); PA Procedure |
| [Rules] Building blocks know nothing of locking and enforce themselves; no procedure announces or carries out another | kept | AR Managers and controllers; PA Building block, Procedure |
| [Rules] Rust laid out by rustfmt; what it leaves broken by hand within 100 | tool | Tools (`cargo fmt --all --check`, `code-width.sh`); hand-breaking in "What no tool checks" |
| [Rules] Clippy stays silent | tool | Tools |
| [Comments] `///` on public APIs | kept | CG Comments, Doc comments |
| [Comments] Document parameters, return values, potential errors | dropped-intended | N2 |
| [Comments] `//` explains why where the code does not show it | kept | CG Comments, Plain comments |
| [Comments] Module docs: first sentence one responsibility; details follow | kept | CG Comments, Module docs |
| [Comments] A change after which the sentence fails is a finding; missing sentence added when changed anyway; mechanical changes do not count | kept | CG Comments, Module docs |
| [Comments] Mirror the comment frequency and style of the module | dropped-intended | N2 |
| [Comments] Comments wrap at 100 in Rust and TypeScript; older ones rewrapped when changed anyway | kept | CG Comments, Wrapping |
| [Comments] Markdown in docs/, issues/, AGENTS.md, .claude/agents/ wraps at 100; headings, tables, code, links, field lines exempt | kept | CG Comments, Wrapping; Tools |
| [Comments] No line of prose starts with a dash; wrap so the dash ends the line before | kept | CG Comments, Wrapping; Tools |
| [Comments] How a list is told apart (blank line, heading, `.`, `:`, `?`, `!`, bold; item at the marker) | tool | `wrapping.sh` header; Tools |
| [Comments] `wrapping.sh` counts characters, links one word, checks changed lines, the hook passes the files | tool | Tools (`wrapping.sh`) |
| [Comments] Wrapping is checked neither by hand nor with another tool | kept | CG Tools intro (K1: one sentence for every tool of the table) |
| [rustfmt] Laid out by rustfmt with `rustfmt.toml`, `cargo fmt --all`; the hook refuses | tool | Tools |
| [rustfmt] Code is not laid out by hand | tool | Tools (`cargo fmt --all --check`) |
| [rustfmt] Lines rustfmt lays out longer itself stay (literals, test heads, return types, `let … else`) | tool | Tools (`code-width.sh` asks rustfmt whose a line is) |
| [rustfmt] Unparseable macros and unfittable literal statements broken by hand as rustfmt would | kept | CG Tools, What no tool checks |
| [rustfmt] The closure-around-`matches!` case: break inside the block | kept | CG Tools, What no tool checks |
| [rustfmt] `code-width.sh` checks the width; the hook passes the files | tool | Tools |
| [rustfmt] `.git-blame-ignore-revs`, `git config blame.ignoreRevsFile` | dropped-intended | K1 (background of rustfmt) |
| [Clippy] Clippy silent; the hook refuses once `core.hooksPath` is set | tool | Tools (and its intro) |
| [Clippy] A lint wrong for a case gets `#[expect(clippy::…, reason)]` on the item | kept | CG Tools, What no tool checks |
| [Clippy] `expect` rather than `allow`, noticed once the lint stops | tool | Tools (lints line: `expect` with a reason instead of `allow`) |
| [Lints] `[workspace.lints]` list: `absolute_paths` (2 segments), unwrap/expect, print, allow attributes, `unreachable_pub`, `unused_dependencies` | tool | Tools (lints line) |
| [Lints] `dbg_macro` and `todo`: no debugging output or unfinished code | tool | Tools (lints line) |
| [Lints] `clippy.toml` allows unwrapping and printing in tests | tool | Tools (lints line, "outside tests"); `clippy.toml` |
| [Lints] Test code outside `#[cfg(test)]` declares itself by `#![expect(…, reason = "test code: …")]` | kept | CG Tools, What no tool checks |
| [Lints] `unreachable_pub` misses `pub` in a public module used only in its crate and `pub(crate)` used only in its module | kept | CG Tools, What no tool checks |
| [Lints] Crate-private trait with public blanket impl: `pub` in a `pub(crate)` module | kept | CG Tools, What no tool checks |
| [Lints] What of it is used outside is re-exported where it is used (`procedure::SessionAt`) | CHANGED | now "re-exported there": reads as the private module, not the place of use (minor) |
| [Lints] Not a sealed trait with exceptions of the lints (for this case) | CHANGED | now "No sealed traits.": a general ban (stricter) |
| [Long fns] A new or growing function is split, not given an `expect` | kept | CG Tools, What no tool checks |
| [Long fns] Older ones carry `#[expect(clippy::too_many_lines, reason)]`; the list only shortens | kept | CG Tools, What no tool checks |
| [Long fns] The `reason` names the issue | dropped-intended | N1, D3 (now names what is to be simplified) |
| [Long fns] The expectation fires unfulfilled once shorter and is then removed | tool | clippy `unfulfilled_lint_expectations`; Tools (lints line) |
| [Long fns] `cognitive_complexity` is not on | dropped-intended | K1 (background of the lints) |
| [Where] docs/ explain concepts, owners, rules, fit; name a type where a reader needs it | kept | CG What goes where |
| [Where] A document says what holds, not how it came to be | kept | CG What goes where |
| [Where] A document is read before every work, so every line costs | dropped-intended | rationale; the rulebook's own version in AG The rulebook |
| [Where] Doc comments hold the detail and change with the code | kept | CG What goes where |
| [Where] Issues hold how something came to be | kept | CG What goes where |
| [Where] A document links an issue only where a rule would look arbitrary | kept | CG What goes where |
| [Where] Subject document for concept, rule, fit; otherwise doc comments only | kept | CG What goes where |
| [Where] A rule only a document states is moved, not dropped, when shortened | kept | AG The rulebook |
| [Imports] Imported with `use` and written by name, also for a single use | tool | Tools (`absolute_paths`); CG Imports |
| [Imports] What one function or block uses may be imported there | kept | CG Imports |
| [Imports] Two segments: fn or macro by crate or module; type by kind-naming module; two items of one name; thiserror derive | kept | CG Imports |
| [Imports] With `std::fs` and `tokio::fs`, std's is renamed | kept | CG Imports (`use std::fs as std_fs;` beside tokio's `fs`) |
| [Imports] Other modules of one name are renamed by where they come from, alike | LOST | grep "renamed by where": none (minor) |
| [Imports] Longer path only where no import serves (`$crate::…`) | kept | CG Imports; Tools |
| [Imports] `mod`, `pub use` block, one private block that rustfmt sorts; also in `mod tests` | tool | Tools (`import-blocks.sh`); CG Imports |
| [Imports] Imports not grouped by origin | kept | CG Imports |
| [Imports] A function's or block's imports in one block at its start; none after code | tool | Tools (`import-blocks.sh`) |
| [Crates] Domain change keeps the kernel compatible | kept | CG Crates and interfaces |
| [Crates] REST API change keeps the web UI compatible | kept | CG Crates and interfaces |
| [Crates] New component kind registered in `ComponentRegistry`, a library's through `LibraryComponents` | kept | CG Crates and interfaces |
| [Crates] New crate takes version, edition, license and lints from the workspace | kept | CG Crates and interfaces |
| [Crates] Dependencies once in `[workspace.dependencies]` with version, `default-features`, shared features | kept | CG Crates and interfaces |
| [Crates] A crate names it `workspace = true`, adds own features and `optional` | kept | CG Crates and interfaces |
| [Crates] Versions raised there, monthly | kept | CG Crates and interfaces |
| [Crates] A crate declares only what it uses, in every build | tool | Tools (lints line: no unused dependency) |
| [Crates] A dependency only a feature uses is optional, part of it | kept | CG Crates and interfaces (said of any crate; `unused_dependencies` holds every crate to it) |
| [Crates] Stored data need not stay readable; no aliases, no old readers; summary names deletion | kept | CG Crates and interfaces; Rules |
| [Manager] A manager is the one owner of a kind's lifecycle | kept | AR Managers and controllers |
| [Manager] `ProjectManager` and `SessionManager` hold the lifecycles procedures carry the change out by (`session_lifecycle`, `lifecycle`) | LOST | grep "SessionManager": no hit in docs/ or AG |
| [Manager] `Lifecycle<T>` is complete: stores, announces, asks ahead, guards holder, removes kept behind, companions | kept | AR Managers and controllers |
| [Manager] The manager adds only its kind's own and orders none of it by hand | kept | AR Managers and controllers; PA Manager |
| [Manager] What runs is no manager's: the `SessionRegister` makes and deletes nothing | kept | AR Managers and controllers |
| [Manager] In `manager.rs`, exported from `mod.rs`, imported by the module's path | kept | CG A module's manager |
| [Manager] `mod.rs` holds description, error type, what parts share, exports | kept | CG A module's manager |
| [Manager] Test helpers for other modules are its `testing.rs` | kept | CG A module's manager |
| [Manager] Own `NotFound(id)` by a hand-written `From<StoreError>`; other kinds' and by-name stay the store's | kept | CG A module's manager |
| [Manager] Verbs without the kind; a register's `start` | kept | CG A module's manager |
| [Manager] A lifecycle holding objects is procedures': a type per verb in `procedure`, carried out by the executor | kept | CG A module's manager; AR (procedures) |
| [Manager] Procedures carry out by the manager's `Lifecycle`, which knows nothing of holding | merged | PA Building block; AR Managers ("Lifecycle does what goes with a document unconditionally") |
| [Manager] A holder goes with what lies in it, companions, kept behind, by one cascade (`procedure::holder`) | kept | AR Managers and controllers |
| [Manager] The manager keeps what makes the kind, the register what runs | kept | AR Managers and controllers |
| [Manager] Verbs by id answer missing and invisible alike: `delete`/`purge` false, `restore` `NotFound` | kept | CG A module's manager |
| [Manager] This holds for whoever offers a lifecycle, a session for its channels too (`procedure::channel::Delete`) | LOST | grep "whoever offers": none; the rule now stands in the manager's section only (minor) |
| [Manager] Exception: channel whose mark is gone fails with `ChannelNotFound` so the list step is undone | kept | CG A module's manager |
| [Manager] How REST answers it | moved | REST-SERVER.md#errors |
| [Spec] What a caller chooses is a `…Spec` in `spec.rs`; never id, owner, access, times; free text validated on making | kept | CG A module's manager |
| [Spec] Required parts to `new`, others public fields; a new optional part changes no caller | kept | CG A module's manager |
| [Spec] With required parts no `Default`; without, only `Default` | kept | CG A module's manager |
| [Tuples] Two values to a few callers inside module or crate, not a public API, return a tuple | CHANGED | now "a few places nearby": the bound "inside its module or crate, not a public API" is gone (looser) |
| [Tuples] A type is worth it once the value has a meaning of its own (methods, travels, stored, more than two, swappable) | kept | CG Small return values |
| [Tuples] Exception: several new documents for one caller to store (`SessionTemplate::build`) | kept | CG Small return values |
| [Tuples] A tuple on the spot binds what belongs together (one kind one role, one thing, cloned into a closure) | kept | CG Small return values |
| [Tuples] It stays on one line of at most 100 characters | tool | Tools (`tuple-bindings.sh`) |
| [Tuples] Values that merely begin at the same place get a `let` each | kept | CG Small return values |
| [Tuples] A binding that does not fit one line gets a `let` each | tool | Tools (`tuple-bindings.sh`) |
| [Tuples] `let … else` is not covered | tool | `tuple-bindings.sh` header (leaves it alone) |
| [Tuples] Whether values belong together is the reviewer's | kept | CG Tools, What no tool checks |
| [States] Fields valid only in some combinations become an `enum` | kept | CG States are types |
| [States] A switching `bool` becomes two functions or an `enum` | kept | CG States are types |
| [Match] A multiplexing `match`: whoever writes or meets one weighs a type or trait per case | CHANGED | now "Each case becomes a type or a trait implementation" (stricter) |
| [Match] A command is an object found by its set, as a tool by its executor | kept | CG A match is no multiplexer |
| [Match] A `match` handling every state variant in one respect is no multiplexer | kept | CG A match is no multiplexer |
| [Name] `Name` compares regardless of case and whitespace, checked when made | kept | CG A name is a `Name` |
| [Name] A name looked up as a key is a `Name` (entity, participant) | kept | CG A name is a `Name` |
| [Name] A name only shown stays a `String` | kept | CG A name is a `Name` |
| [Filter] A list condition is a `Filter` constructor beside the kind's fields, named after what meets it | kept | CG Conditions |
| [Filter] Never a function of the entity's type "or of a value's" | LOST | grep "of a value's": none (minor) |
| [Filter] A plugin's conditions by an extension trait on `Filter<KindField>` | kept | CG Conditions |
| [Filter] A condition composed for one caller stays at the caller | kept | CG Conditions |
| [Filter] All kinds share `Filter`'s names, so a name says what it is about (`lying_within` beside `within`) | LOST | grep "lying_within": only a list in STORAGE.md:395, no rule |
| [Filter] A one-entity predicate stays with the entity; the condition's doc names it; a test holds both | kept | CG Conditions |
| [Filter] What lies in a holder is `LiesIn::lying_in` | kept | CG Conditions |
| [Filter] Said by the scope, or by a `Filter` constructor for a kind placed by a value (`in_project`) | moved | CHANNELS.md:62 (what lies in a holder) |
| [Running] The domain derives (entity method or constructor; contexts in security), never the kernel | kept | CG Running objects |
| [Running] A loop's getters return owned values | kept | CG Running objects |
| [Running] Getters only for attributes callers need often; everything else from the snapshot | LOST | grep "from its snapshot": none |
| [Running] The snapshot is an `Arc`, not a `Guard`, as a controller's `load()` | kept | CG Running objects; CG Asynchronous code |
| [Running] The entity above through the parent, never a forwarder | kept | CG Running objects |
| [Running] What holds when the parent is missing is the caller's to decide | LOST | grep "parent is missing": none |
| [Running] An actor reaches its channel through its runtime | kept | CG Running objects |
| [Running] The runtime reads the channel from its controller; asks the running channel only what it alone answers | kept | CG Running objects |
| [Running] The session's workspace through its `WorkspaceController`, writer and reader as handed | moved | WORKSPACE.md:70-76 |
| [Running] `None` or a refusal while built or gone; the caller decides | kept | CG Running objects |
| [Running] `ChannelLoop`'s public API is the frontends' and a plugin command's for its issuer, not an actor's | kept | CG Running objects |
| [Running] What an actor needs and lacks is added to its runtime | kept | CG Running objects |
| [Running] `ParticipantRuntime::channel_loop` stays `pub(crate)` | kept | CG Running objects |
| [Running] Managers take a channel by coordinates or document, never a view or loop | kept | CG Running objects |
| [Running] Whoever holds the live documents hands them over | kept | CG Running objects |
| [Running] By handing them over it decided the caller reads the channel; the manager asks what is its own | LOST | grep "asks what is its own", "decided, in reaching": none |
| [Running] A loop holds no forwarder to a workspace or manager | kept | CG Running objects ("acts on no other resource") |
| [Running] `channel()`/`session()` documents, `…_loop()` running objects, `load_…` loading | kept | CG Running objects |
| [Running] On the agent side `channel`/`session` are readers | kept | CG Running objects |
| [Running] Found by id, `_named`, `_for`; never `_by_id`/`_by_name` | kept | CG Running objects |
| [Services] Services taken when made, kept as `Arc<dyn Trait>` | kept | CG Services are held |
| [Services] None fetched through the kernel at every use, none in a global | kept | CG Services are held |
| [Services] Services never change while the process runs, so a held one cannot go stale | LOST | grep "go stale", "never change while": none (minor) |
| [Services] Holds what it uses, not the kernel; a small context of exactly those | kept | CG Services are held |
| [Services] A scoped runtime does not hand out the kernel behind it | kept | CG Services are held; AG Reachability is decided |
| [Services] A procedure alone is handed the `Kernel`; its undo holds what it touches | kept | CG Services are held |
| [Services] But an undo that is itself such an action holds the kernel (`record_creation`) | CHANGED | exception dropped, rule now absolute; grep "record_creation": none |
| [Services] A type asking both policies holds `Policies` | kept | CG Services are held |
| [Services] Made with `&Policies`; a function asking both takes `&Policies`; lenders lend `policies()` beside the single accessors | LOST | grep "&Policies", "policies()": no rule in docs/ |
| [Services] A kernel component takes each policy from its context; a library's holds none | kept | CG Services are held |
| [Services] No service passed beside the object holding it | kept | CG Services are held |
| [Services] Accessors lend; a keeper clones with `Arc::clone` | kept | CG Services are held |
| [Services] A check reads as its question; a type asked often in someone's name holds that name | kept | CG Services are held |
| [Clone] `Arc::clone(&value)`, not `.clone()` | tool | Tools (`clone_on_ref_ptr`) |
| [Clone] A clone only where an owner is needed | kept | CG Services are held |
| [Clone] `Arc<Concrete>` into `Arc<dyn>` names its type | kept | CG Services are held |
| [Types] `anyhow` where errors are gathered within an act or at a task's top, not at others' boundary | kept | CG Types |
| [Types] `thiserror` for domain types | kept | CG Types |
| [Types] Trait methods answer a specific type, the contract; context becomes a variant | kept | CG Types |
| [Types] A plugin answers in the kernel's types | kept | CG Types |
| [Types] Named exceptions (`Plugin::register`, `Library::register`, `SeedSection::seed`, `Actor::run`, `LibraryBuilder`) | kept | CG Types |
| [Types] No `unwrap`/`expect`; use `?` | kept | Rules; Tools |
| [Messages] Configuration errors name component id, kind, parameter (`ComponentError::Build`) | kept | CG Messages |
| [Messages] Remote errors name the redacted endpoint and the cause chain | kept | CG Messages |
| [Messages] `ModelError` names endpoint, model and the backend's own explanation | LOST | grep "ModelError": none |
| [Messages] No secret values or file paths, since users may see them | kept | CG Messages |
| [Messages] Exception: startup errors of config, seed, prompt-variant and workflow files name the file | CHANGED | now "configuration and seed files" only: prompt variants and workflows dropped (narrower) |
| [Users see] The definer decides in one function (api, kernel, agents, terminal) | kept | CG What users see |
| [Users see] Each looks through the chain for an error written to be read | kept | CG What users see |
| [Users see] Own judgement first, the API's for the rest | kept | CG What users see |
| [Users see] In one walk, so the outermost showable error is shown; the terminal before the kernel's | LOST | grep "outermost": only REST-SERVER.md:304, about REST (minor) |
| [Users see] Anything else stays in the log | kept | CG What users see |
| [Users see] A new user-facing type is added to its definer's function; a plugin's never | kept | CG What users see |
| [Rollback] A failed act is rolled back in the kernel's name; the caller gets the error | kept | CG Rolling back |
| [Rollback] `Compensation`, undone last first by the executor | kept | CG Rolling back |
| [Rollback] A part kept or undone whole uses `all_or_nothing` | kept | CG Rolling back |
| [Rollback] Elsewhere `roll_back_…` | kept | CG Rolling back |
| [Rollback] No transaction: what cannot be set back is logged and stays | kept | CG Rolling back |
| [Rollback] Exception: who is let go stays let go | kept | CG Rolling back |
| [Turn] An error in a turn: logged, discarded, `TurnGivenUp` `Failed`, back to `Idle` | kept | CG Errors in a turn |
| [Turn] A step ends with its error; nothing escapes the run | kept | CG Errors in a turn |
| [Turn] Moderators forward `TurnGivenUp` to the users, whose actors pass it to the UI | LOST | grep "TurnGivenUp" in CHANNELS.md: none (minor) |
| [Turn] A model is told a fixed text of the kernel's about a turn given up, never the failure's message | kept | CG Errors in a turn; AGENT-TURN.md:436-440 |
| [Turn] What a model is told of a failed tool call is the `ToolExecutor`'s | CHANGED | new sentence covers both and cites TOOLS.md#results, which says a failed call gives "the error's own text" (TOOLS.md:334-335) |
| [REST] Handlers return `Result<_, ApiError>`; no bare status; problem details | kept | Rules; CG REST errors |
| [REST] Errors pass with `?`; `From<…> for ApiError` per variant; a new variant answered there, not in handlers | kept | CG REST errors; REST-SERVER.md:271 |
| [REST] A refusal carries `Refused` as `#[source]`; exception `CommandError::PermissionDenied` | kept | CG REST errors |
| [REST] `ApiError::internal` logs the chain, shows what `user_message` allows | kept | CG REST errors |
| [REST] Extractors from `crate::error` | kept | CG REST errors |
| [Async] Caelumora makes heavy use of async | dropped-intended | K9 (description, not a rule) |
| [Async] Prefer `tokio` primitives | kept | CG Asynchronous code |
| [Async] No `arc_swap::Guard` across an `await`, also inside `Option` or tuple | kept | CG Asynchronous code; clippy `await-holding-invalid-types` |
| [Async] `#[async_trait]` where object-safe or the code around uses it | kept | CG Asynchronous code |
| [Async] "Many internal traits use `BoxStream`" | CHANGED | now "streams as `BoxStream`": a description became a rule (minor) |
| [Logging] Every crate logs through `tracing`, never `println!` | kept | CG Logging; Tools (print lints) |
| [Logging] Never through the `log` crate | LOST | grep "`log`": only `git log` in RV; no lint checks it |
| [Logging] Records of dependencies using `log` are forwarded into `tracing` | LOST | grep "forwarded into": none (minor) |
| [Logging] Only the programs install a subscriber, by `caelumora_logging::init` | kept | CG Logging |
| [Logging] `caelumora-logging` is the only crate depending on `tracing-subscriber` | LOST | grep "tracing-subscriber": none |
| [Logging] `RUST_LOG` selects; `logging` sets format and file | kept | CG Logging |
| [Logging] REST server logs to stderr, the TUI to `tui.log` | moved | CONFIGURATION.md:84 (default column) |
| [Levels] `error!` only for failures that abort an act | kept | CG Logging |
| [Levels] `warn!` degraded but continuing | kept | CG Logging |
| [Levels] `info!` lifecycle transitions | kept | CG Logging |
| [Levels] What happens once per message or store access is `debug!` at most; per chunk `trace!` | CHANGED | now "`debug!` per event, at most once per message or store access": reads as a frequency cap, not a level cap |
| [Content] Text, prompts, tool arguments only at `trace!` | kept | CG Logging |
| [Content] At `debug!` and above ids, kinds, sizes | kept | CG Logging |
| [Content] Credentials, tokens, cookies never | kept | CG Logging |
| [Correlation] Ids on spans, not in messages | kept | CG Logging |
| [Correlation] Spans on an envelope carry `span_id`, `event_id`, `correlation_id`, `span_depth` | kept | CG Logging |
| [Correlation] The `request` span carries the `span_id` of the envelopes it started | LOST | grep "span_id": only CG, without it (minor) |
| [Correlation] `envelope` and `turn` spans; an idle agent in `agent` | kept | CG Logging |
| [Testing] A test needing an internal shows a wrong cut: a finding, no widening | kept | CG Testing |
| [Testing] Unit tests in `#[cfg(test)] mod tests` at the bottom | kept | CG Testing |
| [Testing] Shared fixtures in the `testing` module of what they build, never loose in `lib.rs` or beside the code | kept | CG Testing; Rules |
| [Testing] Visibility of a `testing` module by who uses it | kept | CG Testing |
| [Testing] Actor tests in `channel/tests/`, agents' in `channel_tests/` | kept | CG Testing |
| [Testing] Test-only methods in a guarded `impl` block with a doc comment, in the nearest reaching `testing` module, else after the type | kept | CG Testing |
| [Testing] No method of the type's own `impl` is guarded for tests | kept | CG Testing |
| [Testing] Documents from the domain's makers, writing what differs | kept | CG Testing |
| [Testing] Only an empty message is `Message::new(classification)` | kept | CG Testing |
| [Testing] Stand-ins build messages as what they stand in for; what they answer with is a document like any other | kept | CG Testing |
| [Testing] A history by hand has a named context, never `EventContext::default()` | kept | CG Testing |
| [Testing] Store fixtures `caelumora_store::testing`, policies `caelumora_security::testing` | kept | CG Testing |
| [Testing] `TestKernel` with defaults, naming what differs; `try_build()` | kept | CG Testing |
| [Testing] Only `caelumora-app` calls `KernelBuilder::new`; configuration tests through `from_config` | kept | CG Testing |
| [Testing] `test_kernel()` and `owned_kernel(rules)` are shared | kept | CG Testing |
| [Testing] Sessions made as the kernel does: `create_session`, `persist` | kept | CG Testing |
| [Testing] `bare_session` for tests of the stores and of domain derivations, and where a document is stored alone, which says why | CHANGED | now "for tests whose subject is the document itself, and says why": two cases merged into one, "says why" now for all |
| [Testing] Outside the kernel crate sessions start only by the kernel's helpers | kept | CG Testing |
| [Testing] Kernel tests with agents run scripted agents | kept | CG Testing |
| [Testing] A test of what an agent does runs the agents' library | moved | PLUGINS.md:61 |
| [Testing] An actor put straight into a channel or before a moderator is a `StandIn` | kept | CG Testing |
| [Testing] No other test implements `Actor`, unless it must, and names it so | kept | CG Testing |
| [Testing] `#[tokio::test]` for async | kept | CG Testing |
| [Testing] Descriptive names | dropped-intended | N9 (replaced) |
| [Testing] Assertions with messages | kept | CG Testing |
| [Testing] Integration tests in `tests/`, or `examples/` where they document | kept | CG Testing |

## docs/PATTERNS.md

| Rule (short) | Fate | Where |
|---|---|---|
| [Intro] Read before every design | kept | PA intro; AG Workflow 1 |
| [Intro] A plan names the entry each piece follows; none is an architecture question | kept | PA intro |
| [Intro] Rules with reasons and exceptions stay in the linked documents | merged | PA intro ("the document holds") |
| [Intro] Entry and document differ: the document holds, the entry is corrected | kept | PA intro |
| [Intro] An entry not kept yet says so and names its issue | CHANGED | now "says so": "names its issue" dropped, though D3 keeps the link in PA |
| [Where to start] The table | kept | PA Where to start |
| [Layers] Each layer uses what its row names, through what that offers | kept | PA Layers |
| [Layers] Frontends row | kept | PA Layers |
| [Layers] Views row | kept | PA Layers |
| [Layers] Entry points row | dropped-intended | D4; "who makes a procedure has the executor carry it out" under the table |
| [Layers] Entry points never carry out a structural change by the building blocks | merged | Rules ("is a procedure"); PA Procedure |
| [Layers] Procedures row | kept | PA Layers |
| [Layers] Running objects row | kept | PA Layers |
| [Layers] Managers and controllers row | kept | PA Layers |
| [Layers] Stores row | kept | PA Layers |
| [Layers] Agent side row (`library-deps.sh`) | kept | PA Layers; Tools |
| [Entity and store] Entity in `EntityStore`, state in `StateStore`; checked once in the store | kept | PA Entity and store |
| [One writer] One writer; store first, announce after; revision, retry on outdated | kept | PA One writer |
| [Announces] The method that changes announces | kept | PA Whoever changes announces |
| [Announces] An announcement need not carry what changed | moved | STORAGE.md:1053 |
| [Manager] Owner of the lifecycle, carried out by its `Lifecycle` | kept | PA Manager |
| [Manager] Holding changes make each verb a procedure; a holder's by the cascade | kept | PA Manager; AR Managers (`procedure::holder`) |
| [Manager] Not: kind in verbs, attributes by manager, lifecycle past it, by hand, a register in it | kept | PA Manager |
| [Manager] The writers the memory's and notes' managers keep are no register | moved | STORAGE.md:984-992 |
| [Deleting] Deleting takes an entity out everywhere; restoring is a new event | kept | PA Deleting is an event |
| [Controller] One writer of attributes, live or stored | kept | PA Controller |
| [Controller] Every setter enforces, stores, takes over, announces | kept | PA Controller |
| [Controller] Shared ones only to readers of their document | kept | PA Controller |
| [Controller] A plugin's kind's by its plugin's manager; a session's and channel's by procedures or loop | moved | STORAGE.md:905-919 |
| [Controller] Memory and notes: a commit of their own, kept per document, handed out unchecked, the store asks | moved | STORAGE.md:984-992 |
| [Controller] Not: asking about other objects (the procedure's) | kept | PA Controller |
| [Controller] But companions follow (`Companion::follow`) and `ParticipantGroups::removing` | moved | STORAGE.md:965-971 |
| [Controller] Not: a frontend keeping one beyond its act | kept | PA Controller |
| [State controller] One writer of a channel's or user's state, running or not; asks no permission | kept | PA State controller |
| [One holder] Every fact has one holder; others read or project | kept | PA One holder per fact |
| [Spec] `…Spec`: required parts to `new`, rest public fields | kept | PA Spec |
| [Records] Digests, mentions, recipients, what a newcomer got are fixed and stored | kept | PA Records are not recomputed |
| [Stage] A turn stages notes and memory and commits with the turn | kept | PA Stage, then commit |
| [Stage] Every other writer acts as it is called | kept | PA Stage, then commit |
| [Loop] A loop orchestrates what runs, calls and follows its controller | kept | PA Loop |
| [Reconciled] Stored while stopped, reconciled at start by one function | kept | PA Reconciled as it starts |
| [Follower] Follows announcements; by a procedure or by reading anew; lost ones followed whole | kept | PA Follower |
| [One instance] A session in one instance; agents and users in several | kept | PA One instance per session |
| [One instance] Every design keeps several instances possible | kept | PA One instance per session ("Not: state that holds only while one process serves everything") |
| [Procedure] Guarded structural change; locks top-down; checks; building blocks; `Compensation`; `InSession` | kept | PA Procedure |
| [Procedure] Not: starting a session to change it, nesting, attribute changes but a session's | kept | PA Procedure |
| [Entry point] The whole entry | dropped-intended | D4 |
| [Building block] Enforces itself, knows nothing of locks or other objects | kept | PA Building block |
| [Building block] Exceptions: `Lifecycle` companions and holder guard; `Writing` companions; `ParticipantGroups::removing` | merged | PA Building block ("but for what goes with its document unconditionally"); details STORAGE.md:965-971, CHANNELS.md:41-50 |
| [View] Read through the views, each edge asking; `EntityView` alike | kept | PA View |
| [Events] Bus lossy, made up by reading; the record replayed per thread | kept | PA Two kinds of events |
| [Refusals] Invisible answered like missing | kept | PA Refusals do not reveal |
| [Enforces] Who acts enforces; procedure across objects; the store asks every read and write | kept | PA Who acts enforces |
| [Ask ahead] The procedure asks ahead, the object again | kept | PA Ask ahead, ask again |
| [Offering] Offering asks `may`, the act asks again by `require` | kept | PA Offering is not permitting; SECURITY.md:575, 615 (`may_*`, `require_*`) |
| [Whose name] Every act in the name of who acts; the kernel for its own acts and consequences | kept | PA In whose name |
| [Library] Kernel enforces; a library is trusted for its honesty, designed as across a process boundary | kept | PA Kernel and library |
| [Component] Components wired by type; a facet; permissions checked by the executors | kept | PA Component and facet |
| [Component] `FunctionProvider`: a library's among a session's commands, only if its kind needs no other component | moved | PLUGINS.md:208-213 |
| [System service] Decides by its manager and the policies; reader and writer per work | kept | PA System service |
| [Plugin] By `may`, `EntityView`, extension traits, the kernel's error types; not named in the kernel | kept | PA A plugin extends |
| [Alike] Users and agents alike but principal; another difference states its reason | kept | PA Users and agents alike |
| [Steps] Steps read and bring data; only the machine writes, after every move | kept | PA Steps read, the machine writes |
| [Steps] A signal is an input decided on the state; the machine keeps `Doing`, standing derived | moved | AGENT-TURN.md:12-18, 46-55 |
| [Generic over kinds] The whole entry | dropped-intended | K3 (AG No repeated logic, Few generic types) |
| [Services are held] The whole entry | dropped-intended | K3 (CG Services are held) |
| [Services are held] A component is handed a narrow context, not its actor's runtime; an actor its own channel, not the session | LOST | grep "narrow context", "not its actor's runtime": none; no CG rule says it |
| [Types over flags] The whole entry | dropped-intended | K3 (CG States are types, multiplexer, `Name`, `Filter`) |
| [Optional capability] A trait of its own reached by an accessor `None` by default | kept | PA Optional capability |
| [Tests assert outcomes] The whole entry | dropped-intended | K3 (CG Testing) |

## docs/ARCHITECTURE.md

| Rule (short) | Fate | Where |
|---|---|---|
| [Crates] A Rust workspace with a web UI; dependencies drawn in CRATES.md | kept | AR Crates |
| [Crates] Domain holds data and rules over its values, decides nothing in anyone's name, runs nothing | kept | AR Crates |
| [Crates] Security: what it holds; stores and kernel decide by it; a library does not link it | kept | AR Crates; Tools (`library-deps.sh`) |
| [Crates] Store: one checked interface, opened from a backend; a plugin brings a backend; a library does not link it | kept | AR Crates; STORAGE.md |
| [Crates] Kernel: where everything runs; `Kernel` built once by `KernelBuilder` | kept | AR Crates |
| [Crates] A channel and an actor run with a runtime; an actor reaches its channel through it alone | kept | CG Running objects; CHANNELS.md "The channel and actor runtime" |
| [Crates] API: what a library is given; depends on the domain alone; a library links it, never the kernel | kept | AR Crates; CG Rules; CRATES.md:118 |
| [Crates] Agents: one owner of an agent's state in a channel; the essential library; `ProgramLibrary` | kept | AR Crates; PLUGINS.md:184-186 |
| [Crates] REST API wire depends on the domain alone, read without the server | kept | AR Crates; CRATES.md:118 |
| [Crates] REST server maps and decides nothing; its building blocks public, routes a `Router` to nest | kept | AR Crates; REST-SERVER.md:54, PLUGINS.md:139 |
| [Crates] App: composition root, API under `/api`, web UI from the binary | kept | AR Crates |
| [Crates] Per crate of plugins and libraries: what it brings | moved | CRATES.md (every crate named), PLUGINS.md:158-170, TOOLS.md, MEMORY.md, STORAGE.md (`HomeStore`, `JsonFileStore`, Postgres with `sqlx`) |
| [Crates] The API holds the models' facets, though a plugin serves them | moved | PLUGINS.md, COMPONENTS.md (`caelumora_api::model`) |
| [Crates] The REST server answers the domain's type where that is the wire | moved | REST-SERVER.md:27 |
| [Crates] `caelumora-store-home` is built on the JSON store | moved | STORAGE.md:180-182 |
| [Crates] The model clients make every call in the name of whoever asked, as the kernel holds it then | LOST | grep "make every call", "in their name" in CONFIGURATION, PLUGINS, COMPONENTS: none |
| [Crates] A model is no part of the kernel: a plugin's service | moved | PLUGINS.md:13-16 |
| [Crates] The programs offer a local model where the configuration names none | moved | CONFIGURATION.md:91 (default column) |
| [Crates] The agents keep the facet `ExternalAgent` and name no protocol | kept | AR Agents that run elsewhere |
| [Crates] `caelumora-functions` links neither the agents nor the kernel | moved | TOOLS.md:151; COMPONENTS.md:455 |
| [Crates] The TUI is drawn in the whole window or line by line for a screen reader (`Screen`) | LOST | grep "screen reader", "Screen": none (minor, descriptive) |
| [Crates] Logging installs the subscriber; the others only emit | kept | AR Crates; CG Logging |
| [Plugins] A plugin is a crate linked in, not loaded at run time | kept | AR Plugins |
| [Plugins] What it registers with the `KernelBuilder` | moved | PLUGINS.md "What a plugin is" |
| [Plugins] `RestPlugin` routes behind the same login | moved | PLUGINS.md:139-140; REST-SERVER.md:57 |
| [Plugins] A plugin's kind is an `EntityView`; extensions on `Views` and `ChannelView` | kept | PA A plugin extends; CG Rules |
| [Plugins] Which plugins are in is the program's choice | moved | PLUGINS.md:17-20 |
| [Plugins] The programs name the defaults the kernel leaves open; the kernel knows none | moved | PLUGINS.md:38-39; CONFIGURATION.md:91 |
| [Plugins] A plugin is one crate; with a library, layers by Cargo features, not crates | kept | AR Crates (table); PLUGINS.md:46-58 |
| [Plugins] Order in which the plugins came | dropped-intended | K10 (history) |
| [Plugins] A library registers as a plugin does, with a builder offering nothing of the kernel | kept | AR Plugins |
| [Plugins] The agents are the essential library | kept | AR Crates; PLUGINS.md:192 |
| [Plugins] Libraries build on the agents' but functions; facet-defining libraries are built on in turn | moved | PLUGINS.md:346; TOOLS.md:151 |
| [Plugins] A system service: manager with the kernel's policies, views, reader and writer | kept | AR Plugins |
| [Plugins] Which crate is trusted how | kept | AR Plugins, Principles; PLUGINS.md |
| [Plugins] A plugin answers in the kernel's error types | kept | AR Plugins |
| [Backends] Services served by backends named by `type` (list) | kept | AR Backends |
| [Backends] A plugin's service may be too (models, `make_named`) | kept | AR Backends; PLUGINS.md:92 |
| [Backends] A factory per type in `Backends` reads parameters and asks given services | moved | CONFIGURATION.md "How backends are made" |
| [Backends] Kernel's `built_in`; a plugin's by `Plugin::backends`, asked first; a new backend needs no kernel edit | moved | CONFIGURATION.md "How backends are made" |
| [Backends] A type once per service; nothing registered is replaced | moved | CONFIGURATION.md; PLUGINS.md:33-37 |
| [Backends] Made once, in order: vaults, stores, storages and user backends; stores opened last | moved | CONFIGURATION.md "How backends are made" |
| [Backends] `NamedBackends`: named or the one; `chosen`; `kept_in`; `StorageGone` the server's | moved | CONFIGURATION.md "How backends are made" |
| [Backends] A plugin keeps beyond documents in the content storages, its own key space | moved | CONFIGURATION.md; STORAGE.md:241-245 |
| [Backends] A backend serves the process and lives in no container, so no component | kept | AR Backends |
| [Backends] Stores are backends; `Persistence` of two backends; opened by the kernel's policies alone | moved | STORAGE.md:72-82 |
| [Backends] `SessionLocks` and `StoreDirectories` made beside the entity store (`make_beside`) | moved | STORAGE.md:90-94 |
| [Domain] Session, participants, channels with history and classification | kept | AR The domain |
| [Domain] Threads, each with a moderator | kept | AR The domain |
| [Domain] Actors (user, agent, external, approver, delegate) | kept | AR The domain |
| [Domain] Actors communicate only through envelopes | kept | AR The domain |
| [Domain] The channel builds the `SecurityContext` from the sender as it admits | moved | CHANNELS.md:1582 |
| [Domain] An agent is an identity with a personality | kept | AR The domain |
| [Domain] Read through its personality, not copied (`LivePersonality`); only components stay built | moved | STORAGE.md:1059-1063 |
| [Domain] One agent in many channels: one actor each, one state across | kept | AR The domain |
| [Domain] Templates: the domain builds without a store, the kernel finds, stores, takes in, takes back | moved | CHANNELS.md:14-20 |
| [Domain] Workspace: a user's, one classification, used where it and the channel flow both ways | moved | WORKSPACE.md:63 |
| [Domain] Artifact: fixed copy in a version, content kept beyond the workspace | kept | AR The domain; TOOLS.md#artifacts |
| [Domain] Every session has a project; own or shared; keeping is lifting | kept | AR The domain (project); lifting: PROJECTS.md |
| [Domain] Participants held by reference, not as copies | kept | AR The domain |
| [Domain] A channel leaves out a participant whose record is gone | moved | STORAGE.md:1034-1035 |
| [Domain] A deleted agent rests in its channels, shown as former, runs again restored | moved | WEB-UI.md:324; CHANNELS.md:1058 |
| [Domain] The outbox is the `OutboxManager`'s | moved | CHANNELS.md:668 |
| [Domain] `AgentManager` makes, deletes, `find_or_create`; renaming is the controller's | moved | PERMISSION-CHECKS.md:141; STORAGE.md:880-886 |
| [Domain] What lies in a scope goes with it; an agent made there only by readers of the holder | moved | CHANNELS.md:27-50; PERMISSION-CHECKS.md:141 |
| [Domain] An approver has no record, is internal, no participant | moved | CHANNELS.md:414, 1184 |
| [Message] Only through one's own actor | kept | AR How a message travels |
| [Message] Routing, history order, the one record | kept | AR How a message travels |
| [Message] A turn: context, model, approved tool calls until none | kept | AR How a message travels |
| [Message] Stored before sent; delivered stripped | kept | AR How a message travels |
| [Message] Recorded in full for the agent, as published for the others | moved | CONFIDENTIALITY.md:481-488 |
| [Message] At the turn's end staged changes committed and state stored before the end is told | kept | AR How a message travels |
| [Message] Observers: streams and the event bus | kept | AR How a message travels |
| [Message] A failed turn ends the turn, not the agent | kept | AR How a message travels |
| [Message] A turn cut off by a crash is resumed | moved | CHANNELS.md:186-195 |
| [Message] Every turn has an id, announced and carried | moved | REST-SERVER.md:337 |
| [Message] Changed never rewritten; every store records the change after it | kept | AR How a message travels; CHANNELS.md:809 |
| [Message] Answer again is the agent's to decide; stop or retry an answer under way | moved | CHANNELS.md:839-870 |
| [Message] Nothing forks | kept | AR How a message travels |
| [Components] Components and facets | kept | AR Agents are made of components |
| [Components] Exactly one model client and context provider, defaults replaceable | kept | AR Agents are made of components; CONFIGURATION.md:94 |
| [Components] `ToolExecutor` is no component; asks the kernel (`admit_tool_call`) | kept | AR Agents are made of components; TOOLS.md:224 |
| [Components] Wired by type | kept | AR Agents are made of components |
| [Components] User commands built once per session | moved | COMMANDS.md:159; CHANNELS.md:1672 |
| [Components] A person's call of an operation is a tool (`Invokers`); command and tool one operation | kept | AR Agents are made of components; TOOLS.md:99 |
| [External] One component provides `ExternalAgent`; agents name no protocol | kept | AR Agents that run elsewhere |
| [External] No turn; gives what was not heard, says what comes back | kept | AR Agents that run elsewhere |
| [External] The door: roles limit; naming none sees only the public | kept | AR Agents that run elsewhere; CONFIDENTIALITY.md:217-232 |
| [External] A change of a message is told at the next call | moved | CHANNELS.md:828-829 |
| [Memory] Tiers, each one meaning | kept | AR What an agent remembers and looks up |
| [Memory] Other channels read as far as confidentiality allows | moved | MEMORY.md#reading-other-channels |
| [Memory] What the model saw is reconstructed, the transcript a chain of digests | kept | AR What an agent remembers; AGENT-TURN.md |
| [Skills] Into its own transcript; never system prompt or history; `UseSkill`; written with approval | kept | AR What an agent remembers and looks up; SKILLS.md |
| [Reading] One navigation, the views; plugins extend them | kept | AR Reading what is there; PLUGINS.md |
| [Reading] Each step asks in the reader's name; a node decides nothing | kept | AR Reading what is there |
| [Reading] Stored state read through loop, controller or store; running and stopped alike; reading starts nothing | kept | AR Reading what is there; STORAGE.md:1008-1014; SECURITY.md:833 |
| [Reading] A stopped session's documents read from the store while a procedure holds their controllers | LOST | grep "procedure may hold", "holds their controllers": none (minor) |
| [Reading] What exists only while running is read from the loop | moved | SECURITY.md:833 ("through the running loop where there is one") |
| [Reading] Two kinds of viewer, user and agent | moved | SECURITY.md#views |
| [Reading] REST and components read through views and readers; neither asks the policy | kept | AR Reading what is there |
| [State] Two stores configured separately, what each keeps | kept | AR State and persistence; STORAGE.md |
| [State] A backend only keeps; checked once in the store | kept | AR State and persistence |
| [State] One writer; store then announce; the announcement is part of the contract | kept | AR State and persistence |
| [State] Writes on the revision read; outdated refused, made again | kept | AR State and persistence |
| [State] A state's writer is a controller of its own, one per process, or the agent's actor, each under a lock | moved | STORAGE.md:827, 993-1003 |
| [State] Agents and users have one controller per process | moved | STORAGE.md:1018-1024 |
| [State] State changes through its controller; the loop decides when and follows | kept | AR State and persistence |
| [State] Permissions asked by who asks, not the controller | kept | PA State controller |
| [State] Who takes part where is the channel state's (`attendance`) | moved | STORAGE.md:1005 |
| [State] Not running: the procedure calls the controller; finders decide nothing; `reconcile_stored` | moved | PERMISSION-CHECKS.md:113-118 |
| [State] No procedure starts the session to change it but `Open` | kept | AR Managers and controllers |
| [State] One process today, cut for several; session in one instance | kept | AR State and persistence |
| [Managers] Lifecycle is the manager's; the rest the kind's `Lifecycle` | kept | AR Managers and controllers |
| [Managers] Each change but a purge announced at its address (`Stored::address`) | LOST | grep "Stored::address": none; only "A purge announces nothing" kept (minor) |
| [Managers] All `Lifecycle`s made by the builder | moved | CHANNELS.md:54; PLUGINS.md:28-31 |
| [Managers] Lifecycles of sessions, channels, shared projects are procedures | kept | AR Managers and controllers |
| [Managers] ... carried out by the `Lifecycle` the `SessionManager` and `ProjectManager` hold | LOST | grep "SessionManager": none (see CG row) |
| [Managers] The `SessionRegister` starts, finds and stops; a register, no manager | kept | AR Managers and controllers |
| [Managers] A running session is owned by its task; the register only finds, so kernel and session make no cycle | LOST | grep "no cycle", "owned by the task": none |
| [Managers] Three relations of a holder and their order | kept | AR Managers and controllers |
| [Managers] Who leaves is let go from the group first (`ParticipantGroups::removing`) | moved | STORAGE.md:969-971 |
| [Managers] Companions asked ahead whether the caller may | moved | PERMISSION-CHECKS.md rows ("asked ahead by its lifecycle") |
| [Managers] The cascade is written once | kept | AR Managers and controllers |
| [Managers] Where `Lifecycle` ends and a procedure begins | kept | AR Managers and controllers |
| [Managers] Each `Lifecycle` change whole or nothing | kept | AR Managers and controllers |
| [Managers] A procedure records each step's counterpart | kept | AR Managers and controllers |
| [Managers] The holder guard is `Lifecycle`'s one check of another object | kept | AR Managers and controllers |
| [Announce] Whoever makes a change announces it in its method | kept | AR Managers and controllers |
| [Announce] A running session or channel announces what it starts, stops and lets in | LOST | grep "lets in": none in this sense; PA names only "starts and stops" (minor) |
| [Announce] An undo announces what balances; a failing procedure shows its states in between | LOST | grep "in between": none; only the first half kept (minor) |
| [Announce] A purge announces nothing; no procedure announces | kept | AR Managers and controllers |
| [Controllers] Attributes are the controller's; every kind changed through the kernel has one | kept | AR Managers and controllers; STORAGE.md:880 |
| [Controllers] Memory and notes writers keep a commit of their own | moved | STORAGE.md:984-992 |
| [Controllers] Configuration kinds have none, written to the store | kept | AR Managers and controllers; STORAGE.md:981-983 |
| [Procedure] A change of what a `Key` names that must hold objects against others | kept | AR Managers and controllers |
| [Procedure] Decided by the conflict, not by what changes; the project example | kept | AR (example dropped, N7) |
| [Procedure] Attributes conflicting only with own writes kept apart by revision | kept | AR Managers and controllers |
| [Procedure] The list of procedures | moved | PERMISSION-CHECKS.md (tables by act); CHANNELS.md |
| [Procedure] Who makes them; the session follower, started with the kernel | kept | AR Managers and controllers; CHANNELS.md:1006 |
| [Procedure] `ProcedureExecutor` carries it out in a task of its own | kept | AR Managers and controllers |
| [Procedure] Within the session the executor is found there (`SessionLoop::procedures`) | moved | PLUGINS.md:315 |
| [Procedure] Procedures reach running sessions by `Kernel::session_register` | LOST | grep "session_register": none (minor) |
| [Procedure] The executor holds the kernel weakly, made with it, as the register does | LOST | grep "weak": no hit on this |
| [Procedure] It hands the procedure the kernel; a procedure holds only what it was asked for | kept | CG Services are held |
| [Procedure] Locks top-down by a `Key` naming the path; exclusive what changes, shared what stays | kept | AR Managers and controllers |
| [Procedure] Each key's parents are locked shared with it | LOST | grep "parents": none |
| [Procedure] A locked object defers: let go, wait, enumerate again; no lock order | kept | AR Managers and controllers |
| [Procedure] Who waits at an object admits nobody after them | LOST | grep "after them", "admits nobody": no hit on this |
| [Procedure] Checks state and permissions no single object does, before asking others | kept | AR Managers and controllers |
| [Procedure] Building blocks enforce and know nothing of locking | kept | AR Managers and controllers |
| [Procedure] Records undo; the executor undoes on a later failure | kept | AR Managers and controllers |
| [Procedure] `InSession` reads the session as its caller once before locking, finds it running or stored | kept | AR Managers and controllers; PERMISSION-CHECKS.md:110, 130 |
| [Procedure] None starts the session but opening it | kept | AR Managers and controllers |
| [Procedure] No procedure within another | kept | AR Managers and controllers; PA Procedure |
| [Procedure] ... and the executor refuses it | LOST | grep "refuses it", "within another": none (minor) |
| [Procedure] A procedure `run` carries a step out for holds its objects until `run` answers | LOST | CHANNELS.md:1186 states only the instance of letting someone go (minor) |
| [Procedure] REST rebuilds left-out channels by `procedure::channel::Start` | moved | CHANNELS.md:548 |
| [Procedure] A plugin writes procedures of the kernel's building blocks and carries out the kernel's | moved | PLUGINS.md:310-317 |
| [Procedure] Several processes: the session's lease (`SessionLeases`) | kept | AR Managers and controllers; STORAGE.md:1070-1078 |
| [Procedure] A session another process holds is refused as locked (`RunsElsewhere`) | moved | STORAGE.md:1077-1078 |
| [Procedure] `RunsElsewhere` named only to a reader; otherwise as missing (`Procedure::refused`) | moved | PERMISSION-CHECKS.md:130 |
| [Procedure] Nothing locked or held of a session that does not exist, but by its creation | LOST | grep "there is none of": none |
| [Guards] Managers put into scopes without a procedure; `Lifecycle` asks the holder before and after (`ScopeHolders`) | kept | AR Managers and controllers; CHANNELS.md:41-50 |
| [Guards] The revision keeps apart unordered attribute changes | kept | AR Managers and controllers |
| [Guards] A session's attributes held as a procedure within it (`Update`) | kept | AR Managers and controllers |
| [Guards] The ordinary flow of `run` is no procedure | kept | AR Managers and controllers |
| [Guards] Once it runs, `run` alone changes who runs and by which handle | moved | CHANNELS.md:1171 |
| [Attachments] No entity; part of the message; content kept, claimed, removed with the history | moved | STORAGE.md:261-271; CHANNELS.md:788-792 |
| [Attachments] What a tool gave its model is kept the same way, claimed by none | moved | CHANNELS.md:801-803 |
| [Security] One `AccessPolicy` per process, by action and attributes | kept | AR Security and confidentiality |
| [Security] Ownership by default; access lists grant read, write, join to users, roles, groups, never agents | kept | AR Security; SECURITY.md#access-lists |
| [Security] Clients read through views; frontends never ask the policy | kept | AR Security and confidentiality |
| [Security] Users from a chain of backends; a short-lived signed token | moved | SECURITY.md:869, 930 |
| [Security] Flow by classifications: level and compartments, one flow rule | kept | AR Security; CONFIDENTIALITY.md |
| [Security] Owner-only parts flagged, given to whoever may read the agent's context and nobody else | CHANGED | now "given to nobody else": drops "whoever may read the agent's context" (CONFIDENTIALITY.md:93, 385, 460) |
| [Principles] The kernel decides, frontends map | kept | AR Principles |
| [Principles] Reconciled as it starts; changes stored, in the kernel's name where permitted in another's | kept | AR Principles; CHANNELS.md:1077-1080 |
| [Principles] Order and exact time of such changes are lost; acts not queued | kept | AR Principles |
| [Principles] The kernel is to the agent side what an OS kernel is to user space | kept | AR Principles |
| [Principles] Which services are the kernel's own (sessions, channels, attachments, approver, actors, persistence, security, bus, projects) | LOST | grep: no such list in PLUGINS.md or elsewhere (minor) |
| [Principles] A plugin bringing the kernel's things is trusted as the kernel; a library for its honesty | kept | AR Principles |
| [Principles] A library is no program; the programs link and choose | moved | PLUGINS.md:17-20, 180-181 |
| [Principles] A library sees the kernel through its API; every call checked in the actor's name | kept | AR Principles; SECURITY.md:679-682 |
| [Principles] No `SecurityContext`, no policy, no manager, store or controller; asks the kernel | kept | AR Principles |
| [Principles] The kernel is not built where a library's kind brings a kernel facet; but a function | moved | PLUGINS.md:207-213 |
| [Principles] What a library links; the compiler refuses what decides | tool | AR Principles; Tools (`library-deps.sh`) |
| [Principles] The kernel enforces where its resources are touched | kept | AR Principles |
| [Principles] A library's word within those bounds; reviewed as kernel code | kept | AR Principles; SECURITY.md:695 |
| [Principles] The kernel takes no rule of the agents' logic over to check it | moved | SECURITY.md:695 ("trusts and does not check") |
| [Principles] Process boundary as the test of every API method | kept | AR Principles |
| [Principles] That boundary is not built, a library could read the kernel's memory, hence trust | LOST | grep "memory, files", "not built" (in this sense): none (minor) |
| [Documents] The list of documents | kept | AR Documents |

## .claude/agents/reviewer.md

| Rule (short) | Fate | Where |
|---|---|---|
| [Front matter] Fresh eyes against CG and AG; in the self-review; told base, issue, pattern, interface | kept | RV front matter |
| [Intro] Judge what is there, as a first-time reader | kept | RV intro |
| [Review] No base: `git diff HEAD` and untracked; with base: `git diff <base>` | kept | RV What you review |
| [Review] Read the code around every change as needed | kept | RV What you review |
| [Review] Change nothing: no edits, commits, `cargo fix` | kept | RV What you review |
| [Review] Bash only reads, and runs `wrapping.sh` alone | kept | RV What you review (now also `comment-issues.sh`, `type-size.sh`: N1, N10) |
| [Review] Building and tests are the author's | kept | RV What you review |
| [Read first] AG, AR, PA (each piece follows its entry), CG in full, subject documents, the issue | kept | RV What you read first |
| [Read first] A finding against a recorded decision names it | kept | RV What you read first |
| [Check] Every rule of the checklist against every changed line; the other rules where touched | kept | RV What you check |
| [Check] Every design principle and self-review question; pattern and interface | kept | RV What you check |
| [Check] Documents: a change without its document; a document the code contradicts | kept | RV What you check |
| [Check] Tests through the interface | kept | RV What you check |
| [Check] Check each finding against the code, look for the pattern cited, drop what fails | kept | RV What you check |
| [Check] A wrong finding costs more than a missing one | kept | RV What you check |
| [Report] Only what a rule backs, named; no taste, praise, summary | kept | RV What you report |
| [Report] In the change or around it, and which | kept | RV What you report |
| [Report] The four groups and their format | kept | RV What you report |
| [Report] Leave out an empty group; nothing found in one line | kept | RV What you report |

## Beyond the old rules: the new text against the proposals

These are not rules of the old files, but places where the new text departs from what
regelvorschlaege.md drafted or decided.

| Point | Fate | Where |
|---|---|---|
| N6: the criterion "(generic, what a reader of the type expects there)" for a method that stays | CHANGED | AG Nothing without a user: criterion missing (looser) |
| N10: "A type whose methods all serve one concept stays as it is" | CHANGED | AG A large type orchestrates its parts: sentence missing |
| N1: "no use case" added to what comments leave out | CHANGED | CG Comments, Say what holds (stricter than the draft) |
| K3: the table "Where to start" is to point to the rules of the four dropped entries | CHANGED | PA Where to start: no such rows |
| N1 to N5, N7 to N9, D4 Entry point, D5 budget 23,000 for five files | kept | AG, CG, PA, AR, RV, `scripts/rules-size.sh` (20,009 now) |

## Resolution (2026-12-19)

Of the LOST and CHANGED items above, all were restored or corrected in the rulebook, but these,
dropped on purpose:

*   ARCHITECTURE: the terminal's two screens (descriptive, in the terminal's module docs) and
    reading a stopped session's documents while a procedure holds their controllers (follows from
    "One writer").

The four departures from the proposals were fixed as drafted, but "no use case" in "Say what
holds", which stays. After the resolution `scripts/rules-size.sh` measures about 21,200 tokens of
the budget of 23,000 (≈ 42,000 before).
