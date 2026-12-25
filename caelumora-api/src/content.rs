//! Binary content as a plugin of the agent side reads and writes it, in pieces (`ByteStream`): the
//! content of a workspace's file, of an attachment, of an artifact, of what a storage of content
//! keeps.

use bytes::Bytes;
use futures::Stream;
use std::io;
use std::pin::Pin;

/// Content, read or to be written, in pieces.
pub type ByteStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;
