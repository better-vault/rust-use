use super::{action, dispatch};
use crate::{ActionError, ActionSpec, Args, Behavior, ComponentId, Describe, Value};

/// A question with confirm and cancel actions and an optional focus return target.
///
/// Agent snapshots show the `open` flag and enable `confirm` and `cancel` while the
/// dialog is open. After an answer, snapshots show `result=true` for confirmation
/// or `result=false` for cancellation. Opening the dialog clears the result.
pub struct Dialog {
    open: bool,
    modal: bool,
    result: Option<bool>,
    return_focus: Option<ComponentId>,
    on_close: Option<Box<dyn FnMut(bool) + Send>>,
}

impl Default for Dialog {
    fn default() -> Self {
        Self {
            open: false,
            modal: true,
            result: None,
            return_focus: None,
            on_close: None,
        }
    }
}

impl Dialog {
    /// Create a closed modal dialog.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set whether the app should present the dialog as modal.
    #[must_use]
    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    /// Install a callback that receives the result each time the dialog is answered.
    #[must_use]
    pub fn on_close(mut self, f: impl FnMut(bool) + Send + 'static) -> Self {
        self.on_close = Some(Box::new(f));
        self
    }

    /// Open the dialog, clear its last result, and remember where the app should return focus.
    pub fn open(&mut self, return_focus: Option<ComponentId>) {
        self.open = true;
        self.result = None;
        self.return_focus = return_focus;
    }

    /// Whether the dialog is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the app should restrict interaction to the dialog while it is open.
    pub fn is_modal(&self) -> bool {
        self.modal
    }

    /// Return `Some(true)` after confirmation and `Some(false)` after cancellation.
    pub fn result(&self) -> Option<bool> {
        self.result
    }

    /// Return the component the app should focus after the dialog closes, if any.
    pub fn return_focus(&self) -> Option<ComponentId> {
        self.return_focus
    }

    /// Confirm and close the dialog.
    ///
    /// # Errors
    /// Returns a rejection if the dialog is closed.
    pub fn confirm(&mut self) -> Result<(), ActionError> {
        self.answer(true)
    }

    /// Cancel and close the dialog.
    ///
    /// # Errors
    /// Returns a rejection if the dialog is closed.
    pub fn cancel(&mut self) -> Result<(), ActionError> {
        self.answer(false)
    }

    fn answer(&mut self, result: bool) -> Result<(), ActionError> {
        if !self.is_open() {
            return Err(ActionError::Rejected("the dialog is not open".into()));
        }
        self.open = false;
        self.result = Some(result);
        if let Some(on_close) = &mut self.on_close {
            on_close(result);
        }
        Ok(())
    }
}

const ACTIONS: [ActionSpec; 2] = [
    action("confirm", "Confirm and close the dialog.", &[]),
    action("cancel", "Cancel and close the dialog.", &[]),
];

impl Behavior for Dialog {
    fn describe(&self, out: &mut Describe) {
        out.flag("open", self.is_open());
        if let Some(result) = self.result() {
            out.bool_attr("result", result);
        }
    }

    fn actions(&self) -> Vec<ActionSpec> {
        ACTIONS.to_vec()
    }

    fn owns(&self, action: &str) -> bool {
        ACTIONS.iter().any(|a| a.name == action)
    }

    fn is_enabled(&self, name: &str) -> bool {
        self.is_open() && self.owns(name)
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch(&ACTIONS, name, args, || {
            if !self.is_enabled(name) {
                return Err(ActionError::Disabled(name.into()));
            }
            if name == "confirm" {
                self.confirm()
            } else {
                self.cancel()
            }
        })
    }
}
