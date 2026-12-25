# Skills

A skill is a named, self-contained piece of procedural knowledge - "how we write a release note",
"how this schema is migrated" - that exists apart from any personality and is loaded into a turn
when a task calls for it. This document describes what a skill is and is not, where it lives, who
may use and write one, and how it reaches the model. Skills are a plugin of each trust, in the
crates of `caelumora-skills/` (issues 323, 516, 728, see [PLUGINS.md](PLUGINS.md)): the kernel knows
nothing of them. How a person's call of an agent's operation is carried out is in
[COMMANDS.md](COMMANDS.md#operations-of-an-agent); how far information may travel in
[CONFIDENTIALITY.md](CONFIDENTIALITY.md).

## What a skill is

*   **Instructions only.** A skill tells the model how to do something with the tools it has. It
    brings no tools, no components, nothing that runs: the worst a skill can do is give bad advice,
    and what follows from the advice is bounded by the agent's tools, their approval and the rules
    of a place as everything else is.
*   **Not memory.** Memory holds what an agent knows, written by the agent, with the provenance of
    every entry ([MEMORY.md](MEMORY.md)). A skill holds how a task is done, belongs to a user, is
    read and changed by people as a document, and is shared like one.
*   **An entity** (`caelumora_skills_domain::skill::Skill`), kept in the `EntityStore` like a
    workspace: a name unique in its scope - the global one, a user's (its owner's) or a session's,
    where an agent made it and with which it is deleted, restored and purged; no channel's, since a
    skill serves a session's channels alike. A one-line `description` is what the catalogue shows
    the model, which decides by it whether to load the skill; the `body` is what the model is given
    when it is loaded. One classification holds for all of it. Its owner is a user, or the system
    for a skill of the seed, which lies in the global scope alone.
*   **No versions.** What was loaded stands in the transcript word for word, with its digest in
    the knowledge of the turn; a skill changed afterwards is loaded anew next time.

## Who may do what

Two questions, apart:

*   **Managing** a skill is asked as for every entity: `GetSkill`, `List(skill)`, `CreateSkill`,
    `UpdateSkill`, `DeleteSkill`. Under the ownership policy its owner may do everything, whom its
    access list grants reading read it, a skill of the system is everybody's to read. A user is
    shown a skill only if cleared for its classification, as a channel. Making or reclassifying one
    asks the owner's clearance, as for a workspace, so that nobody writes what they could not read.
