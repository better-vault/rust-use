use super::{TextValidator, action, dispatch_value, param, validate_text};
use crate::{ActionError, ActionSpec, Args, Behavior, Describe, Value};

const HISTORY_LIMIT: usize = 50;

/// Editable text with character-based positions, validation, and submission history.
#[derive(Default)]
pub struct TextInput {
    text: String,
    cursor: usize,
    selection: Option<(usize, usize)>,
    max_len: Option<usize>,
    validator: Option<Box<TextValidator>>,
    error: Option<String>,
    history: Vec<String>,
    history_pos: Option<usize>,
    placeholder: Option<String>,
}

impl TextInput {
    /// Create an empty input.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set initial text and place the cursor at its end.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        let len = text.chars().count();
        self.replace_text(text, len);
        self
    }

    /// Limit the number of characters allowed by subsequent sets and inserts.
    #[must_use]
    pub fn max_len(mut self, chars: usize) -> Self {
        self.max_len = Some(chars);
        self
    }

    /// Install a validator for sets, inserts, and submissions.
    #[must_use]
    pub fn validate(mut self, f: impl Fn(&str) -> Result<(), String> + Send + 'static) -> Self {
        self.validator = Some(Box::new(f));
        self
    }

    /// Set the hint an app can display when the input is empty.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// Borrow the configured placeholder, if any.
    pub fn placeholder_text(&self) -> Option<&str> {
        self.placeholder.as_deref()
    }

    /// Borrow the current text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Return the cursor position as a character index.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Return the selected half-open range of character indices, if any.
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.selection
    }

    /// Borrow the current validation error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Replace all text, move the cursor to the end, and clear the selection.
    ///
    /// # Errors
    /// Rejects text over the length limit without changing it. A validator
    /// rejection keeps the new text and records the error.
    pub fn set(&mut self, text: impl Into<String>) -> Result<(), ActionError> {
        let text = text.into();
        let len = text.chars().count();
        self.check_len(len)?;
        self.replace_text(text, len);
        self.check_text()
    }

    /// Insert text at a character index, move the cursor past it, and clear the selection.
    ///
    /// # Errors
    /// Rejects out-of-range positions and overlong results without changing the
    /// text. A validator rejection keeps the insertion and records the error.
    pub fn insert(&mut self, at: usize, text: &str) -> Result<(), ActionError> {
        let len = self.text.chars().count();
        if at > len {
            return Err(ActionError::Rejected(format!(
                "position {at} is past the end ({len} characters)"
            )));
        }
        let inserted = text.chars().count();
        self.check_len(len + inserted)?;
        let byte = self
            .text
            .char_indices()
            .nth(at)
            .map_or(self.text.len(), |(byte, _)| byte);
        self.text.insert_str(byte, text);
        self.cursor = at + inserted;
        self.selection = None;
        self.history_pos = None;
        self.check_text()
    }

    /// Select the half-open character range and move the cursor to its end.
    ///
    /// # Errors
    /// Rejects empty, reversed, and out-of-range selections.
    pub fn select(&mut self, from: usize, to: usize) -> Result<(), ActionError> {
        let len = self.text.chars().count();
        if from >= to || to > len {
            return Err(ActionError::Rejected(format!(
                "invalid selection {from}..{to} ({len} characters)"
            )));
        }
        self.selection = Some((from, to));
        self.cursor = to;
        Ok(())
    }

    /// Empty the input and reset the cursor, selection, and validation error.
    pub fn clear(&mut self) {
        self.replace_text(String::new(), 0);
    }

    /// Validate and return the text, recording up to 50 submissions in history.
    /// Consecutive identical submissions share one entry.
    ///
    /// # Errors
    /// Returns the validator's rejection and records the error.
    pub fn submit(&mut self) -> Result<String, ActionError> {
        self.check_text()?;
        if self.history.last() != Some(&self.text) {
            if self.history.len() == HISTORY_LIMIT {
                self.history.remove(0);
            }
            self.history.push(self.text.clone());
        }
        self.history_pos = None;
        Ok(self.text.clone())
    }

    /// Borrow the submission history from oldest to newest.
    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Load the newest submission or step back one entry while browsing.
    /// Returns `None` when there is no older entry to load.
    pub fn history_prev(&mut self) -> Option<&str> {
        let pos = self
            .history_pos
            .unwrap_or(self.history.len())
            .checked_sub(1)?;
        Some(self.load_history(pos))
    }

    /// Load the next newer submission while browsing.
    /// Moving past the newest entry clears the input and returns `None`.
    pub fn history_next(&mut self) -> Option<&str> {
        let pos = self.history_pos? + 1;
        if pos == self.history.len() {
            self.clear();
            return None;
        }
        Some(self.load_history(pos))
    }

    fn replace_text(&mut self, text: String, len: usize) {
        self.cursor = len;
        self.text = text;
        self.selection = None;
        self.error = None;
        self.history_pos = None;
    }

    fn load_history(&mut self, pos: usize) -> &str {
        let text = self.history[pos].clone();
        let len = text.chars().count();
        self.replace_text(text, len);
        self.history_pos = Some(pos);
        &self.text
    }

    fn check_len(&self, len: usize) -> Result<(), ActionError> {
        if let Some(max) = self.max_len
            && len > max
        {
            return Err(ActionError::Rejected(format!(
                "too long: max {max} characters"
            )));
        }
        Ok(())
    }

    fn check_text(&mut self) -> Result<(), ActionError> {
        validate_text(self.validator.as_deref(), &mut self.error, &self.text)
    }
}

