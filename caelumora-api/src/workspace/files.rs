//! The files of a workspace as a library is handed them (issue 251): the handle to them
//! (`WorkspaceFiles`), its reading part (`WorkspaceFilesReader`), the paths inside a workspace
//! (`WorkspacePath`) and what a directory lists (`FileEntry`); how they are served is the kernel's
//! (`caelumora_kernel::workspace::storage`).

use super::{StorageError, StorageResult};
use crate::content::ByteStream;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::fmt;
use std::fmt::Debug;
use std::path::{Component, Path};

/// A path inside a workspace, as a caller wrote it, normalised: relative,
/// of ordinary components only. The empty path is the workspace itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspacePath {
    components: Vec<String>,
}

impl WorkspacePath {
    /// `text` as a path inside a workspace: `a/b`, `./a/b/` and `a//b` are
    /// the same; a leading `/`, a `..`, a drive or a NUL byte is refused.
    ///
    /// # Errors
    /// `StorageError::InvalidPath`, naming `text`.
    pub fn parse(text: &str) -> StorageResult<Self> {
        let invalid = || StorageError::InvalidPath(text.to_string());
        if text.contains('\0') {
            return Err(invalid());
        }
        let mut components = Vec::new();
        for component in Path::new(text).components() {
            match component {
                Component::Normal(part) => {
                    components.push(part.to_str().ok_or_else(invalid)?.to_string())
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(invalid())
                }
            }
        }
        Ok(Self { components })
    }

    /// The workspace itself.
    pub fn root() -> Self {
        Self::default()
    }

    /// Whether it is the workspace itself.
    pub fn is_root(&self) -> bool {
        self.components.is_empty()
    }

    /// Its last component - the name of what it names - `None` for the
    /// workspace itself.
    pub fn file_name(&self) -> Option<&str> {
        self.components.last().map(String::as_str)
    }

    /// The directory it lies in; the workspace itself for one at its top.
    pub fn parent(&self) -> Self {
        let mut components = self.components.clone();
        components.pop();
        Self { components }
    }

    /// Its components, in order: from the top of the workspace down to what it names.
    pub fn components(&self) -> &[String] {
        &self.components
    }
}

impl fmt::Display for WorkspacePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.components.join("/"))
    }
}

/// What a directory of a workspace holds, one entry at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct FileEntry {
    /// Its name in its directory; one that is no UTF-8 is shown lossily
    /// and cannot be opened by its name.
    pub name: String,
    pub is_dir: bool,
    /// Its size in bytes; 0 for a directory.
    pub size: u64,
    pub modified: Option<DateTime<Utc>>,
}

/// What of a workspace's files can be read (issue 516): listed, looked at, read - every path one
/// inside the workspace, and what a path names that is not there `NotFound`. What a work that only
/// reads is handed: it can change nothing.
#[async_trait]
pub trait WorkspaceFilesReader: Send + Sync + Debug {
    /// The entries of the directory `dir`, by name.
    async fn list(&self, dir: &WorkspacePath) -> StorageResult<Vec<FileEntry>>;
    /// What `path` names.
    async fn stat(&self, path: &WorkspacePath) -> StorageResult<FileEntry>;
    /// The content of the file `path`, with its size.
    async fn read(&self, path: &WorkspacePath) -> StorageResult<(u64, ByteStream)>;
    /// The largest file the workspace's storage takes (its `max_file_bytes`): what its
    /// `WorkspaceFiles` writes beyond it is refused.
    fn max_file_bytes(&self) -> u64;
}

/// The one handle to a workspace's files (issue 251): what it reads, and what changes them. Its
/// shell is not its: its storage hands it out, for a scope (`WorkspaceStorage::shell_for`).
#[async_trait]
pub trait WorkspaceFiles: WorkspaceFilesReader {
    /// Writes `content` to the file `path`, replacing what was there, and makes the directories it
    /// lies in; at most `max_file_bytes`, or nothing is written. Answers how many bytes were
    /// written.
    async fn write(&self, path: &WorkspacePath, content: ByteStream) -> StorageResult<u64>;
    /// Removes the file `path`, or the directory if it is empty.
    async fn delete(&self, path: &WorkspacePath) -> StorageResult<()>;
    /// Makes the directory `path`, and those it lies in.
    async fn mkdir(&self, path: &WorkspacePath) -> StorageResult<()>;
    /// Moves `from` to `to`, which must not exist.
    async fn move_entry(&self, from: &WorkspacePath, to: &WorkspacePath) -> StorageResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_one_inside_the_workspace_or_none() {
        assert_eq!(WorkspacePath::parse("a/b").unwrap().to_string(), "a/b");
        assert_eq!(
            WorkspacePath::parse("./a//b/").unwrap(),
            WorkspacePath::parse("a/b").unwrap(),
            "normalised"
        );
        assert!(WorkspacePath::parse("").unwrap().is_root());
        assert!(WorkspacePath::parse(".").unwrap().is_root());
        for refused in ["/etc/passwd", "../x", "a/../../x", "a/..", "a\0b"] {
            let error = WorkspacePath::parse(refused).expect_err(refused);
            assert!(
                matches!(&error, StorageError::InvalidPath(written) if written == refused),
                "{refused:?}: {error}"
            );
        }
    }

    #[test]
    fn a_path_knows_its_name_and_its_directory() {
        let path = WorkspacePath::parse("docs/report.md").unwrap();
        assert_eq!(path.file_name(), Some("report.md"));
        assert_eq!(path.parent().to_string(), "docs");
        assert_eq!(path.components(), ["docs", "report.md"]);
        assert_eq!(WorkspacePath::root().file_name(), None);
    }
}
