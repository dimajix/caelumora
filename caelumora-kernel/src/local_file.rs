//! Files on Caelumora's host written whole or not at all (`write_whole`, issue 282), which the
//! local storages of workspaces and of content share.

use caelumora_api::content::ByteStream;
use futures::StreamExt;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

/// A file beside `target` to write into before it is renamed over it, so
/// that a write that breaks off leaves the file as it was.
fn partial(target: &Path) -> PathBuf {
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    target.with_file_name(format!(".{name}.{}.part", Uuid::new_v4()))
}

/// Why writing a file whole failed (`write_whole`).
#[derive(Debug)]
pub(crate) enum WriteFailure {
    /// More than the limit came.
    TooLarge,
    /// What was to be written broke off.
    BrokeOff(ErrorKind),
    /// The file could not be written.
    Io(Error),
}

/// Writes `content` to `target` whole, at most `limit` bytes, or not at
/// all: into a file beside it, renamed over it once complete. The directory
/// it lies in must exist. Answers how many bytes were written.
pub(crate) async fn write_whole(
    target: &Path,
    mut content: ByteStream,
    limit: u64,
) -> Result<u64, WriteFailure> {
    let part = partial(target);
    let written = async {
        let mut file = fs::File::create(&part).await.map_err(WriteFailure::Io)?;
        let mut written: u64 = 0;
        while let Some(chunk) = content.next().await {
            let chunk = chunk.map_err(|e| WriteFailure::BrokeOff(e.kind()))?;
            written += chunk.len() as u64;
            if written > limit {
                return Err(WriteFailure::TooLarge);
            }
            file.write_all(&chunk).await.map_err(WriteFailure::Io)?;
        }
        file.flush().await.map_err(WriteFailure::Io)?;
        Ok(written)
    }
    .await;
    let renamed = match written {
        Ok(written) => fs::rename(&part, target).await.map(|()| written).map_err(WriteFailure::Io),
        Err(e) => Err(e),
    };
    if renamed.is_err() {
        let _ = fs::remove_file(&part).await;
    }
    renamed
}
