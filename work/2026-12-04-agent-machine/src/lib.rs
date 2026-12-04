//! A prototype of an agent's state machine (issues 667, 668), apart from the code base: the
//! design of the agent's inside, validated by scenarios before it is carried over.
//!
//! The machine (`machine`) decides what the agent does, holding its stored state (`state`): its
//! threads and the turn under way in each. A step is given its input as data and brings its output
//! as data, which the machine writes. How an answering turn works towards its answer is its course
//! (`course`): the plain loop, or a plan worked through step by step. What a tool's call reads and
//! writes (`access`) decides which calls of a step run together.
//!
//! The shell (`shell`) is deterministic: the scenarios say when a step ends and when a signal
//! comes, so that every order of the two can be written down.

pub mod access;
pub mod course;
pub mod machine;
pub mod shell;
pub mod state;
