//! How the course of a turn goes on as a step ends, and how its plan is worded for the model
//! (issue 668): an answer without calls ends the plain loop or a step of the plan in play, and the
//! plan moves on - the instruction for its next step placed for the model, or the final answer
//! asked for -; a tool step collected takes what its successful calls ask of the course
//! (`Steering`): it adopts the plans they propose and ends the turn where one asks it to; and a
//! plan whose instructions a compaction replaced is named again (`name_plan_again`). What the
//! course keeps is the domain's (`Course`); the tools themselves change nothing of the turn.

use super::TurnUnderWay;
use crate::prompt::NAMESPACE;
use caelumora_domain::actor::ActorEvent;
use caelumora_domain::context::PromptAt;
use caelumora_domain::course::{Course, Ending, Landing, Loop, Steering};
use caelumora_domain::digest::{prompt, Digest};
use caelumora_domain::message::MessageRole;
use caelumora_domain::plan::{Plan, PlanProgress, PlanStep};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::tool::ToolCallState;
use caelumora_domain::turn::TurnState;
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::mem;

impl TurnUnderWay<'_> {
    /// The plan in play and where it stands, if any.
    pub(crate) fn plan(&self) -> Option<(&Plan, PlanProgress)> {
        self.current().course()?.plan()
    }

    /// Whether what the model produces now is internal (`Course::internal`): a step of a plan
    /// under way, not the final answer after the last one - kept in the transcript, not in the
    /// history, and published as intermediate.
    pub(crate) fn internal(&self) -> bool {
        self.current().course().is_some_and(Course::internal)
    }

    /// The model answered without calling a tool: the plain loop's answer, or the plan's final
    /// answer, is done, and the turn is to end (`Ending::Done`); a step of the plan under way is
    /// finished - announced as `PlanStepFinished` - and the next one begins, or the final answer
    /// is asked for (`advance`). Returns the events to announce, in order.
    ///
    /// # Errors
    /// As `advance`.
    pub(crate) fn answered(&mut self) -> Result<Vec<ActorEvent>, PromptError> {
        let Some((plan, PlanProgress::Step(step_index))) = self.plan() else {
            self.end_as(Ending::Done { then: Landing::Awake });
            return Ok(Vec::new());
        };
        let total_steps = plan.steps.len();
        let description =
            plan.steps.get(step_index).map(|s| s.description.clone()).unwrap_or_default();
        let mut events = vec![ActorEvent::PlanStepFinished {
            turn_id: self.turn_id(),
            step_index,
            total_steps,
            description,
        }];
        events.extend(self.advance(step_index + 1)?);
        Ok(events)
    }

    /// A tool step of `calls` was collected, its tool message said (`TurnUnderWay::close_step`):
    /// what its successful calls ask of the course (`ToolCallResult::steering`) is taken, in their
    /// order - a plan adopted, or steps added to the plan in play (`adopt`) -, then the turn's end
    /// decided as the last call that ends it says. Returns the events to announce.
    ///
    /// # Errors
    /// As `advance`.
    pub(crate) fn collected(
        &mut self,
        calls: &[ToolCallState],
    ) -> Result<Vec<ActorEvent>, PromptError> {
        let mut events = Vec::new();
        let mut ends = None;
        for call in calls {
            match steering(call) {
                Some(Steering::Plan(plan)) => events.extend(self.adopt(plan.clone())?),
                Some(Steering::End { then }) => ends = Some(*then),
                None => {}
            }
        }
        if let Some(then) = ends {
            self.end_as(Ending::Done { then });
        }
        Ok(events)
    }

    /// Adopts `proposed`: as the plan of the plain loop, beginning with its first step, or as
    /// steps added to the plan in play, its summary the new one - worked on at once if it was
    /// finalizing, else once the step under way is finished.
    fn adopt(&mut self, proposed: Plan) -> Result<Option<ActorEvent>, PromptError> {
        let Some(course) = self.current_mut().course_mut() else { return Ok(None) };
        match course {
            Course::Loop(_) => {
                *course = Course::Plan {
                    plan: proposed,
                    at: PlanProgress::Step(0),
                    inner: Loop::default(),
                };
                self.advance(0)
            }
            Course::Plan { plan, at, .. } => {
                let start = plan.steps.len();
                plan.summary = proposed.summary;
                plan.steps.extend(proposed.steps);
                match at {
                    PlanProgress::Finalizing => self.advance(start),
                    PlanProgress::Step(_) => Ok(None),
                }
            }
        }
    }

    /// Moves the plan on to step `next`: gives the model the instruction for it and returns the
    /// `PlanStepStarted` to announce - or, with no such step, gives it the instruction to write
    /// the final answer, which is no step and announces nothing (an empty plan finalizes at once).
    /// Each runs a loop of its own, which may call the model as often as a turn without a plan
    /// (issue 412). The instructions are system text placed after the turn's messages so far
    /// (`place_turn_prompt`, issue 49): where the model keeps system messages only at the start,
    /// they are given as user messages.
    ///
    /// # Errors
    /// `PromptError` if the instruction cannot be had; nothing changes then.
    fn advance(&mut self, next: usize) -> Result<Option<ActorEvent>, PromptError> {
        let Some((plan, _)) = self.plan() else { return Ok(None) };
        let texts = self.situation().texts();
        let total_steps = plan.steps.len();
        let step = plan.steps.get(next).cloned();
        let instruction = match &step {
            Some(step) => plan_step_instruction(&texts, next + 1, total_steps, step)?,
            None => plan_finalize_instruction(&texts, plan)?,
        };
        if let Some(Course::Plan { at, inner, .. }) = self.current_mut().course_mut() {
            *at = step.as_ref().map_or(PlanProgress::Finalizing, |_| PlanProgress::Step(next));
            mem::take(inner);
        }
        self.place_turn_prompt(MessageRole::System, instruction);
        Ok(step.map(|step| ActorEvent::PlanStepStarted {
            turn_id: self.turn_id(),
            step_index: next,
            total_steps,
            description: step.description,
        }))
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

/// What `call` asks of the course, if it ended asking anything: only a call that succeeded does
/// (`ToolExecutor`).
fn steering(call: &ToolCallState) -> Option<&Steering> {
    call.result()?.steering.as_ref()
}

/// How many steps the plan of `turn` has once its current step is collected - those of the plan
/// in play and those the calls of the step that ended propose, which it adopts then -,
/// `None` where there is none in play and none proposed: what a further `create_plan` call checks
/// the size of a plan by (issue 412), through the view of its turn (`Turn::planned_steps`).
pub(super) fn planned_steps(turn: &TurnState) -> Option<usize> {
    let in_play = turn.course().and_then(Course::plan).map(|(plan, _)| plan.steps.len());
    let step = turn.tool_step().map(|step| step.calls());
    let proposed = step.unwrap_or_default().iter().filter_map(|call| match steering(call) {
        Some(Steering::Plan(plan)) => Some(plan.steps.len()),
        _ => None,
    });
    let mut planned = in_play.into_iter().chain(proposed).peekable();
    planned.peek()?;
    Some(planned.sum())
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
    for (i, step) in plan.steps.iter().enumerate() {
        texts.push(plan_step_instruction(prompts, i + 1, total, step)?);
        texts.push(plan_overview_instruction(prompts, plan, PlanProgress::Step(i))?);
    }
    texts.push(plan_finalize_instruction(prompts, plan)?);
    Ok(texts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telling::Telling;
    use crate::turn::testing::{message, seen};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::BranchReplacement;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::context::ModelProfile;
    use caelumora_domain::context::{ContextItem, Placement, PromptAt, PromptPart};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::plan::PlanId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use caelumora_domain::work::Work;

    /// A successful call of `tool` asking `steering` of the course.
    fn ended(tool: &str, steering: Option<Steering>) -> ToolCallState {
        let call = ToolCall { id: Some(tool.to_string()), ..make_tool_call(tool) };
        let result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            String::new(),
            Classification::default(),
        );
        ToolCallState::answered(call, ToolCallResult { steering, ..result })
    }

    /// A successful call proposing a plan of `steps`.
    fn proposing(steps: &[&str]) -> ToolCallState {
        let steps = steps.iter().map(|d| PlanStep { description: d.to_string() }).collect();
        let plan = Plan { id: PlanId::new(), summary: "do the thing".to_string(), steps };
        ended("create_plan", Some(Steering::Plan(plan)))
    }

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
        state.transcript.push(
            ThreadId::default(),
            Message { content: Some("do it".to_string()), ..make_message(MessageId::new()) },
        );
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        turn.set_context(Vec::new(), Vec::new());
        let kinds = |events: &[ActorEvent]| events.iter().map(ActorEvent::kind).collect::<Vec<_>>();
        assert_eq!(kinds(&adopt(&mut turn, &["first", "second"])), ["PlanStepStarted"]);
        assert_eq!(at(&turn), Some(PlanProgress::Step(0)));

        let moved = turn.answered().unwrap();

        assert_eq!(at(&turn), Some(PlanProgress::Step(1)));
        assert!(turn.ending().is_none(), "the turn goes on");
        assert!(
            turn.agent_channel_state()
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
    fn each_step_of_a_plan_and_its_final_answer_may_call_the_model_as_often_as_a_turn() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        turn.set_context(Vec::new(), Vec::new());
        let running = |turn: &TurnUnderWay| turn.running_loop().cloned().expect("it answers");
        let use_up = |turn: &mut TurnUnderWay| {
            let inner = turn.running_loop_mut().expect("it answers");
            while inner.may_call_model() {
                inner.count_model_call();
            }
        };

        use_up(&mut turn);
        adopt(&mut turn, &["first", "second"]);
        assert!(running(&turn).may_call_model(), "the first step begins with calls of its own");
        use_up(&mut turn);
        turn.running_loop_mut().expect("it answers").try_activity("compaction");
        turn.answered().unwrap();
        assert_eq!(at(&turn), Some(PlanProgress::Step(1)));
        let second = running(&turn);
        assert!(second.may_call_model(), "so does the second");
        assert!(!second.tried("compaction"), "and its activities may be tried again");
        use_up(&mut turn);
        turn.answered().unwrap();
        assert_eq!(at(&turn), Some(PlanProgress::Finalizing));
        assert!(running(&turn).may_call_model(), "and the final answer");
    }

    #[test]
    fn a_plan_finalizes_once_its_steps_are_done_and_its_final_answer_ends_the_turn() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        assert!(turn.answered().unwrap().is_empty(), "no plan, nothing to move on");
        assert_eq!(
            turn.ending(),
            Some(Ending::Done { then: Landing::Awake }),
            "the answer is done"
        );

        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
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
        state.transcript.push(
            ThreadId::default(),
            Message { sender_id: ActorId::None, ..text(MessageRole::User, "do it") },
        );
        let step = text(MessageRole::Assistant, "step done");
        let answer = text(MessageRole::Assistant, "all done");
        let keeps_system =
            ModelProfile { system_messages: SystemMessages::Anywhere, ..ModelProfile::default() };
        let answer = {
            state.begin_turn(
                ThreadId::default(),
                Work::new(
                    EventContext::default(),
                    None,
                    Classification::default(),
                    Default::default(),
                )
                .given_as(keeps_system),
            );
            let mut turn = TurnUnderWay::under_way(agent, &mut state);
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
            turn.push_message(internal);
            turn.answered().unwrap();
            let roles = given(&mut turn).into_iter().map(|(role, _)| role).collect::<Vec<_>>();
            assert_eq!(
                roles,
                [System, User, System, Assistant, System],
                "a model that keeps them in place is given system messages"
            );
            let answer = turn.push_message(answer.clone());
            turn.commit(false, &mut Telling::default());
            answer
        };

        let recorded = seen(&state, agent, &answer).expect("the agent produced it");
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
            state.transcript.messages(ThreadId::default()).len(),
            3,
            "the instructions are not in the transcript"
        );

        state.begin_turn(
            ThreadId::default(),
            Work::new(EventContext::default(), None, Classification::default(), Default::default())
                .given_as(keeps_system),
        );
        let mut turn = TurnUnderWay::under_way(agent, &mut state);
        turn.set_context(Vec::new(), Vec::new());
        assert_eq!(given(&mut turn).len(), 3, "a later turn is not given them");
    }

    #[test]
    fn an_empty_plan_finalizes_at_once() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        assert!(adopt(&mut turn, &[]).is_empty(), "no step to announce");
        assert_eq!(at(&turn), Some(PlanProgress::Finalizing));
    }

    /// Issue 668: the course takes what the calls asked of it, never what they are named - a call
    /// named `stop` that asks nothing ends nothing.
    #[test]
    fn the_course_takes_what_the_calls_ask_of_it_not_their_names() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        let named_so = [ended("stop", None), ended("create_plan", None)];
        assert!(turn.collected(&named_so).unwrap().is_empty());
        assert!(turn.plan().is_none() && turn.ending().is_none(), "nothing asked of the course");

        let stop = ended("ending", Some(Steering::End { then: Landing::Asleep }));
        turn.collected(&[proposing(&["first"]), stop]).unwrap();
        assert_eq!(at(&turn), Some(PlanProgress::Step(0)), "the plan adopted");
        assert_eq!(
            turn.ending(),
            Some(Ending::Done { then: Landing::Asleep }),
            "and the turn ends with the step, its agent asleep"
        );
    }

    #[test]
    fn steps_proposed_again_are_added_and_worked_on_once_the_plan_was_finalizing() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        adopt(&mut turn, &["first"]);
        assert!(adopt(&mut turn, &["second"]).is_empty(), "added while a step is under way");
        assert_eq!(turn.plan().map(|(plan, _)| plan.steps.len()), Some(2));
        assert_eq!(at(&turn), Some(PlanProgress::Step(0)), "the step under way goes on");
        turn.answered().unwrap();
        turn.answered().unwrap();
        assert_eq!(at(&turn), Some(PlanProgress::Finalizing));

        let events = adopt(&mut turn, &["third"]);
        assert_eq!(at(&turn), Some(PlanProgress::Step(2)), "worked on rather than dropped");
        assert_eq!(events.iter().map(ActorEvent::kind).collect::<Vec<_>>(), ["PlanStepStarted"]);
    }

    #[test]
    fn the_steps_planned_count_the_plan_in_play_and_what_the_step_proposes() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        assert_eq!(turn.view().planned_steps(), None, "no plan");
        let calls = vec![proposing(&[]), ToolCallState::approved(make_tool_call("run"))];
        turn.register_calls(MessageId::new(), calls).expect("it answers");
        assert_eq!(turn.view().planned_steps(), Some(0), "an empty plan proposed is a plan");
        adopt(&mut turn, &["first", "second"]);
        let calls = vec![proposing(&["third"]), ToolCallState::approved(make_tool_call("run"))];
        turn.register_calls(MessageId::new(), calls).expect("it answers");
        assert_eq!(
            turn.view().planned_steps(),
            Some(3),
            "the plan's and what a call of the step proposes"
        );
    }

    #[test]
    fn a_new_turn_clears_a_stale_plan() {
        let mut agent_channel_state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel_state);
        adopt(&mut turn, &["step 1"]);
        assert!(turn.plan().is_some());

        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel_state);
        assert!(turn.plan().is_none());
    }

    #[test]
    fn a_plan_whose_instructions_were_replaced_is_named_again_where_its_step_stood() {
        let mut state = AgentChannelState::default();
        state.transcript.push(
            ThreadId::default(),
            Message { content: Some("do it".to_string()), ..make_message(MessageId::new()) },
        );
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        turn.set_context(Vec::new(), Vec::new());
        adopt(&mut turn, &["first", "second"]);
        turn.push_message(message("did the first"));
        turn.answered().unwrap();
        turn.push_message(message("working on the second"));
        let at_first = turn
            .agent_channel_state()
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
            .agent_channel_state()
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
