//! What the call of an operation reads and writes (`Accesses`, issue 667), and when two calls
//! conflict: when one of them writes what both name.
//!
//! A resource is named by a pattern in the form of a URI - `workspace://src/main.rs`,
//! `notes://**`, `turn://plan` -: a scheme and a path of segments, of which `*` stands for one and
//! `**` for any number. Whether two patterns can name a common resource is decided segment by
//! segment, conservatively: a segment with a placeholder may match anything, so that a wrong answer
//! only makes calls wait that need not.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// Whether a call reads or writes a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    /// It reads the resource.
    Read,
    /// It writes the resource.
    Write,
}

/// A pattern of resources in the form of a URI - a scheme and a path of segments, `*` standing for
/// one segment and `**` for any number; stored as its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePattern {
    scheme: String,
    segments: Vec<String>,
}

/// That a call reads or writes the resources a pattern names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    /// Whether it reads or writes them.
    pub mode: AccessMode,
    /// What it reads or writes.
    pub resource: ResourcePattern,
}

/// What a call touches: nothing known - as if it wrote everything -, or what it reads and writes,
/// nothing at all for a call that touches nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accesses {
    /// Nothing is known of what it touches: it conflicts with every call.
    #[default]
    Unknown,
    /// What it reads and writes.
    Declared(Vec<Access>),
}

impl ResourcePattern {
    /// The pattern `text`: `scheme://segment/segment/...`; without `://`, a scheme alone.
    pub fn new(text: &str) -> Self {
        let (scheme, path) = text.split_once("://").unwrap_or((text, ""));
        let segments = path.split('/').filter(|segment| !segment.is_empty());
        Self { scheme: scheme.to_string(), segments: segments.map(str::to_string).collect() }
    }

    /// Whether a resource could be named by both it and `other` - conservatively: a placeholder
    /// may match anything, so that a wrong answer only makes calls wait that need not.
    pub fn overlaps(&self, other: &ResourcePattern) -> bool {
        if self.scheme != other.scheme {
            return false;
        }
        let mut ours = self.segments.iter();
        let mut theirs = other.segments.iter();
        loop {
            match (ours.next(), theirs.next()) {
                (None, None) => return true,
                (Some(any), _) | (_, Some(any)) if any == "**" => return true,
                (Some(a), Some(b)) if a == b || placeholder(a) || placeholder(b) => {}
                _ => return false,
            }
        }
    }
}

impl fmt::Display for ResourcePattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme, self.segments.join("/"))
    }
}

impl Serialize for ResourcePattern {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ResourcePattern {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::new(&String::deserialize(deserializer)?))
    }
}

impl Access {
    /// Reading what `pattern` names.
    pub fn read(pattern: &str) -> Self {
        Self { mode: AccessMode::Read, resource: ResourcePattern::new(pattern) }
    }

    /// Writing what `pattern` names.
    pub fn write(pattern: &str) -> Self {
        Self { mode: AccessMode::Write, resource: ResourcePattern::new(pattern) }
    }

    /// Whether this access and `other` conflict: one of them writes what both name.
    fn conflicts(&self, other: &Access) -> bool {
        let writes = self.mode == AccessMode::Write || other.mode == AccessMode::Write;
        writes && self.resource.overlaps(&other.resource)
    }
}

impl Accesses {
    /// Whether a call touching this and one touching `other` conflict: one of them writes what
    /// both name, or either is unknown.
    pub fn conflicts(&self, other: &Accesses) -> bool {
        match (self, other) {
            (Accesses::Unknown, _) | (_, Accesses::Unknown) => true,
            (Accesses::Declared(ours), Accesses::Declared(theirs)) => {
                ours.iter().any(|our| theirs.iter().any(|their| our.conflicts(their)))
            }
        }
    }

    /// Whether it is known to write what `pattern` names: declared so, not merely unknown.
    pub fn writes(&self, pattern: &str) -> bool {
        let written = Access::write(pattern);
        match self {
            Accesses::Unknown => false,
            Accesses::Declared(accesses) => accesses
                .iter()
                .any(|access| access.mode == AccessMode::Write && access.conflicts(&written)),
        }
    }

    /// Whether nothing is known of what it touches: what a description leaves out.
    pub fn is_unknown(&self) -> bool {
        matches!(self, Accesses::Unknown)
    }
}

/// Whether `segment` holds a placeholder, `*`, and so may match any segment.
fn placeholder(segment: &str) -> bool {
    segment.contains('*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &str, b: &str) -> bool {
        ResourcePattern::new(a).overlaps(&ResourcePattern::new(b))
    }

    #[test]
    fn patterns_overlap_where_a_resource_could_be_named_by_both() {
        assert!(overlap("workspace://w/a.rs", "workspace://w/a.rs"), "the same");
        assert!(!overlap("workspace://w/a.rs", "workspace://w/b.rs"), "another file");
        assert!(overlap("workspace://w/**", "workspace://w/src/a.rs"), "any number of segments");
        assert!(overlap("workspace://w/*/a.rs", "workspace://w/src/a.rs"), "one segment");
        assert!(overlap("workspace://w/*.rs", "workspace://w/a.rs"), "conservatively");
        assert!(!overlap("workspace://w/src", "workspace://w/src/a.rs"), "a name, not its inside");
        assert!(!overlap("workspace://w/**", "workspace://v/a.rs"), "another workspace");
        assert!(!overlap("notes://**", "workspace://**"), "another scheme");
    }

    #[test]
    fn calls_conflict_where_one_writes_what_both_name() {
        let reads = Accesses::Declared(vec![Access::read("workspace://w/**")]);
        let writes = Accesses::Declared(vec![Access::write("workspace://w/a.rs")]);
        let elsewhere = Accesses::Declared(vec![Access::write("notes://**")]);
        assert!(!reads.conflicts(&reads), "reads beside reads");
        assert!(reads.conflicts(&writes) && writes.conflicts(&reads), "a write of what is read");
        assert!(!writes.conflicts(&elsewhere), "writes of different things");
        let nothing = Accesses::Declared(Vec::new());
        assert!(nothing.conflicts(&Accesses::Unknown), "unknown: everything");
        assert!(!nothing.conflicts(&writes), "touching nothing");
    }

    #[test]
    fn what_is_written_is_known_only_where_it_is_declared_written() {
        let writes = Accesses::Declared(vec![Access::write("turn://transcript")]);
        assert!(writes.writes("turn://transcript"));
        assert!(!writes.writes("turn://elsewhere"), "another resource");
        let reads = Accesses::Declared(vec![Access::read("turn://transcript")]);
        assert!(!reads.writes("turn://transcript"), "read only");
        assert!(!Accesses::Unknown.writes("turn://transcript"), "unknown, not known to write");
    }

    #[test]
    fn a_pattern_is_stored_as_its_text() {
        let access = Access::write("workspace://w/src/*.rs");
        let stored = serde_json::to_value(&access).unwrap();
        assert_eq!(stored["resource"], "workspace://w/src/*.rs");
        assert_eq!(serde_json::from_value::<Access>(stored).unwrap(), access);
    }
}
