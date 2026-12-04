//! A prototype of an agent's state machine (issues 667, 668), apart from the code base: the
//! design of the agent's inside, validated by scenarios before it is carried over.
//!
//! Three levels of state. The machine (`machine`) holds, in memory, what it decides on by itself
//! and what has to reach it while a step runs: its life, whether it sleeps, what it does, the
//! turns under way and what was asked of them. The agent's stored state (`state`) holds its
//! threads and the turn under way in each; the shell lends it to the step that runs, so that the
//! machine is given it between steps alone. How an answering turn works towards its answer is its
//! course (`course`): the plain loop, or a plan worked through step by step.
//!
//! The shell (`shell`) is deterministic: the scenarios say when a step ends and when a signal
//! comes, so that every order of the two can be written down.

pub mod course;
pub mod machine;
pub mod shell;
pub mod state;
