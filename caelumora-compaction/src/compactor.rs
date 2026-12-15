//! A compaction of an agent's context carried out: the transcript cut, the older part replaced by
//! what the agent's strategy puts there, and what the agent knew in it given again
//! (issues 284, 413).
//!
//! The newest part of the context - `keep`, a share of the model's context size - is kept as it
//! stands; where the cut lies is the [`Cut`]'s. What replaces the part before it is asked of the
//! agent's [`CompactionStrategy`]; what the agent knew there - was given, or read with its tools -
//! is given again, as it is now, by the component whose it is, its [`KnowledgeRestorer`]
//! (issue 323), after the replacement - what the strategy answers the agent still needs of it
//! (issue 413) -, as whoever first gave it: a skill a participant gave as theirs (issue 539).
//! What is given again fits into its `room`, a share of the context size, what the agent knew last
//! first (issue 542); the strategy is asked only about what fits, so that it summarises the rest.
//! A compaction changes nothing (issue 667): it works on the branch it is given (`Branch`) and
//! brings what replaces its start (`BranchReplacement`), which the agent writes at once
//! (`TurnUnderWay::compact`).

use crate::cut::Cut;
use crate::{Compaction, CompactionError, CompactionStrategy, GivenAgain, KnowledgeRestorer};
use caelumora_agents::situation::Situation;
use caelumora_agents::turn::Turn;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Branch, BranchReplacement};
use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
use caelumora_domain::message::{estimated_tokens, Message, MessageId};
use std::fmt::Display;
use std::sync::Arc;

/// Carries out the compactions of an agent's context, with its strategy and the restorers of its
/// components.
#[derive(Debug)]
pub(crate) struct Compactor {
    /// What replaces the part cut off.
    strategy: Arc<dyn CompactionStrategy>,
    /// The components of the agent that give again what it knew of theirs, each for its kind.
    restorers: Vec<Arc<dyn KnowledgeRestorer>>,
    /// How much of the newest context is kept as it stands, as a share of the context size - of the
    /// context as it stands where no size is known.
    keep: f64,
    /// How much room of the context what is given again has, as a share of the same size.
    room: f64,
}

impl Compactor {
    pub(crate) fn new(
        strategy: Arc<dyn CompactionStrategy>,
        restorers: Vec<Arc<dyn KnowledgeRestorer>>,
        keep: f64,
        room: f64,
    ) -> Self {
        Self { strategy, restorers, keep, room }
    }

    /// Compacts `branch`, the context of `turn`'s agent: what it did, and what replaces the start
    /// of the branch, or `None` if there is nothing to compact. Changes nothing itself.
    ///
    /// # Errors
    /// `TranscriptUnreadable` if where its entries stand or the part to replace cannot be read,
    /// `Prompt` if a text the context is worded with cannot be had, what the restorers or the
    /// strategy fail with.
    pub(crate) async fn compact(
        &self,
        turn: &Turn<'_>,
        branch: &Branch<'_>,
    ) -> Result<Option<(Compaction, BranchReplacement)>, CompactionError> {
        let Some((cut, size)) = self.cut(turn, branch)? else {
            return Ok(None);
        };
        let situation = turn.situation();
        let (restored, lost) = self.restore(&situation, &cut.wanted()).await?;
        let (restored, no_room) = within(restored, share_of(self.room, size));
        let unreadable = |e: &dyn Display| {
            let agent = situation.agent_id();
            tracing::warn!("Agent {agent}: a compaction cannot read its transcript: {e:#}");
            CompactionError::TranscriptUnreadable
        };
        let items = branch
            .conversation_until(cut.until())?
            .ok_or_else(|| unreadable(&"the transcript holds no such entry"))?;
        let mut part = turn.messages_of(items);
        let seen = turn.load_attachments(&mut part).await.map_err(|e| unreadable(&e))?;
        // What the strategy is given, what replaces it is classified at least as.
        let label = situation.label_having_seen(&seen);
        let given: Vec<String> = restored.iter().map(|r| r.name.clone()).collect();
        let summary = self.strategy.replace(turn, part, &given).await?;
        let (needed, not_needed): (Vec<_>, Vec<_>) =
            restored.into_iter().partition(|r| summary.still_needed.contains(&r.name));

        let (owner, classification) = cut.replaced_as(label.clone());
        let agent = ActorId::Agent(situation.agent_id());
        let instead = Message {
            id: MessageId::new(),
            sender_id: agent,
            sender_name: turn.agent_name().to_string(),
            content: Some(summary.text),
            measures: summary.measures,
            turn_id: owner,
            ..Message::new(classification)
        };
        let mut messages: Vec<(Message, Option<KnowledgeRef>)> = vec![(instead, None)];
        for Restored { again, giver, .. } in &needed {
            let message = Message {
                id: MessageId::new(),
                sender_id: giver.sender_id,
                sender_name: giver.sender_name.clone(),
                content: Some(again.text.clone()),
                // Given in the turn, as `TurnUnderWay::give` gives.
                turn_id: Some(turn.turn_id()),
                ..Message::new(
                    again.knowledge.classification.clone().unwrap_or_else(|| label.clone()),
                )
            };
            messages.push((message, Some(again.knowledge.clone())));
        }
        let compaction = Compaction {
            replaced: cut.messages_replaced(),
            kept: cut.messages_kept(),
            given_again: needed.into_iter().map(|r| r.name).collect(),
            not_needed: not_needed.into_iter().map(|r| r.name).collect(),
            no_room: no_room.into_iter().map(|r| r.name).collect(),
            lost,
        };
        let further_calls = summary.further_calls;
        let replacement = BranchReplacement { messages, further_calls, keep_from: cut.keep_from() };
        Ok(Some((compaction, replacement)))
    }

