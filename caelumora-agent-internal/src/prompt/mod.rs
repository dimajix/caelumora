//! The prompt parts only an agent whose model runs here is given (`request_reason`, `tool_sets`),
//! and its context (`turn_context`), one file per component kind.

pub mod request_reason;
pub mod tool_sets;
pub mod turn_context;

#[cfg(test)]
mod tests;
