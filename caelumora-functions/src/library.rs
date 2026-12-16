//! How the functions are joined to the kernel (issue 645): their texts and the component kinds
//! `calculator` and `echo`.

use crate::{calculator, echo, NAMESPACE, PROMPTS};
use anyhow::Result;
use caelumora_api::library::{Library, LibraryBuilder};

/// The functions, as a library.
#[derive(Debug, Default)]
pub struct FunctionsLibrary;

impl Library for FunctionsLibrary {
    fn name(&self) -> &'static str {
        "functions"
    }

    fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
        library.add_prompts(NAMESPACE, PROMPTS)?;
        let mut components = library.components();
        calculator::register(&mut components)?;
        echo::register(&mut components)?;
        Ok(())
    }
}
