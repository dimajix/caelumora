//! What a service opens once every service is made.

use async_trait::async_trait;
use std::error::Error;

/// The I/O a service needs before it can be used: a connection, files read, data loaded.
///
/// A factory makes its service without waiting and hands over what it opens (`Provided::opens`).
#[async_trait]
pub trait Opens: Send + Sync {
    /// Opens it. Every service is made by then, and what the service uses is open.
    ///
    /// # Errors
    /// Whatever keeps it from opening, which ends the start of the program.
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>>;
}
