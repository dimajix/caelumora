//! How the turn follows its course as a step ends, and how its plan is worded for the model
//! (issues 668, 688): the course goes on by its own transitions (`Course::answered`,
//! `Course::collected`) and returns what happened, and the turn places the instructions of its
//! plan for the model, tells the steps finished and begun, and decides its end (`follow`). The
//! instructions are worded here, in one place (`plan_instruction`), by whose texts a plan whose
//! instructions a compaction replaced is found and named again (`name_plan_again`).

use crate::turn::TurnUnderWay;
use crate::NAMESPACE;
use anyhow::Result;
use caelumora_domain::actor::ActorEvent;
use caelumora_domain::context::PromptAt;
use caelumora_domain::course::CourseEvent;
use caelumora_domain::digest::{prompt, Digest};
use caelumora_domain::message::MessageRole;
use caelumora_domain::plan::{Plan, PlanProgress, PlanStep};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::tool::ToolCallState;
use caelumora_domain::turn::Ending;
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::HashSet;

impl TurnUnderWay<'_> {
    /// The plan in play and where it stands, if any.
    pub(crate) fn plan(&self) -> Option<(&Plan, PlanProgress)> {
        self.course().plan()
    }

    /// Whether what the model produces now is internal (`Course::internal`): a step of a plan
    /// under way, not the final answer after the last one - kept in the transcript and the history,
    /// and said marked so (`Message::internal`).
    pub(crate) fn internal(&self) -> bool {
        self.course().internal()
    }

    /// The model answered without calling a tool: the course goes on as it says
    /// (`Course::answered`) - the plain loop's answer, or the plan's final answer, ends the turn;
    /// a step of the plan in play is finished, and the next one begins, or the final answer -,
    /// and the turn follows it (`follow`). Returns the events to announce, in order.
    ///
    /// # Errors
    /// If the instruction for the plan cannot be worded: nothing changes then.
    pub(crate) fn answered(&mut self) -> Result<Vec<ActorEvent>> {
        let texts = self.situation().texts();
        let course = self.course_mut();
        let went = course.answered(|plan, at| plan_instruction(&texts, plan, at))?;
        Ok(self.follow(went))
    }

    /// A tool step of `calls` was collected, its tool message said (`collect_step`): the course
    /// takes what its successful calls ask of it (`Course::collected`) - a plan adopted, steps
    /// added to the plan in play, the turn's end -, and the turn follows it (`follow`). Returns
    /// the events to announce, in order.
    ///
    /// # Errors
    /// As `answered`.
    pub(crate) fn collected(&mut self, calls: &[ToolCallState]) -> Result<Vec<ActorEvent>> {
        let texts = self.situation().texts();
        let course = self.course_mut();
        let went = course.collected(calls, |plan, at| plan_instruction(&texts, plan, at))?;
        Ok(self.follow(went))
    }

    /// Follows what happened in its course as it went on (`went`), in order: the instruction for a
    /// step of the plan, or for its final answer, is given to the model - as system text placed
    /// after the turn's messages so far (`place_turn_prompt`, issue 49), given as a user message
    /// where the model keeps system messages only at the start -, and the turn's end decided.
    /// Returns the events to announce: a step finished or begun - the final answer is no step.
    fn follow(&mut self, went: Vec<CourseEvent>) -> Vec<ActorEvent> {
        let turn_id = self.turn_id();
        let mut events = Vec::new();
        for event in went {
            match event {
                CourseEvent::StepFinished { step_index, total_steps, description } => {
                    events.push(ActorEvent::PlanStepFinished {
                        turn_id,
                        step_index,
                        total_steps,
                        description,
                    });
                }
                CourseEvent::StepStarted { step_index, total_steps, description, instruction } => {
                    self.place_turn_prompt(MessageRole::System, instruction);
                    events.push(ActorEvent::PlanStepStarted {
                        turn_id,
                        step_index,
                        total_steps,
                        description,
                    });
                }
                CourseEvent::Finalizing { instruction } => {
                    self.place_turn_prompt(MessageRole::System, instruction);
                }
                CourseEvent::Ends { then } => {
                    self.end_as(Ending::Done { then });
                }
            }
        }
        events
    }

    /// Names the plan in play again after a compaction (issue 284), whose
    /// replacement ends at `replaced` - where the parts placed after what it
    /// replaced were carried. If an instruction of the plan was among them,
    /// its `create_plan` call was replaced as well, and the model no longer
    /// knows its plan: the instructions carried there are dropped, and the
    /// current one is replaced, where it stands, by the plan's overview -
    /// which steps are done, which is under way - followed by it. Nothing
    /// without a plan, or with every instruction of it kept where it was.
    ///
    /// The plan's parts are told by their text, which is the plan's state's
    /// (`plan_texts`); a part placed for a plan before it was extended is
    /// not, and stays where it was carried. Both are worded before anything
    /// is compacted (`plan_wording`): `wording`.
    pub(super) fn name_plan_again(
        &mut self,
        replaced: Option<Digest>,
        wording: Option<PlanWording>,
    ) {
        let Some((texts, overview)) = wording else { return };
        let prompts = &self.current().work.context.frame.prompts;
        let of_plan: Vec<usize> = prompts
            .iter()
            .enumerate()
            .filter(|(_, part)| texts.contains(&part.text))
            .map(|(at, _)| at)
            .collect();
        let Some(&current) = of_plan.last() else { return };
        let replaced = PromptAt::after(replaced);
        if !of_plan.iter().any(|&at| prompts[at].at == replaced) {
            return;
        }
        let stood = prompts[current].at;
        let dropped: HashSet<usize> =
            of_plan.into_iter().filter(|&at| at == current || prompts[at].at == replaced).collect();
        let kept = prompts
            .iter()
            .enumerate()
            .filter(|(at, _)| !dropped.contains(at))
            .map(|(_, part)| part.clone())
            .collect();
        self.current_mut().work.context.frame.prompts = kept;
        let label = self.situation().label();
        let overview = self.keep_prompt(MessageRole::System, overview, stood, Some(label));
        self.current_mut().work.context.frame.prompts.push(overview);
    }

    /// What naming the plan in play again takes (`name_plan_again`), worded
    /// before the context is compacted: the digests of every text of the
    /// plan, and its overview where it stands; `None` without a plan.
    ///
    /// # Errors
    /// `PromptError` if one of them cannot be had.
    pub(super) fn plan_wording(&self) -> Result<Option<PlanWording>, PromptError> {
        let Some((plan, progress)) = self.plan() else { return Ok(None) };
        let prompts = &self.situation().texts();
        let texts = plan_texts(prompts, plan)?.iter().map(|text| prompt(text)).collect();
        Ok(Some((texts, plan_overview_instruction(prompts, plan, progress)?)))
    }
}

