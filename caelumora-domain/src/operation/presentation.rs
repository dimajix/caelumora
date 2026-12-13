//! How a frontend shows the calls of an operation (`CallPresentation`, issue 165), as its
//! description declares it (issue 645).

use crate::intern::intern;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// How a frontend shows the calls of an operation and their results (issue 165), so that it need
/// not recognise an operation by its name, which components and configuration choose. Display only:
/// what a call does, and whether it waits for anyone, does not depend on it.
///
/// Open (issue 323): a name, defined as a constant next to the tools that are shown so
/// (`SKILL_PRESENTATION`, …; the shell's with how a command is called and answered,
/// `caelumora_api::workspace::shell::SHELL_PRESENTATION`), with what it shows of their arguments
/// and results; those of any operation, `DEFAULT` and `QUIET`, are the type's own. A frontend shows
/// those it knows and every other as `DEFAULT`. Written as its name, and read back as the
/// presentation of that name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallPresentation(&'static str);

impl CallPresentation {
    /// As every call: its name, its arguments and its result.
    pub const DEFAULT: Self = Self::new("default");

    /// Not at all while it runs and where it succeeded, as `DEFAULT` where it did not: what it did
    /// shows elsewhere - an attachment in the answer -, and the call would only say so again. A
    /// call so shown cannot be interrupted where it is not shown; for a call that ends at once.
    pub const QUIET: Self = Self::new("quiet");

    /// The presentation of `name`, written in `snake_case`.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Its name, as a frontend knows it.
    pub fn name(self) -> &'static str {
        self.0
    }

    /// Whether it is `DEFAULT`, as every call is shown.
    pub fn is_default(&self) -> bool {
        *self == Self::DEFAULT
    }
}

impl Default for CallPresentation {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Serialize for CallPresentation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for CallPresentation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|name| Self(intern(&name)))
    }
}