*   **Using** a skill - loading it into a turn - is `UseSkill`, the skill's own verb `access::USE`,
    apart from reading it. It is asked in the turn's context: the agent for its owner, whoever asked
    as initiator ([SECURITY.md](SECURITY.md#in-whose-name-an-agent-acts)). The ownership policy
    grants it as reading: what the owner may read, the agent may follow. Besides, the skill's
    classification must flow into the channel (`may_publish`): a skill classified above the channel
    is not loaded there.

The skills an agent may load where it is are `SkillReader::usable_skills`: of those it may read,
each it may use whose classification flows into its channel, and of those, for every name, the one
found from its channel - the session's before the owner's before the global one. Filtered first and
chosen after, so a skill of the session the agent may not use does not hide the global one of its
name. One that may not be used is answered as one that does not exist.

## How a skill reaches the model

Through the agent's own transcript, and nowhere else: not through the system prompt - that would
break the prompt cache from there on and leave nothing in the record of what the model saw but a
prompt part -, and not as a message of the channel's history, which would hand its text to
participants who may not read the skill.

*   **The catalogue** is a prompt part, `[Skills you can load]`: a line per usable skill, its name
    and description, and how to load one. In the system prompt by default: it changes rarely, and
    the model has to know what it could load. Classified as the bounded join of the skills it lists;
    nothing where there are none.
*   **`load_skill(name)`** - the model loads one. Its result names the skill - classified as the
    skill, as the catalogue names it - and the skill's text is given to the agent with the call's
    output (`ToolOutput::give`), after the results of the step: in the name of who invoked it -
    the agent's for its model, a participant's who gave it by `/skill` -, as a `Given` entry that
    names the skill (issues 389, 645). The channel sees which skill
    was loaded, not what it says, and the model is told not to quote it. A skill that stands in the
    transcript as it is - a participant gave it, or the model loaded it before - is not given
    again; the result says `given above`.
*   **`/skill @agent <name>`** - a participant gives one to an agent: their call of `load_skill`
    (issue 645), carried out in a call turn of the agent's
    ([AGENT-TURN.md](AGENT-TURN.md#a-call-turn)), put to whoever answers for the agent unless they
    do. The skill's text goes into the agent's transcript in the participant's name, which the
    model is told the participant gave it ([AGENT-TURN.md](AGENT-TURN.md#what-is-given-to-read)).
    The channel's history records the call, and the text as what the agent was given, gone to
    nobody but read by whom may read what the agent saw (issue 417).
*   **`list_skills`** gives the catalogue as a tool, for a model whose prompt was built before a
    skill appeared; **`/skills @agent`** is a participant's call of it, its result shown in the
    channel as the model's is - for the agent's owner, as it answers for its owner.

Every load is recorded as knowledge, and the turn has seen the skill: what it writes afterwards is
classified at least so.

A compaction gives again the skills loaded in the part of the transcript it replaces - given or
loaded by the model, either way a `Given` entry - that the work still open needs, as the agent's
model answers after its summary (issue 413): as each is now and only if the agent may still load it,
unless the part kept still holds it, and as whoever first gave it - a skill a participant gave as
theirs. A skill of a task that is over is not given again, nor one that finds no room in what the
compaction gives again ([AGENT-TURN.md](AGENT-TURN.md#compaction)); it stays in the catalogue, to be
loaded again. The compaction asks the `skills` component for them, as its `KnowledgeRestorer`
(issue 323): it knows no skills itself.

## Agents write skills

An agent may write down what it has learnt to do:

*   **`create_skill(name, description, body, scope)`** - `scope` is `session`, the turn's session,
    or `user`, the owner's; never the global one. The skill is its owner's - `CreateSkill` asked
    for the owner -, classified as the turn's label.
*   **`update_skill(name, description?, body?)`** - one the agent may load here and its owner owns:
    a skill shared with the owner is loaded, not changed. The skill is first raised to what the
    changing turn has seen, then its text changes - otherwise a turn that saw something
    confidential could write it into an internal skill.
*   **Approved** unless the component says otherwise (`requires_approval`): the approver is shown
    the skill whole - its name, where it goes, its description and its steps.

The tools' texts tell the model the rules: a skill is for what to do, not for what one knows;
check the skills one can load first, and update one rather than writing a second.

## The component

`skills` is the one component of skills, as `notes` is of notes: the catalogue, the tools and the
commands above (see [COMPONENTS.md](COMPONENTS.md) for its parameters). An agent without it knows no
skills. It works for agents run here and external agents alike; an external agent gives a skill
given to it to its remote agent with its next call.

## Where skills are written

*   **The `SkillManager`** (`caelumora_skills::manager`) makes, deletes, restores and purges
    skills - stored first, then announced to whoever may read the skill -, and hands out the
    controller of one to whom reaches it (`SkillManager::controller`): the `SkillController`
    (`caelumora_skills::controller`) is the one writer of its name, its description, its body and
    its classification, writing it as stored (issue 677). The plugin, the service `skills` of the
    microkernel, makes the manager over the lifecycle of skills, guarded by the holders of scopes it
    binds, and offers it to the kernel as a service, which the views and the routes reach; an
    agent's work reads skills through the `SkillReader` and writes them through the `SkillWriter`
    the plugin binds to the views of every piece of work of an agent (`Situation::reader`,
    `Turn::writer`, issue 516), in the work's context, and never reaches the manager.
*   **REST** lets a user manage skills (see [REST-SERVER.md](REST-SERVER.md)); one of a session's
    scope is written by an agent in it.
*   **The web UI** lists them and shows one on a page of its own, where its owner edits it (see
    [WEB-UI.md](WEB-UI.md#skills)).
*   **A seed** may hold skills of the system in its section `skills`, which the plugin brings (see
    [CONFIGURATION.md](CONFIGURATION.md)).

## Where the code lives

The directory `caelumora-skills/` holds a crate per boundary (issue 728, see
[CRATES.md](CRATES.md#what-the-graph-keeps)), none with features:

*   `domain/`, `caelumora-skills-domain`, what every trust names: the entity, its body, digest and
    snapshot (`skill`), what an agent's work does with skills (`extension::SkillReader`,
    `SkillWriter`) and what that fails with (`SkillError`), and the wire types (`wire`), which a
    client reads.
*   `service/`, `caelumora-skills`, the service of the platform: the `SkillManager` (`manager`), the
    `SkillController` (`controller`), the node of a skill (`view::SkillView`, an `EntityView`), what
    else the views offer of skills (`view::SkillViews`), the reader and the writer of a work
    (`view::WorkSkillReader`, `WorkSkillWriter`), the verb of using a skill (`access::USE`), and
    `SkillsPlugin` (`plugin`), which joins them to the program. Its tests (`tests/skills.rs`) run it
    in the world of the security suite without the agent side: seeding, deleting with a session,
    writing and reaching a skill.
*   `agent/`, `caelumora-skills-agent`, the agent side: the `skills` component (`component`) and
    `SkillsAgentPlugin` (`plugin`), which registers it with its texts. It links no kernel, and
    alone it keeps the kernel from being built, as no plugin binds the reader it reaches skills by.
    Its tests run both plugins in the world of the security suite (`tests/skills.rs`), the service
    a dev-dependency: the component, the views a work is handed and who may do what with them.
*   `rest/`, `caelumora-skills-rest`, the routes (`SkillsRoutes`) and how a `SkillError` is
    answered.

`caelumora-app` lists both plugins and the routes, `caelumora-tui` both plugins without the routes.

## Not decided yet

*   A personality that loads a skill in every turn (preloading), and importing `SKILL.md` files.
*   Resources beside a skill - files, examples -, which would be the workspace's.