/// The digests of every text of a plan, and its overview where it stands
/// (`TurnUnderWay::plan_wording`).
pub(super) type PlanWording = (HashSet<Digest>, String);

/// The text `key` of `prompts` for a plan (issue 57), rendered with
/// `values`.
fn plan_text(
    prompts: &PromptTexts,
    key: &str,
    values: impl Serialize,
) -> Result<String, PromptError> {
    prompts.render(&format!("{NAMESPACE}.plan.{key}"), values)
}

/// The instruction for `plan` where it stands, `at` (issue 688): to work on its step, or to write
/// its final answer - what the course has the model given as it moves on (`Course::answered`,
/// `Course::collected`), and so among the texts a plan is told by (`plan_texts`).
fn plan_instruction(
    prompts: &PromptTexts,
    plan: &Plan,
    at: PlanProgress,
) -> Result<String, PromptError> {
    let PlanProgress::Step(index) = at else { return plan_finalize_instruction(prompts, plan) };
    match plan.steps.get(index) {
        Some(step) => plan_step_instruction(prompts, index + 1, plan.steps.len(), step),
        None => plan_finalize_instruction(prompts, plan),
    }
}

/// The instruction to work on step `step_number` of `total_steps`.
fn plan_step_instruction(
    prompts: &PromptTexts,
    step_number: usize,
    total_steps: usize,
    step: &PlanStep,
) -> Result<String, PromptError> {
    plan_text(
        prompts,
        "step",
        context! { number => step_number, total => total_steps, description => &step.description },
    )
}