    /// Where `branch`, the transcript of `turn`'s agent, is cut, keeping `keep` of its model's
    /// context size, with that size - of the context as it stands where none is known; `None` if
    /// there is nothing to replace.
    fn cut(
        &self,
        turn: &Turn<'_>,
        branch: &Branch<'_>,
    ) -> Result<Option<(Cut, u64)>, CompactionError> {
        let (positions, _) =
            branch.token_positions()?.ok_or(CompactionError::TranscriptUnreadable)?;
        let size = branch.context_size().or(positions.last().copied()).unwrap_or(0);
        let keep = share_of(self.keep, size);
        let cut =
            Cut::of(branch.entries(), branch.carried_over(), &positions, keep, turn.turn_id());
        Ok(cut.map(|cut| (cut, size)))
    }

    /// What `wanted` - known in the part replaced and not in the part kept, each with the message
    /// it was first known from, in the order it was last known - can be given again by the
    /// restorer of its kind, in that order, and how much of it can no longer be given. What no
    /// restorer gives is not given again, and not lost either; what a restorer gives that was not
    /// wanted is left out.
    async fn restore<'a>(
        &self,
        situation: &Situation<'_>,
        wanted: &[(&KnowledgeSource, &'a Message)],
    ) -> Result<(Vec<Restored<'a>>, usize), CompactionError> {
        let mut restored = Vec::new();
        let mut lost = 0;
        for restorer in &self.restorers {
            let kind = restorer.kind();
            let of_kind: Vec<KnowledgeSource> = wanted
                .iter()
                .filter(|(k, _)| k.kind() == Some(kind))
                .map(|(k, _)| (*k).clone())
                .collect();
            if of_kind.is_empty() {
                continue;
            }
            let again: Vec<_> = restorer
                .give_again(situation, &of_kind)
                .await?
                .into_iter()
                .filter_map(|again| {
                    let what = &again.knowledge.source;
                    let known = wanted.iter().position(|(k, _)| k.of_the_same(what))?;
                    let (_, giver) = wanted[known];
                    let name = format!("{} {}", kind, again.name);
                    Some(Restored { name, again, giver, known })
                })
                .collect();
            lost += of_kind.len().saturating_sub(again.len());
            restored.extend(again);
        }
        restored.sort_by_key(|r| r.known);
        Ok((restored, lost))
    }
}

/// How many tokens `share` of a context of `size` are.
fn share_of(share: f64, size: u64) -> u64 {
    // A share of a token count: rounded down, what is lost is a token.
    (share * size as f64) as u64
}

/// Of `restored`, in the order the agent last knew each, what fits into `room` tokens and what
/// does not, both in that order (issue 542): taken from what it knew last on, by the estimate of
/// its text, each that still fits after one that did not.
fn within(restored: Vec<Restored<'_>>, room: u64) -> (Vec<Restored<'_>>, Vec<Restored<'_>>) {
    let mut left = room;
    let (mut fits, mut no_room): (Vec<_>, Vec<_>) = restored.into_iter().rev().partition(|r| {
        let tokens = estimated_tokens(r.again.text.len());
        let fits = tokens <= left;
        if fits {
            left -= tokens;
        }
        fits
    });
    fits.reverse();
    no_room.reverse();
    (fits, no_room)
}

/// What a restorer gives again, by its kind and name - `skill release-notes` -, with the message it
/// was first given in, whose sender gives it again, and where it stands in what was wanted: the
/// later, the more lately the agent knew it.
struct Restored<'a> {
    name: String,
    again: GivenAgain,
    giver: &'a Message,
    known: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{heard, two_calls, Scripted, SUMMARY};
    use async_trait::async_trait;
    use caelumora_agents::agent_channel::AgentChannel;
    use caelumora_agents::testing::{agent_runtime, workspace_turn};
    use caelumora_agents::turn::TurnUnderWay;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::context::{
        KnowledgeSource, ModelProfile, Placement, PromptPart, SenderFormat,
    };
    use caelumora_domain::digest;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageRole, TokenUsage};
    use caelumora_domain::store::{EntityKind, Stored};
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::time_zone::TimeZone;
    use caelumora_domain::work::Work;
    use caelumora_domain::workspace::{Workspace, WorkspaceId};
    use caelumora_kernel::testing::participant_runtime_in;
    use caelumora_kernel::workspace::testing::{session_with_workspace, WithWorkspace};

    /// What the agent of `an_agent_with_a_skill_given` answers: more than the tenth of the context
    /// a compaction keeps, so that only what follows it is kept.
    const A1: &str = "a1 - an answer of more than a tenth of the context";

    /// The text of a prompt part given into the transcript (issue 537).
    const RULES: &str = "[Rules]\nBe brief.";

    /// What the agent of a test is given, as a plugin gives it - a skill, say: a workspace, here,
    /// and its text.
    const GIVEN: &str = "[Skill: release-notes]
