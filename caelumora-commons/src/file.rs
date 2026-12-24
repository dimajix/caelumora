//! Files on Caelumora's host written whole or not at all (`write_whole`).

use bytes::Bytes;
use futures::{Stream, StreamExt};
use std::io::{self, Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::pin::pin;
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
pub enum WriteFailure {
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
pub async fn write_whole(
    target: &Path,
    content: impl Stream<Item = io::Result<Bytes>>,
    limit: u64,
) -> Result<u64, WriteFailure> {
    let mut content = pin!(content);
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

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream;

    /// A stream of `chunks`, broken off with `broken` after them if it is given.
    fn content(
        chunks: &[&'static str],
        broken: Option<ErrorKind>,
    ) -> impl Stream<Item = io::Result<Bytes>> {
        let chunks: Vec<io::Result<Bytes>> =
            chunks.iter().map(|chunk| Ok(Bytes::from_static(chunk.as_bytes()))).collect();
        stream::iter(chunks.into_iter().chain(broken.map(|kind| Err(Error::from(kind)))))
    }

    /// What is written whole replaces the file, and what fails leaves it as it was, with nothing
    /// beside it.
    #[tokio::test]
    async fn a_file_is_written_whole_or_left_as_it_was() {
        let dir = tempfile::tempdir().expect("a directory");
        let target = dir.path().join("notes.txt");
        fs::write(&target, "before").await.expect("written");

        let written = write_whole(&target, content(&["af", "ter"], None), 5).await;
        assert!(matches!(written, Ok(5)), "written whole: {written:?}");
        assert_eq!(fs::read_to_string(&target).await.unwrap(), "after", "replaced");

        let too_large = write_whole(&target, content(&["longer", "!"], None), 5).await;
        assert!(matches!(too_large, Err(WriteFailure::TooLarge)), "{too_large:?}");
        let broken = content(&["half"], Some(ErrorKind::ConnectionReset));
        let broke_off = write_whole(&target, broken, 5).await;
        assert!(
            matches!(broke_off, Err(WriteFailure::BrokeOff(ErrorKind::ConnectionReset))),
            "{broke_off:?}"
        );
        assert_eq!(fs::read_to_string(&target).await.unwrap(), "after", "left as it was");
        let mut entries = fs::read_dir(dir.path()).await.unwrap();
        let mut names = Vec::new();
        while let Some(entry) = entries.next_entry().await.unwrap() {
            names.push(entry.file_name());
        }
        assert_eq!(names, ["notes.txt"], "no partial file is left beside it");
    }
}