/// The instruction to write the final answer once every step of `plan` is
/// done.
fn plan_finalize_instruction(prompts: &PromptTexts, plan: &Plan) -> Result<String, PromptError> {
    plan_text(
        prompts,
        "finalize",
        context! { steps => plan.steps.iter().map(|s| s.description.clone()).collect::<Vec<_>>() },
    )
}

/// The plan named again after a compaction (issue 284): its steps, each
/// marked done, under way or to do, then the instruction for the step under
/// way - or, finalizing, the instruction to write the final answer, which
/// recaps the steps itself.
fn plan_overview_instruction(
    prompts: &PromptTexts,
    plan: &Plan,
    progress: PlanProgress,
) -> Result<String, PromptError> {
    let PlanProgress::Step(current) = progress else {
        return plan_finalize_instruction(prompts, plan);
    };
    let Some(step) = plan.steps.get(current) else {
        return plan_finalize_instruction(prompts, plan);
    };
    let steps: Vec<_> = plan
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let state = match i.cmp(&current) {
                Ordering::Less => "done",
                Ordering::Equal => "under_way",
                Ordering::Greater => "to_do",
            };
            context! { state, description => &s.description }
        })
        .collect();
    let instruction = plan_step_instruction(prompts, current + 1, plan.steps.len(), step)?;
    plan_text(prompts, "overview", context! { summary => &plan.summary, steps, instruction })
}