1. Collect.
";

    /// That `id` was given to the agent of `world`.
    fn knowledge(world: &WithWorkspace, id: WorkspaceId) -> KnowledgeRef {
        KnowledgeRef {
            channel: world.session.channels()[0].id(),
            session: world.session.id(),
            source: KnowledgeSource::entity::<Workspace>(id, Some(digest::prompt(GIVEN))),
            classification: Some(Classification::general(Confidentiality::Internal)),
            private: false,
        }
    }

    /// Gives again what it knows, as the component that gave it would: `Some` the one id it can
    /// still give, whenever it is asked for anything - one not asked for if it is another.
    #[derive(Debug)]
    struct Restorer(Option<WorkspaceId>);

    #[async_trait]
    impl KnowledgeRestorer for Restorer {
        fn kind(&self) -> EntityKind {
            Workspace::KIND
        }

        async fn give_again(
            &self,
            situation: &Situation<'_>,
            given: &[KnowledgeSource],
        ) -> Result<Vec<GivenAgain>, CompactionError> {
            Ok(self
                .0
                .filter(|_| !given.is_empty())
                .map(|id| GivenAgain {
                    name: "release-notes".to_string(),
                    text: GIVEN.to_string(),
                    knowledge: KnowledgeRef {
                        source: KnowledgeSource::entity::<Workspace>(id, None),
                        ..turn_knowledge(situation)
                    },
                })
                .into_iter()
                .collect())
        }
    }

    fn turn_knowledge(situation: &Situation<'_>) -> KnowledgeRef {
        KnowledgeRef {
            channel: situation.channel_id(),
            session: situation.session_id(),
            source: KnowledgeSource::entity::<Workspace>(WorkspaceId::new(), None),
            classification: Some(Classification::general(Confidentiality::Internal)),
            private: false,
        }
    }

    /// What `compactor` compacts of the context of `turn`'s agent, its replacement written as the
    /// agent's actor writes it (`TurnUnderWay::compact`).
    async fn compacted(
        compactor: &Compactor,
        turn: &mut TurnUnderWay<'_>,
    ) -> Result<Option<Compaction>, CompactionError> {
        let Some((compaction, replacement)) =
            compactor.compact(&turn.view(), &turn.branch()).await?
        else {
            return Ok(None);
        };
        turn.record_compacted(replacement).expect("written");
        Ok(Some(compaction))
    }

    /// A compactor keeping a tenth of the context and giving again up to half of it, with
    /// `strategy` and `restorers`.
    fn compactor(
        strategy: &Arc<Scripted>,
        restorers: Vec<Arc<dyn KnowledgeRestorer>>,
    ) -> Compactor {
        Compactor::new(Arc::<Scripted>::clone(strategy), restorers, 0.1, 0.5)
    }

    /// The texts of the branch of `thread` in the transcript, as they stand.
    fn texts(agent_channel: &AgentChannel, thread: ThreadId) -> Vec<String> {
        agent_channel
            .state()
            .record
            .transcript
            .messages(thread)
            .into_iter()
            .map(|m| m.content.unwrap_or_default())
            .collect()
    }

    /// The world's agent heard `u1`, was given `gifts` - each a message with the knowledge it is -
    /// in a turn, answered `A1` in a turn of its own, then heard `u2`.
    fn an_agent_given(
        world: &WithWorkspace,
        agent_channel: &mut AgentChannel,
        gifts: Vec<(Message, KnowledgeRef)>,
    ) {
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![heard("u1")]);
        let mut turn = workspace_turn(world, agent_channel);
        for (message, known) in gifts {
            turn.record_given(message, Some(known));
        }
        drop(turn);
        let given = agent_channel
            .thread_mut(ThreadId::line(world.session.channels()[0].id()))
            .turn
            .take()
            .unwrap()
            .work
            .turn_id;
        agent_channel.finish_turn(ThreadId::line(world.session.channels()[0].id()), given);
        drop(workspace_turn(world, agent_channel));
        agent_channel.said(
            ThreadId::line(world.session.channels()[0].id()),
            Message {
                sender_id: ActorId::Agent(world.agent),
                role: MessageRole::Assistant,
                ..heard(A1)
            },
        );
        let answered = agent_channel
            .thread_mut(ThreadId::line(world.session.channels()[0].id()))
            .turn
            .take()
            .unwrap()
            .work
            .turn_id;
        agent_channel.finish_turn(ThreadId::line(world.session.channels()[0].id()), answered);
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![heard("u2")]);
    }

    /// The world's agent heard `u1`, was given `release-notes` by alice - as a participant gives a
    /// skill with `/skill` -, answered `A1` in a turn of its own, then heard `u2`.
    async fn an_agent_with_a_skill_given(
        world: &WithWorkspace,
        agent_channel: &mut AgentChannel,
    ) -> WorkspaceId {
        let skill = WorkspaceId::new();
        let gift = Message {
            sender_id: ActorId::User(UserId::new()),
            sender_name: "alice".to_string(),
            content: Some(GIVEN.to_string()),
            role: MessageRole::System,
            classification: Classification::general(Confidentiality::Internal),
            ..make_message(MessageId::new())
        };
        an_agent_given(world, agent_channel, vec![(gift, knowledge(world, skill))]);
        skill
    }

    /// `text`, given to the world's agent by `by`, named `name`, as the file at `place` known so.
    fn file(
        world: &WithWorkspace,
        place: &str,
        text: &str,
        by: ActorId,
        name: &str,
    ) -> (Message, KnowledgeRef) {
        let source = KnowledgeSource::within::<Workspace>(
            world.workspace.id,
            place.to_string(),
            Some(digest::prompt(text)),
        );
        let message = Message {
            sender_id: by,
            sender_name: name.to_string(),
            content: Some(text.to_string()),
            role: MessageRole::System,
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        (message, KnowledgeRef { source, ..knowledge(world, world.workspace.id) })
    }

    /// Gives again every file it is asked for under its place, as the `workspace` component would -
    /// but `gone.txt`, which is gone -, `big.txt` with 400 bytes more than its place.
    #[derive(Debug)]
    struct Files;

    #[async_trait]
    impl KnowledgeRestorer for Files {
        fn kind(&self) -> EntityKind {
            Workspace::KIND
        }

        async fn give_again(
            &self,
            situation: &Situation<'_>,
            given: &[KnowledgeSource],
        ) -> Result<Vec<GivenAgain>, CompactionError> {
            Ok(given
                .iter()
                .filter_map(|known| {
                    known.place().filter(|place| *place != "gone.txt").map(|place| (known, place))
                })
                .map(|(known, place)| GivenAgain {
                    name: place.to_string(),
                    text: match place {
                        "big.txt" => format!("[File: {place}]\n{}", "x".repeat(400)),
                        _ => format!("[File: {place}]"),
                    },
                    knowledge: KnowledgeRef { source: known.clone(), ..turn_knowledge(situation) },
                })
                .collect())
        }
    }

    /// Issue 538: what is wanted again by its place within one entity is matched back by its
    /// place - each given again as whoever first gave it -, and what cannot be given again is lost.
    #[tokio::test]
    async fn files_are_given_again_by_their_place_as_whoever_gave_them() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let alice = ActorId::User(UserId::new());
        let agent = ActorId::Agent(world.agent);
        let gifts = ["a.txt", "b.txt", "gone.txt"]
            .into_iter()
            .zip([(alice, "alice"), (agent, "helper"), (agent, "helper")])
            .map(|(place, (by, name))| file(&world, place, &format!("[File: {place}]"), by, name))
            .collect();
        an_agent_given(&world, &mut agent_channel, gifts);
        let compactor = compactor(&Arc::new(Scripted::default()), vec![Arc::new(Files)]);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted").expect("some");
        drop(turn);

        assert_eq!(
            (compaction.given_again, compaction.lost),
            (vec!["workspace a.txt".to_string(), "workspace b.txt".to_string()], 1),
            "each by its place; the one gone lost"
        );
        let given: Vec<_> = agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::line(world.session.channels()[0].id()))[1..3]
            .iter()
            .map(|m| m.sender_id)
            .collect();
        assert_eq!(given, [alice, agent], "as whoever first gave it");
    }

    /// Issue 542: what is given again takes at most its share of the context, what the agent knew
    /// last first - a file read again counts where it was read last -, and each that still fits
    /// after one that does not; the strategy is asked only about what fits, and the owners are told
    /// what did not.
    #[tokio::test]
    async fn what_is_given_again_fits_into_its_share_of_the_context() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let agent = ActorId::Agent(world.agent);
        let read = |place: &str, text: &str| file(&world, place, text, agent, "helper");
        let gifts = vec![
            read("a.txt", "[File: a.txt]"),
            read("b.txt", "[File: b.txt]"),
            read("c.txt", "[File: c.txt]"),
            read("big.txt", "[File: big.txt]"),
            read("d.txt", "[File: d.txt]"),
            read("a.txt", "[File: a.txt]\nagain"),
        ];
        an_agent_given(&world, &mut agent_channel, gifts);
        agent_channel.thread_mut(ThreadId::line(world.session.channels()[0].id())).used =
            Some(TokenUsage {
                calls: 1,
                prompt_tokens: 0,
                completion_tokens: 0,
                context_size: Some(100),
                context_tokens: 0,
            });
        let strategy = Arc::new(Scripted::default());
        // 15 tokens to give again: three files of 4 each, not `big.txt`.
        let files: Vec<Arc<dyn KnowledgeRestorer>> = vec![Arc::new(Files)];
        let compactor = Compactor::new(Arc::<Scripted>::clone(&strategy), files, 0.1, 0.15);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted").expect("some");
        drop(turn);

        let named = |places: &[&str]| -> Vec<String> {
            places.iter().map(|place| format!("workspace {place}")).collect()
        };
        assert_eq!(
            (compaction.given_again, compaction.no_room),
            (named(&["c.txt", "d.txt", "a.txt"]), named(&["b.txt", "big.txt"])),
            "the latest that fit, in the order last read"
        );
        let (_, given) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        assert_eq!(given, named(&["c.txt", "d.txt", "a.txt"]), "asked about what fits alone");
    }

    #[tokio::test]
    async fn the_older_messages_are_replaced_and_what_was_given_given_again() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let skill = an_agent_with_a_skill_given(&world, &mut agent_channel).await;
        let line = ThreadId::line(world.session.channels()[0].id());
        let before = agent_channel.state().record.transcript.digest(line).unwrap();
        let strategy = Arc::new(Scripted::default());
        let compactor = compactor(&strategy, vec![Arc::new(Restorer(Some(skill)))]);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction,
            Some(Compaction {
                replaced: 3,
                kept: 1,
                given_again: vec!["workspace release-notes".to_string()],
                not_needed: Vec::new(),
                no_room: Vec::new(),
                lost: 0
            })
        );
        let (part, given) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        let asked: Vec<_> = part.iter().filter_map(|m| m.content.clone()).collect();
        assert!(
            asked.iter().any(|t| t == "u1")
                && asked.iter().any(|t| t == A1)
                && !asked.iter().any(|t| t == "u2"),
            "the older messages, not those kept: {asked:?}"
        );
        assert_eq!(given, ["workspace release-notes"], "told what is given again");

        assert_eq!(texts(&agent_channel, line), [SUMMARY, GIVEN, "u2"]);
        let transcript = &agent_channel.state().record.transcript;
        assert!(
            transcript
                .entries(line)
                .nth(1)
                .and_then(|n| n.entry.knowledge())
                .and_then(|source| source.about::<Workspace>())
                .is_some_and(|(s, _)| s == skill),
            "the skill as given"
        );
        assert!(transcript.prefix(&before).is_some(), "what it saw before stays");
        let replacement = transcript.messages(line);
        let under_way = agent_channel.state().turn(line).map(|t| t.work.turn_id);
        assert_eq!(
            replacement[0].turn_id, None,
            "a summary of what precedes the turn alone is no turn's (issue 284)"
        );
        let summarised = Classification::join_all([
            &Classification::PUBLIC,
            &Classification::general(Confidentiality::Internal),
        ]);
        assert_eq!(
            Some(replacement[0].classification.clone()),
            summarised,
            "classified by what it replaces"
        );
        assert_eq!(replacement[1].turn_id, under_way, "what is given again is given in the turn");
        assert!(
            matches!(replacement[1].sender_id, ActorId::User(_))
                && replacement[1].sender_name == "alice",
            "as alice's, who gave it (issue 539)"
        );
        let knowledge = &agent_channel.state().turn(line).unwrap().work.context.frame.knowledge;
        assert!(
            knowledge
                .iter()
                .any(|k| k.source.about::<Workspace>().is_some_and(|(s, _)| s == skill)),
            "the turn has read it"
        );
        let usage = agent_channel.state().thread(line).and_then(|part| part.used);
        let usage = usage.expect("the replacement's calls");
        assert_eq!(
            (usage.calls, usage.prompt_tokens, usage.completion_tokens),
            (2, 40 + 20, 8 + 2),
            "the replacement's call counts, and the further call of its strategy (issue 514)"
        );
    }

    /// Issue 537: a prompt part given into the transcript before the cut is carried over - its
    /// strategy is not asked about it, it stands after the summary as it stood, and it counts as
    /// kept, not as replaced.
    #[tokio::test]
    async fn a_part_given_before_the_cut_is_carried_over_and_not_summarised() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let heard = |text: &str| Message {
            content: Some(text.to_string()),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![heard("u1")]);
        let mut turn = workspace_turn(&world, &mut agent_channel);
        turn.record_context(
            vec![PromptPart {
                text: RULES.to_string(),
                placement: Placement::Given { component: "rules".to_string() },
                classification: Some(Classification::PUBLIC),
            }],
            Vec::new(),
        );
        drop(turn);
        agent_channel.said(
            ThreadId::line(world.session.channels()[0].id()),
            Message {
                sender_id: ActorId::Agent(world.agent),
                role: MessageRole::Assistant,
                ..heard("a1")
            },
        );
        let answered = agent_channel
            .thread_mut(ThreadId::line(world.session.channels()[0].id()))
            .turn
            .take()
            .unwrap()
            .work
            .turn_id;
        agent_channel.finish_turn(ThreadId::line(world.session.channels()[0].id()), answered);
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![heard("u2")]);
        let strategy = Arc::new(Scripted::default());
        let compactor = compactor(&strategy, Vec::new());

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction.map(|c| (c.replaced, c.kept)),
            Some((2, 2)),
            "the part kept, not replaced"
        );
        let (part, _) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        let asked: Vec<_> = part.iter().filter_map(|m| m.content.clone()).collect();
        assert_eq!(asked, ["u1", "a1"], "the strategy is not asked about the part");
        assert_eq!(
            texts(&agent_channel, ThreadId::line(world.session.channels()[0].id())),
            [SUMMARY, RULES, "u2"],
            "the part after the summary, as it stood"
        );
    }

    /// Issue 323: what can no longer be given where the agent is - a skill deleted meanwhile - is
    /// not given again, and the owners are told how much.
    #[tokio::test]
    async fn what_can_no_longer_be_given_is_counted_as_lost() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        an_agent_with_a_skill_given(&world, &mut agent_channel).await;
        // Deleted meanwhile: its restorer gives it no more.
        let strategy = Arc::new(Scripted::default());
        let compactor = compactor(&strategy, vec![Arc::new(Restorer(None))]);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction,
            Some(Compaction {
                replaced: 3,
                kept: 1,
                given_again: Vec::new(),
                not_needed: Vec::new(),
                no_room: Vec::new(),
                lost: 1
            })
        );
        let (_, given) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        assert!(given.is_empty(), "nothing is given again");
        assert_eq!(
            texts(&agent_channel, ThreadId::line(world.session.channels()[0].id())),
            [SUMMARY, "u2"]
        );
    }

    /// What a restorer gives that was not asked of it - another entity than any given - is not
    /// given again, and what was asked of it is lost.
    #[tokio::test]
    async fn what_a_restorer_gives_that_was_not_wanted_is_left_out() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        an_agent_with_a_skill_given(&world, &mut agent_channel).await;
        let strategy = Arc::new(Scripted::default());
        let other = WorkspaceId::new();
        let compactor = compactor(&strategy, vec![Arc::new(Restorer(Some(other)))]);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction.map(|c| (c.given_again, c.lost)),
            Some((Vec::new(), 1)),
            "the one wanted lost, the other not given"
        );
        assert_eq!(
            texts(&agent_channel, ThreadId::line(world.session.channels()[0].id())),
            [SUMMARY, "u2"]
        );
    }

    /// Issue 413: what the agent no longer needs, as its strategy answers - a skill of a task
    /// that is over -, is not given again, and the owners are told so.
    #[tokio::test]
    async fn what_is_no_longer_needed_is_not_given_again() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let skill = an_agent_with_a_skill_given(&world, &mut agent_channel).await;
        let strategy = Arc::new(Scripted::needing_nothing());
        let compactor = compactor(&strategy, vec![Arc::new(Restorer(Some(skill)))]);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction,
            Some(Compaction {
                replaced: 3,
                kept: 1,
                given_again: Vec::new(),
                not_needed: vec!["workspace release-notes".to_string()],
                no_room: Vec::new(),
                lost: 0
            })
        );
        let (_, given) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        assert_eq!(given, ["workspace release-notes"], "asked about what can be given again");
        assert_eq!(
            texts(&agent_channel, ThreadId::line(world.session.channels()[0].id())),
            [SUMMARY, "u2"],
            "the summary alone"
        );
    }

    #[tokio::test]
    async fn what_cannot_be_shortened_is_left_as_it_is() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let u1 = Message {
            content: Some("u1".to_string()),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![u1]);
        let before = agent_channel
            .state()
            .record
            .transcript
            .digest(ThreadId::line(world.session.channels()[0].id()));
        let strategy = Arc::new(Scripted::default());
        let compactor = Compactor::new(Arc::<Scripted>::clone(&strategy), Vec::new(), 0.25, 0.25);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let compaction =
            compacted(&compactor, &mut turn).await.expect("nothing to do is no failure");
        drop(turn);

        assert_eq!(compaction, None);
        assert_eq!(strategy.times_asked(), 0, "its strategy was not asked");
        assert_eq!(
            agent_channel
                .state()
                .record
                .transcript
                .digest(ThreadId::line(world.session.channels()[0].id())),
            before
        );
    }

    #[tokio::test]
    async fn a_strategy_that_fails_leaves_the_context_as_it_is() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let skill = an_agent_with_a_skill_given(&world, &mut agent_channel).await;
        let before = agent_channel
            .state()
            .record
            .transcript
            .digest(ThreadId::line(world.session.channels()[0].id()));
        let strategy = Arc::new(Scripted::failing(|| CompactionError::NoSummary));
        let compactor = compactor(&strategy, vec![Arc::new(Restorer(Some(skill)))]);

        let mut turn = workspace_turn(&world, &mut agent_channel);
        let failed = compacted(&compactor, &mut turn).await;
        drop(turn);

        assert!(matches!(failed, Err(CompactionError::NoSummary)), "{failed:?}");
        assert_eq!(
            agent_channel
                .state()
                .record
                .transcript
                .digest(ThreadId::line(world.session.channels()[0].id())),
            before,
            "nothing was changed"
        );
    }

    #[tokio::test]
    async fn a_replacement_of_a_part_of_the_turn_under_way_is_the_turns() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let u1 = Message {
            content: Some("u1".to_string()),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![u1]);
        let compactor = compactor(&Arc::new(Scripted::default()), Vec::new());
        let mut turn = workspace_turn(&world, &mut agent_channel);
        two_calls(&mut turn, world.agent);
        let under_way = turn.turn_id();
        let label = turn.situation().label();
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction.map(|c| (c.replaced, c.kept)),
            Some((3, 2)),
            "the turn's input and first call replaced, its newest call kept with its result"
        );
        let replacement = &agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::line(world.session.channels()[0].id()))[0];
        assert_eq!(
            replacement.turn_id,
            Some(under_way),
            "it holds what the turn read: the turn's (issue 284)"
        );
        assert_eq!(replacement.classification, label, "as the turn writes");
    }

    /// Issue 430: the strategy is given the times of messages in the time zone of the turn, as the
    /// turn's own model is - not in UTC.
    #[tokio::test]
    async fn the_times_of_messages_are_given_in_the_time_zone_of_the_turn() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let u1 = Message {
            sender_id: ActorId::User(UserId::new()),
            sender_name: "alice".to_string(),
            content: Some("u1".to_string()),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        let written = u1.timestamp;
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![u1]);
        let marking = ModelProfile {
            sender_format: SenderFormat::Prefix,
            message_times: true,
            ..ModelProfile::default()
        };
        let berlin = TimeZone::new("Europe/Berlin").unwrap();
        let channel = &world.session.channels()[0];
        agent_channel.begin_turn(
            ThreadId::line(channel.id()),
            Work::new(
                EventContext::new(world.session.id(), channel.id(), ActorId::None, String::new()),
                None,
                channel.classification(),
                berlin,
            )
            .given_as(marking),
        );
        let strategy = Arc::new(Scripted::default());
        let compactor = compactor(&strategy, Vec::new());
        let runtime = agent_runtime(participant_runtime_in(channel, ActorId::Agent(world.agent)));
        let line = ThreadId::line(channel.id());
        let mut turn =
            TurnUnderWay::of(&mut agent_channel, line, runtime).expect("a turn was begun");
        two_calls(&mut turn, world.agent);
        compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        let (part, _) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        assert_eq!(
            part[0].content,
            Some(format!("@alice ({}): u1", berlin.format(written))),
            "in Berlin's time, as the turn's model is given it"
        );
    }

    /// Issue 389: a skill the turn under way loaded in the part replaced is given again, though a
    /// later message of the turn is kept - it is found where its text stands, not in what the turn
    /// read since.
    #[tokio::test]
    async fn a_skill_loaded_in_the_part_replaced_is_given_again_though_its_turn_goes_on() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let u1 = Message {
            content: Some("u1".to_string()),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![u1]);
        let skill = WorkspaceId::new();
        let compactor =
            compactor(&Arc::new(Scripted::default()), vec![Arc::new(Restorer(Some(skill)))]);
        let mut turn = workspace_turn(&world, &mut agent_channel);
        let said = |content: &str, role| Message {
            sender_id: ActorId::Agent(world.agent),
            role,
            content: Some(content.repeat(40)),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        turn.record_said(said("a", MessageRole::Assistant));
        turn.record_said(said("r", MessageRole::Tool));
        // Loaded by the call of `a`: given after its result, in the agent's name.
        turn.record_given(
            Message {
                sender_id: ActorId::Agent(world.agent),
                content: Some(GIVEN.to_string()),
                role: MessageRole::System,
                classification: Classification::general(Confidentiality::Internal),
                ..make_message(MessageId::new())
            },
            Some(knowledge(&world, skill)),
        );
        turn.record_said(said("b", MessageRole::Assistant));
        turn.record_said(said("s", MessageRole::Tool));
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction.map(|c| (c.replaced, c.kept, c.given_again)),
            Some((4, 2, vec!["workspace release-notes".to_string()])),
            "its text was replaced: given again"
        );
        assert_eq!(
            texts(&agent_channel, ThreadId::line(world.session.channels()[0].id()))[1],
            GIVEN,
            "after the replacement"
        );
        assert_eq!(
            agent_channel
                .state()
                .record
                .transcript
                .messages(ThreadId::line(world.session.channels()[0].id()))[1]
                .sender_id,
            ActorId::Agent(world.agent),
            "as the agent's, which loaded it"
        );
    }

    /// What was given without being knowledge - an earlier summary, say - is replaced with the
    /// rest: nobody gives it again (issue 389).
    #[tokio::test]
    async fn what_was_given_without_being_knowledge_is_replaced() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let u1 = Message {
            content: Some("u1".to_string()),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        agent_channel.perceive(ThreadId::line(world.session.channels()[0].id()), vec![u1]);
        let strategy = Arc::new(Scripted::default());
        let compactor = compactor(&strategy, vec![Arc::new(Restorer(None))]);
        let mut turn = workspace_turn(&world, &mut agent_channel);
        turn.record_given(
            Message {
                content: Some("read this".repeat(40)),
                role: MessageRole::System,
                classification: Classification::PUBLIC,
                ..make_message(MessageId::new())
            },
            None,
        );
        two_calls(&mut turn, world.agent);
        let compaction = compacted(&compactor, &mut turn).await.expect("compacted");
        drop(turn);

        assert_eq!(
            compaction.map(|c| (c.given_again, c.lost)),
            Some((Vec::new(), 0)),
            "nothing to give again, nothing lost"
        );
        let (part, _) = strategy.asked.lock().unwrap().pop().expect("its strategy was asked");
        assert!(
            part.iter().any(|m| m.content.as_deref().is_some_and(|c| c.starts_with("read this"))),
            "it was replaced"
        );
    }

    #[test]
    fn a_share_of_the_context_is_rounded_down_to_a_token() {
        assert_eq!(share_of(0.25, 1000), 250);
        assert_eq!(share_of(0.25, 1001), 250);
    }
}
