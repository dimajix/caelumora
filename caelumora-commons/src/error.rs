//! An error described with its chain of causes as one line (`describe_chain`).

use std::error::Error;

/// The full chain of an error's causes as one line, e.g. "error sending request: connection
/// refused", for errors whose own `Display` stops at the outermost layer. A cause whose text an
/// earlier part already holds is left out.
pub fn describe_chain(error: &(dyn Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(e) = current {
        let text = e.to_string();
        if !parts.iter().any(|p| p.contains(&text)) {
            parts.push(text);
        }
        current = e.source();
    }
    parts.join(": ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt;

    /// An error saying `text`, caused by `cause` if any.
    #[derive(Debug)]
    struct Failed {
        text: &'static str,
        cause: Option<Box<Failed>>,
    }

    impl fmt::Display for Failed {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.text)
        }
    }

    impl Error for Failed {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.cause.as_deref().map(|cause| cause as &(dyn Error + 'static))
        }
    }

    /// `text`, caused by `cause`.
    fn failed(text: &'static str, cause: Option<Failed>) -> Failed {
        Failed { text, cause: cause.map(Box::new) }
    }

    #[test]
    fn an_error_is_described_with_its_causes() {
        let error = failed("error sending request", Some(failed("connection refused", None)));
        assert_eq!(
            describe_chain(&error),
            "error sending request: connection refused",
            "the causes follow the error"
        );
    }

    #[test]
    fn a_cause_an_error_already_tells_is_left_out() {
        let error = failed("no store: disk full", Some(failed("disk full", None)));
        assert_eq!(describe_chain(&error), "no store: disk full", "the cause is told once");
    }
}