/// Every text `plan` is given to the model as: each step's instruction,
/// the one to finalize, and its overview at each step.
fn plan_texts(prompts: &PromptTexts, plan: &Plan) -> Result<Vec<String>, PromptError> {
    let total = plan.steps.len();
    let mut texts = Vec::with_capacity(2 * total + 1);
    for at in (0..total).map(PlanProgress::Step) {
        texts.push(plan_instruction(prompts, plan, at)?);
        texts.push(plan_overview_instruction(prompts, plan, at)?);
    }
    texts.push(plan_instruction(prompts, plan, PlanProgress::Finalizing)?);
    Ok(texts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn::testing::{message, seen};
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_body::telling::Telling;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::{AgentChannelState, AgentId, BranchReplacement};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::context::ModelProfile;
    use caelumora_domain::context::{ContextItem, Placement, PromptAt, PromptPart};
    use caelumora_domain::course::testing::{asking, proposing};
    use caelumora_domain::course::{Landing, Steering};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::work::Work;

    /// Has `turn` adopt a plan of `steps`, as a tool step whose `create_plan` call succeeded
    /// is collected; the events to announce.
    fn adopt(turn: &mut TurnUnderWay, steps: &[&str]) -> Vec<ActorEvent> {
        turn.collected(&[proposing(steps)]).unwrap()
    }

    /// Where the plan of `turn` stands.
    fn at(turn: &TurnUnderWay) -> Option<PlanProgress> {
        turn.plan().map(|(_, at)| at)
    }

    /// What the model of `turn` is given, as role and text.
    fn given(turn: &mut TurnUnderWay) -> Vec<(MessageRole, String)> {
        turn.model_request()
            .unwrap()
            .messages
            .into_iter()
            .map(|m| (m.role, m.content.unwrap_or_default()))
            .collect()
    }

    #[test]
    fn a_plan_adopted_begins_with_its_first_step_and_a_converged_one_moves_to_the_next() {
        let mut state = AgentChannelState::default();
        state.record.transcript.push(
            ThreadId::default(),
            Message { content: Some("do it".to_string()), ..make_message(MessageId::new()) },
        );
        let mut agent_channel = AgentChannel::new(state);
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        turn.set_context(Vec::new(), Vec::new());
        let kinds = |events: &[ActorEvent]| events.iter().map(ActorEvent::kind).collect::<Vec<_>>();
        assert_eq!(kinds(&adopt(&mut turn, &["first", "second"])), ["PlanStepStarted"]);
        assert_eq!(at(&turn), Some(PlanProgress::Step(0)));

        let moved = turn.answered().unwrap();

        assert_eq!(at(&turn), Some(PlanProgress::Step(1)));
        assert!(turn.ending().is_none(), "the turn goes on");
        assert!(
            turn.agent_channel()
                .state()
                .record
                .transcript
                .messages(ThreadId::default())
                .iter()
                .all(|m| m.turn_id != Some(turn.turn_id())),
            "the instruction is no message of the turn"
        );
        let (role, text) = given(&mut turn).pop().expect("the instruction is given to the model");
        assert_eq!(
            role,
            MessageRole::User,
            "a system message in the middle, given as a user message"
        );
        assert!(text.contains("second"));
        assert_eq!(kinds(&moved), ["PlanStepFinished", "PlanStepStarted"]);
        match &moved[1] {
            ActorEvent::PlanStepStarted { turn_id, step_index, total_steps, description } => {
                assert_eq!((*step_index, *total_steps, description.as_str()), (1, 2, "second"));
                assert_eq!(*turn_id, turn.turn_id(), "of the turn");
            }
            other => panic!("expected PlanStepStarted, got {other:?}"),
        }
    }

    #[test]
    fn a_plan_finalizes_once_its_steps_are_done_and_its_final_answer_ends_the_turn() {
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        assert!(turn.answered().unwrap().is_empty(), "no plan, nothing to move on");
        assert_eq!(
            turn.ending(),
            Some(Ending::Done { then: Landing::Awake }),
            "the answer is done"
        );

        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        adopt(&mut turn, &["first", "second"]);
        assert!(turn.internal(), "a step of a plan is internal");
        turn.answered().unwrap();
        let kinds =
            |events: Vec<ActorEvent>| events.iter().map(ActorEvent::kind).collect::<Vec<_>>();
        assert_eq!(kinds(turn.answered().unwrap()), ["PlanStepFinished"], "finalizing is no step");
        assert_eq!(at(&turn), Some(PlanProgress::Finalizing));
        assert!(!turn.internal(), "the final answer is not internal");
        let (_, text) =
            given(&mut turn).pop().expect("the instruction to finalize is given to the model");
        assert!(text.contains("completed every step"));
        assert!(turn.ending().is_none());
        assert!(turn.answered().unwrap().is_empty());
        assert_eq!(turn.ending(), Some(Ending::Done { then: Landing::Awake }), "the plan is over");
    }

    /// A call that ends the turn with its step decides the turn's end as it asks, once its step
    /// is collected.
    #[test]
    fn a_call_that_ends_the_turn_decides_its_end() {
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let bye = asking("bye", Some(Steering::End { then: Landing::Asleep }));
        assert!(turn.collected(&[bye]).unwrap().is_empty(), "nothing to announce");
        assert_eq!(turn.ending(), Some(Ending::Done { then: Landing::Asleep }));
    }

    #[tokio::test]
    async fn plan_instructions_are_given_where_they_were_placed_and_not_kept_for_later_turns() {
        use caelumora_domain::context::SystemMessages;
        use MessageRole::{Assistant, System, User};
        let agent = AgentId::new();
        let text = |role: MessageRole, content: &str| Message {
            sender_id: ActorId::Agent(agent),
            role,
            content: Some(content.to_string()),
            ..make_message(MessageId::new())
        };
        let mut state = AgentChannelState::default();
        state.record.transcript.push(
            ThreadId::default(),
            Message { sender_id: ActorId::None, ..text(MessageRole::User, "do it") },
        );
        let mut agent_channel = AgentChannel::new(state);
        let step = text(MessageRole::Assistant, "step done");
        let answer = text(MessageRole::Assistant, "all done");
        let keeps_system =
            ModelProfile { system_messages: SystemMessages::Anywhere, ..ModelProfile::default() };
        let answer = {
            agent_channel.begin_turn(
                ThreadId::default(),
                Work::new(
                    EventContext::default(),
                    None,
                    Classification::default(),
                    Default::default(),
                )
                .given_as(keeps_system),
            );
            let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel);
            turn.set_context(
                vec![PromptPart {
                    text: "Be brief.".to_string(),
                    placement: Placement::Frame {
                        at: PromptAt::Start,
                        role: MessageRole::System,
                        component: None,
                    },
                    classification: None,
                }],
                Vec::new(),
            );
            adopt(&mut turn, &["only"]);
            let mut internal = step.clone();
            internal.internal = true;
            turn.said(internal);
            turn.answered().unwrap();
            let roles = given(&mut turn).into_iter().map(|(role, _)| role).collect::<Vec<_>>();
            assert_eq!(
                roles,
                [System, User, System, Assistant, System],
                "a model that keeps them in place is given system messages"
            );
            let answer = turn.said(answer.clone());
            turn.commit(false, &mut Telling::default());
            answer
        };

        let recorded = seen(&agent_channel, agent, &answer).expect("the agent produced it");
        let order = recorded
            .iter()
            .map(|item| match item {
                ContextItem::Prompt { text, .. } => {
                    text.lines().next().unwrap_or_default().to_string()
                }
                ContextItem::Conversation { message } => {
                    message.content.clone().unwrap_or_default()
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            order,
            [
                "Be brief.",
                "do it",
                "Step 1 of 1: only",
                "step done",
                "You have completed every step of the plan:"
            ],
            "each instruction where it was given"
        );
        assert_eq!(
            agent_channel.state().record.transcript.messages(ThreadId::default()).len(),
            3,
            "the instructions are not in the transcript"
        );

        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(EventContext::default(), None, Classification::default(), Default::default())
                .given_as(keeps_system),
        );
        let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel);
        turn.set_context(Vec::new(), Vec::new());
        assert_eq!(given(&mut turn).len(), 3, "a later turn is not given them");
    }

    #[test]
    fn a_new_turn_clears_a_stale_plan() {
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        adopt(&mut turn, &["step 1"]);
        assert!(turn.plan().is_some());

        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        assert!(turn.plan().is_none());
    }

    #[test]
    fn a_plan_whose_instructions_were_replaced_is_named_again_where_its_step_stood() {
        let mut state = AgentChannelState::default();
        state.record.transcript.push(
            ThreadId::default(),
            Message { content: Some("do it".to_string()), ..make_message(MessageId::new()) },
        );
        let mut agent_channel = AgentChannel::new(state);
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        turn.set_context(Vec::new(), Vec::new());
        adopt(&mut turn, &["first", "second"]);
        turn.said(message("did the first"));
        turn.answered().unwrap();
        turn.said(message("working on the second"));
        let at_first = turn
            .agent_channel()
            .state()
            .record
            .transcript
            .entries(ThreadId::default())
            .next()
            .map(|node| node.digest);
        turn.compact(BranchReplacement {
            messages: vec![(message("summary"), None)],
            further_calls: Vec::new(),
            keep_from: at_first,
        })
        .expect("compacted");
        assert_eq!(
            given(&mut turn).len(),
            6,
            "nothing of the plan was replaced, so it is not named again: {:?}",
            given(&mut turn)
        );

        // From its last message: the head is where the compaction's part ends.
        let kept_from = turn
            .agent_channel()
            .state()
            .record
            .transcript
            .entries(ThreadId::default())
            .rev()
            .find(|node| node.entry.message().is_some())
            .map(|node| node.digest);
        turn.compact(BranchReplacement {
            messages: vec![(message("summary again"), None)],
            further_calls: Vec::new(),
            keep_from: kept_from,
        })
        .expect("compacted");
        let texts: Vec<String> = given(&mut turn).into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts.len(), 3, "the summary, the plan named again, what was kept: {texts:?}");
        assert_eq!(texts[0], "summary again");
        assert!(texts[1].starts_with("You are carrying out a plan: do the thing\n1. [done] first\n2. [under way] second\n\nStep 2 of 2: second"), "{}", texts[1]);
        assert_eq!(texts[2], "working on the second");
    }
}
