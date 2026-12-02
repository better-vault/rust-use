use super::{TextValidator, action, dispatch, param, validate_text};
use crate::{ActionError, ActionSpec, Args, Behavior, Describe, Value};

/// A committed text value with a separate draft for an in-progress edit.
pub struct InlineEdit {
    value: String,
    draft: Option<String>,
    validator: Option<Box<TextValidator>>,
    error: Option<String>,
}

impl InlineEdit {
    /// Store the initial committed value.
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            draft: None,
            validator: None,
            error: None,
        }
    }

    /// Install a validator for commits and one-step edits.
    #[must_use]
    pub fn validate(mut self, f: impl Fn(&str) -> Result<(), String> + Send + 'static) -> Self {
        self.validator = Some(Box::new(f));
        self
    }

    /// Borrow the committed value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Borrow the current draft, if editing.
    pub fn draft(&self) -> Option<&str> {
        self.draft.as_deref()
    }

    /// Whether a draft is active.
    pub fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    /// Start a new draft from the committed value and clear the validation error.
    pub fn begin(&mut self) {
        self.draft = Some(self.value.clone());
        self.error = None;
    }

    /// Replace the draft if an edit is active.
    pub fn set_draft(&mut self, text: impl Into<String>) {
        if let Some(draft) = &mut self.draft {
            *draft = text.into();
        }
    }

    /// Validate and commit the draft, ending the edit. With no draft, do nothing.
    ///
    /// # Errors
    /// Records the validator's rejection and keeps the draft and committed value.
    pub fn commit(&mut self) -> Result<(), ActionError> {
        if let Some(draft) = &mut self.draft {
            validate_text(self.validator.as_deref(), &mut self.error, draft)?;
            self.value = std::mem::take(draft);
            self.draft = None;
        }
        Ok(())
    }

    /// Discard the draft and clear the validation error.
    pub fn cancel(&mut self) {
        self.draft = None;
        self.error = None;
    }

    /// Validate and replace the committed value in one step, ending any active edit.
    ///
    /// # Errors
    /// Records the validator's rejection and keeps the committed value and any draft.
    pub fn edit(&mut self, text: impl Into<String>) -> Result<(), ActionError> {
        let text = text.into();
        validate_text(self.validator.as_deref(), &mut self.error, &text)?;
        self.value = text;
        self.draft = None;
        Ok(())
    }
}

const ACTIONS: [ActionSpec; 2] = [
    action(
        "edit",
        "Replace the committed value.",
        &[param("text", "str")],
    )
    .describe_on_rejection(),
    action("cancel", "Discard the active draft.", &[]),
];

impl Behavior for InlineEdit {
    fn describe(&self, out: &mut Describe) {
        out.value(self.value()).flag("editing", self.is_editing());
        if let Some(error) = &self.error {
            out.attr("error", error);
        }
    }

    fn actions(&self) -> Vec<ActionSpec> {
        ACTIONS.to_vec()
    }

    fn owns(&self, action: &str) -> bool {
        ACTIONS.iter().any(|a| a.name == action)
    }

    fn is_enabled(&self, name: &str) -> bool {
        match name {
            "edit" => true,
            "cancel" => self.is_editing(),
            _ => false,
        }
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch(&ACTIONS, name, args, || {
            if !self.is_enabled(name) {
                return Err(ActionError::Disabled(name.into()));
            }
            if name == "edit" {
                self.edit(args.get::<String>(0, "text")?)?;
            } else {
                self.cancel();
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_can_be_committed_or_cancelled() -> Result<(), ActionError> {
        let mut input = InlineEdit::new("original");
        input.set_draft("ignored");
        input.commit()?;
        assert!(!input.is_editing());
        assert_eq!(input.draft(), None);
        assert_eq!(input.value(), "original");

        input.begin();
        assert!(input.is_editing());
        assert_eq!(input.draft(), Some("original"));
        input.set_draft("discarded");
        input.cancel();
        assert_eq!(input.draft(), None);
        assert_eq!(input.value(), "original");

        input.begin();
        input.set_draft("updated");
        input.commit()?;
        assert_eq!(input.draft(), None);
        assert_eq!(input.value(), "updated");
        Ok(())
    }

    #[test]
    fn rejected_commit_and_edit_preserve_draft_and_value() -> Result<(), ActionError> {
        let mut input = InlineEdit::new("original").validate(|text| {
            if text.is_empty() {
                Err("name is required".into())
            } else {
                Ok(())
            }
        });
        let rejection = Err(ActionError::Rejected("name is required".into()));
        input.begin();
        input.set_draft("");
        assert_eq!(input.commit(), rejection);
        assert_eq!(input.draft(), Some(""));
        assert_eq!(input.value(), "original");
        assert_eq!(input.error.as_deref(), Some("name is required"));

        input.set_draft("new draft");
        assert_eq!(input.edit(""), rejection);
        assert_eq!(input.draft(), Some("new draft"));
        assert_eq!(input.value(), "original");
        input.edit("updated")?;
        assert_eq!(input.draft(), None);
        assert_eq!(input.value(), "updated");
        assert_eq!(input.error, None);
        Ok(())
    }
}