const ACTIONS: [ActionSpec; 5] = [
    action("set", "Replace the text.", &[param("text", "str")]).describe_on_rejection(),
    action(
        "insert",
        "Insert text at a character position.",
        &[param("at", "int"), param("text", "str")],
    )
    .describe_on_rejection(),
    action(
        "select",
        "Select a half-open range of characters.",
        &[param("from", "int"), param("to", "int")],
    ),
    action("clear", "Clear the text.", &[]),
    action("submit", "Submit and return the text.", &[]).describe_on_rejection(),
];

impl Behavior for TextInput {
    fn describe(&self, out: &mut Describe) {
        out.value(self.text());
        if let Some(error) = self.error() {
            out.attr("error", error);
        }
        if let Some(selection) = self.selection() {
            out.attr("sel", selection);
        }
        if let Some(max) = self.max_len {
            out.attr("max", max);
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
            "set" | "insert" | "select" | "submit" => true,
            "clear" => !self.text.is_empty(),
            _ => false,
        }
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch_value(&ACTIONS, name, args, || {
            if !self.is_enabled(name) {
                return Err(ActionError::Disabled(name.into()));
            }
            match name {
                "set" => self.set(args.get::<String>(0, "text")?)?,
                "insert" => self.insert(args.get(0, "at")?, &args.get::<String>(1, "text")?)?,
                "select" => self.select(args.get(0, "from")?, args.get(1, "to")?)?,
                "submit" => return self.submit().map(Value::String),
                _ => self.clear(),
            }
            Ok(Value::Null)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_characters() -> Result<(), ActionError> {
        let mut input = TextInput::new().with_text("héllo").placeholder("Search");
        assert_eq!(input.placeholder_text(), Some("Search"));
        assert_eq!(input.cursor(), 5);
        input.insert(1, "🦀")?;
        assert_eq!(input.text(), "h🦀éllo");
        assert_eq!(input.cursor(), 2);

        input.select(1, 3)?;
        assert_eq!(input.selection(), Some((1, 3)));
        for (from, to) in [(2, 2), (3, 1), (1, 7)] {
            assert!(matches!(
                input.select(from, to),
                Err(ActionError::Rejected(_))
            ));
            assert_eq!(input.selection(), Some((1, 3)));
        }
        assert_eq!(
            input.insert(7, "x"),
            Err(ActionError::Rejected(
                "position 7 is past the end (6 characters)".into()
            ))
        );
        input.insert(2, "x")?;
        assert_eq!(input.text(), "h🦀xéllo");
        assert_eq!(input.cursor(), 3);
        assert_eq!(input.selection(), None);

        input.insert(7, "é")?;
        assert_eq!(input.text(), "h🦀xélloé");
        input.select(1, 3)?;
        input.set("é🦀")?;
        assert_eq!(input.cursor(), 2);
        assert_eq!(input.selection(), None);
        input.clear();
        assert_eq!(input.text(), "");
        assert_eq!(input.cursor(), 0);
        Ok(())
    }

    #[test]
    fn length_limit_preserves_text_and_selection() -> Result<(), ActionError> {
        let mut input = TextInput::default().max_len(2);
        input.set("é🦀")?;
        input.select(0, 1)?;
        let rejection = Err(ActionError::Rejected("too long: max 2 characters".into()));
        assert_eq!(input.set("abc"), rejection);
        assert_eq!(input.insert(0, "é"), rejection);
        assert_eq!(input.text(), "é🦀");
        assert_eq!(input.selection(), Some((0, 1)));
        assert_eq!(input.error(), None);
        Ok(())
    }

    #[test]
    fn validator_keeps_invalid_input() -> Result<(), ActionError> {
        let mut input = TextInput::new().with_text("h").validate(|text| {
            if text.ends_with('é') {
                Ok(())
            } else {
                Err("must end in é".into())
            }
        });
        let reason = ActionError::Rejected("must end in é".into());
        assert_eq!(input.submit(), Err(reason.clone()));
        assert_eq!(input.error(), Some("must end in é"));
        assert!(input.history().is_empty());
        assert_eq!(input.set("c"), Err(reason.clone()));
        assert_eq!(input.text(), "c");
        assert_eq!(input.insert(1, "af"), Err(reason));
        assert_eq!(input.text(), "caf");
        assert_eq!(input.error(), Some("must end in é"));
        input.insert(3, "é")?;
        assert_eq!(input.error(), None);
        assert_eq!(input.submit()?, "café");
        Ok(())
    }

    #[test]
    fn history_deduplicates_caps_and_walks() -> Result<(), ActionError> {
        let mut input = TextInput::new();
        assert_eq!(input.history_prev(), None);
        assert_eq!(input.history_next(), None);
        for entry in 0..=50 {
            input.set(format!("é{entry}"))?;
            input.submit()?;
            input.submit()?;
        }
        assert_eq!(input.history().len(), 50);
        assert_eq!(input.history().first().map(String::as_str), Some("é1"));
        assert_eq!(input.history_next(), None);
        for entry in (1..=50).rev() {
            let text = format!("é{entry}");
            assert_eq!(input.history_prev(), Some(text.as_str()));
        }
        assert_eq!(input.history_prev(), None);
        assert_eq!(input.text(), "é1");
        assert_eq!(input.cursor(), 2);
        input.select(0, 1)?;
        for entry in 2..=50 {
            let text = format!("é{entry}");
            assert_eq!(input.history_next(), Some(text.as_str()));
            assert_eq!(input.selection(), None);
        }
        assert_eq!(input.history_next(), None);
        assert_eq!(input.text(), "");
        assert_eq!(input.history_prev(), Some("é50"));
        Ok(())
    }
}
