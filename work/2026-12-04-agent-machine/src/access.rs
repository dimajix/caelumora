//! What a tool's call reads and writes (`Accesses`), and when two calls conflict: when what one
//! writes overlaps what the other reads or writes.
//!
//! A resource is named by a pattern in the form of a URI - `workspace://w1/src/main.rs`,
//! `notes://**`, `turn://plan` -: a scheme and a path of segments, of which `*` stands for one and
//! `**` for any number. Whether two patterns can name a common resource is decided segment by
//! segment, conservatively: a segment with a placeholder may match anything, so that a wrong answer
//! only makes calls wait that need not.

/// Whether a call reads or writes a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    Read,
    Write,
}

/// A pattern of resources: a scheme and the segments of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePattern {
    scheme: String,
    segments: Vec<String>,
}

/// That a call reads or writes the resources a pattern names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub mode: AccessMode,
    pub resource: ResourcePattern,
}

/// What a call touches: nothing known - as if it wrote everything -, or each resource it reads or
/// writes; none at all for a call that touches nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accesses {
    Unknown,
    Declared(Vec<Access>),
}

impl ResourcePattern {
    /// The pattern `text`: `scheme://segment/segment/...`; without `://`, a scheme alone.
    pub fn new(text: &str) -> Self {
        let (scheme, path) = text.split_once("://").unwrap_or((text, ""));
        let segments = path.split('/').filter(|segment| !segment.is_empty());
        Self { scheme: scheme.to_string(), segments: segments.map(str::to_string).collect() }
    }

    /// Whether a resource could be named by both this pattern and `other`.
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
                (Some(a), Some(b)) if a == b || placeholder(a) || placeholder(b) => continue,
                _ => return false,
            }
        }
    }
}

impl Access {
    pub fn read(pattern: &str) -> Self {
        Self { mode: AccessMode::Read, resource: ResourcePattern::new(pattern) }
    }

    pub fn write(pattern: &str) -> Self {
        Self { mode: AccessMode::Write, resource: ResourcePattern::new(pattern) }
    }

    /// Whether this access and `other` conflict: one of them writes what both name.
    pub fn conflicts(&self, other: &Access) -> bool {
        let writes = self.mode == AccessMode::Write || other.mode == AccessMode::Write;
        writes && self.resource.overlaps(&other.resource)
    }
}

impl Accesses {
    /// Whether a call touching these conflicts with one touching `other`: always if either is
    /// unknown, else if any of their accesses do.
    pub fn conflict(&self, other: &Accesses) -> bool {
        match (self, other) {
            (Accesses::Unknown, _) | (_, Accesses::Unknown) => true,
            (Accesses::Declared(ours), Accesses::Declared(theirs)) => {
                ours.iter().any(|our| theirs.iter().any(|their| our.conflicts(their)))
            }
        }
    }
}

/// Whether `segment` holds a placeholder, and so may match any segment.
fn placeholder(segment: &str) -> bool {
    segment.contains(['*', '?', '['])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &str, b: &str) -> bool {
        ResourcePattern::new(a).overlaps(&ResourcePattern::new(b))
    }

    #[test]
    fn patterns_overlap_where_a_resource_could_be_named_by_both() {
        assert!(overlap("workspace://w/a.rs", "workspace://w/a.rs"));
        assert!(!overlap("workspace://w/a.rs", "workspace://w/b.rs"));
        assert!(overlap("workspace://w/**", "workspace://w/src/a.rs"));
        assert!(overlap("workspace://w/*/a.rs", "workspace://w/src/a.rs"));
        assert!(overlap("workspace://w/*.rs", "workspace://w/a.rs"), "conservatively");
        assert!(!overlap("workspace://w/src", "workspace://w/src/a.rs"), "a name, not its inside");
        assert!(!overlap("workspace://w/**", "workspace://v/a.rs"));
        assert!(!overlap("notes://**", "workspace://**"));
    }

    #[test]
    fn calls_conflict_where_one_writes_what_both_name() {
        let reads = Accesses::Declared(vec![Access::read("workspace://w/**")]);
        let writes = Accesses::Declared(vec![Access::write("workspace://w/a.rs")]);
        let elsewhere = Accesses::Declared(vec![Access::write("notes://**")]);
        assert!(!reads.conflict(&reads), "reads beside reads");
        assert!(reads.conflict(&writes) && writes.conflict(&reads));
        assert!(!writes.conflict(&elsewhere));
        assert!(Accesses::Declared(Vec::new()).conflict(&Accesses::Unknown), "unknown: everything");
        assert!(!Accesses::Declared(Vec::new()).conflict(&writes), "touching nothing");
    }
}
