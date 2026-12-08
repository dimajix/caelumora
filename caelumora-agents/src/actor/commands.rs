//! The commands an agent carries out itself (issue 269), the same for both
//! kinds of agent - the `AgentActor` and the `ExternalAgentActor`: which it
//! has, and carrying one out in a turn of its own once its channel admitted
//! the request (issue 516). Its body's (`AgentBody`).

use super::body::AgentBody;
use crate::command::AgentCommandOutput;
use crate::telling::Telling;
use crate::turn::StagedCommit;
use caelumora_api::command::{check_arguments, CommandError, CommandResult};
use caelumora_api::transport::EventSender;
use caelumora_domain::actor::{ActorEvent, Envelope};
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::command::{CommandDescription, CommandVisibility};
use caelumora_domain::turn::CommandRequest;
use tracing::{debug, info, warn};

impl AgentBody {
    /// The commands the agent carries out in its channel, sorted by name;
    /// who may see which is the channel's to decide (issue 516).
    pub(super) fn commands(&self) -> Vec<CommandDescription> {
        self.commands.descriptions()
    }

    /// Carries out the `CommandRequested` in `request` in a turn of its own (`begin_command`,
    /// `execute_command`, `end_command`), committed and stored before what it tells is sent: what
    /// an external agent does with a command, where it came in what it takes in. Where the agent
    /// stands meanwhile is its actor's to tell.
    pub(super) async fn carry_out(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        output: &dyn EventSender,
    ) {
        let mut telling = Telling::default();
        if self.begin_command(state, request, &mut telling) {
            telling.send(output).await.unwrap_or_else(|e| warn!("{:#}", e));
            let carried_out = self.execute_command(state, request).await;
            if let Some(staged) = self.end_command(state, request, carried_out, &mut telling) {
                staged.commit().await;
                self.store(state).await;
            }
        }
        telling.send(output).await.unwrap_or_else(|e| warn!("{:#}", e));
    }

    /// Begins carrying out the `CommandRequested` in `request` in a turn of its own, begun on
    /// `state` in the thread of the request, in its context continued in the agent's name
    /// (`AgentBody::work_for`): its owner's rights, whoever asked its initiator. Whether the issuer
    /// may ask for it was decided as the channel admitted the request (issue 516): the agent asks
    /// nothing, checks that the command is known and its arguments, as the session's commands are
    /// checked, and tells the issuer alone that it began (`CommandStarted`, issue 299). One it
    /// does not carry out it answers `CommandFailed`, after what it recorded meanwhile. Whether it
    /// began.
    pub(super) fn begin_command(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        telling: &mut Telling,
    ) -> bool {
        let ActorEvent::CommandRequested { command, args, .. } = &request.event else {
            return false;
        };
        let issuer = request.context.sender_id;
        let (answering, work) = self.work_for(request);
        let found = self
            .commands
            .named(command)
            .ok_or_else(|| CommandError::Unknown(command.clone()))
            .and_then(|found| check_arguments(found.description(), args));
        if let Err(e) = found {
            debug!(
                "Agent {} does not carry out /{} for {}: {}",
                self.agent_id(),
                command,
                issuer,
                e
            );
            let reason = e.to_string();
            let failed = ActorEvent::CommandFailed {
                command: command.clone(),
                reason,
                to: issuer,
                turn_id: None,
            };
            self.tell_recorded(state, telling);
            telling.tell(&answering, failed);
            return false;
        }
        let kept = CommandRequest { command: command.clone(), args: args.clone(), issuer };
        let thread = request.context.thread_id;
        let turn_id = state.begin_command_turn(thread, work.given_as(self.profile), kept);
        let started = ActorEvent::CommandStarted {
            command: command.clone(),
            args: args.clone(),
            to: issuer,
            turn_id,
        };
        telling.tell(&answering, started);
        true
    }

    /// Carries out the command `request` asks for, its turn begun on `state`
    /// (`AgentCommand::execute`), given the view of its turn and the branch it runs on.
    ///
    /// # Errors
    /// What the command fails with; `CommandError::Failed` if its turn is not there.
    pub(super) async fn execute_command(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
    ) -> CommandResult<AgentCommandOutput> {
        let ActorEvent::CommandRequested { command, args, .. } = &request.event else {
            return Err(CommandError::Unknown(request.event.kind().to_string()));
        };
        let gone = || CommandError::Failed {
            command: command.clone(),
            reason: "its turn is gone".to_string(),
        };
        let turn = self.turn(state, request.context.thread_id).ok_or_else(gone)?;
        let found = self.commands.named(command);
        let found = found.ok_or_else(|| CommandError::Unknown(command.clone()))?;
        found.execute(args, &turn.view(), &turn.branch()).await
    }

    /// Ends the command turn begun for `request` on `state` with what carrying it out came to
    /// (`carried_out`). Carried out, what the command brought is taken over, whole or not at all
    /// (`TurnUnderWay::take_command_output`), the turn is taken over - the command recorded
    /// before the turn's end - and what it staged returned, for the kernel to commit; the agent
    /// answers `CommandExecuted`, to the issuer alone for a private answer. Not carried out - also
    /// where what replaces the start of the branch cannot be written -, the turn is dropped as if
    /// it had never begun: nothing was said or applied, so nothing is recorded, and the agent
    /// answers `CommandFailed` to the issuer. What it recorded meanwhile is told before what came
    /// of the command, in the context the command began in. A command turn is no answer: it
    /// announces no answer's start nor end, asks nobody to respond and is never asked for again.
    pub(super) fn end_command(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        carried_out: CommandResult<AgentCommandOutput>,
        telling: &mut Telling,
    ) -> Option<StagedCommit> {
        let ActorEvent::CommandRequested { command, args, .. } = &request.event else {
            return None;
        };
        let issuer = request.context.sender_id;
        let (agent_id, name) = (self.agent_id(), self.scoped_name());
        let (answering, _) = self.work_for(request);
        let thread = request.context.thread_id;
        let Some(mut turn) = self.turn(state, thread) else {
            warn!("Agent {} lost the turn it began for /{}", agent_id, command);
            return None;
        };
        let turn_id = turn.turn_id();
        let taken = carried_out.and_then(|done| turn.take_command_output(command, done));
        let (staged, event) = match taken {
            Ok(answer) => {
                let committed = turn.commit(false, telling);
                info!("Agent {} {} carried out /{} for {}", agent_id, name, command, issuer);
                let to = (answer.visibility == CommandVisibility::Private).then_some(issuer);
                let executed = ActorEvent::CommandExecuted {
                    command: command.clone(),
                    args: args.clone(),
                    output: answer.text,
                    to,
                    turn_id: Some(turn_id),
                };
                (Some(committed.staged), executed)
            }
            Err(e) => {
                drop(turn);
                // Never begun, as far as anything shows: nothing was said or applied, so the turn
                // leaves no end behind.
                state.thread_mut(thread).turn = None;
                match &e {
                    CommandError::Failed { .. } => warn!(
                        "Agent {} {} could not carry out /{} for {}: {}",
                        agent_id, name, command, issuer, e
                    ),
                    _ => debug!(
                        "Agent {} {} does not carry out /{} for {}: {}",
                        agent_id, name, command, issuer, e
                    ),
                }
                let failed = ActorEvent::CommandFailed {
                    command: command.clone(),
                    reason: e.to_string(),
                    to: issuer,
                    turn_id: Some(turn_id),
                };
                (None, failed)
            }
        };
        // What it was given while it carried the command out, before what came of it.
        self.tell_recorded(state, telling);
        telling.tell(&answering, event);
        staged
    }
}
