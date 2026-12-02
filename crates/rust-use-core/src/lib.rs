//! Core state, primitives, and behaviors for building user interfaces.
//! Most users should depend on the `rust-use` facade.

#![deny(missing_docs)]

mod action;
mod approvals;
pub use approvals::{Approvals, PendingApproval};

mod behavior;

mod behaviors;

mod describe;

mod error;

mod history;

mod ui;

mod value;

pub use action::{ActionRequest, ActionSpec, ChangeSource, Decision, ParamSpec};
pub use behavior::{Behavior, Page, Primitive, Query};
pub use behaviors::{
    Combobox, Dialog, DragDrop, Field, InlineEdit, Key, List, Menu, MenuItem, Orientation, Popup,
    Press, Range, Resize, RovingFocus, Selection, SelectionMode, Tabs, TextInput, Toast,
    ToastLevel, ToastMessage, Toggle, Transfer, Tree, TreeRow, Typeahead, Viewport,
};
pub use describe::Describe;
pub use error::{ActionError, InvokeError, ResolveError};
pub use history::{History, UndoError, UndoReport};
pub use ui::{
    ChangeEvent, ChangeKind, ChangeSet, ComponentId, ComponentInfo, Handle, Ref, Subscription, Tx,
    Ui,
};
pub use value::{Args, Value};

#[doc(hidden)]
pub mod __private {
    pub use crate::ui::Act;
    use crate::{ActionError, ActionSpec, Args, Value};
    pub use serde_json;

    #[doc(hidden)]
    #[diagnostic::on_unimplemented(
        message = "add an `#[actions] impl` block or `#[primitive(no_actions)]`"
    )]
    pub trait OwnActions {
        const ACTIONS: &'static [ActionSpec];

        fn own_is_enabled(&self, action: &str) -> Option<bool>;
        fn own_invoke(&mut self, action: &str, args: &Args) -> Option<Result<Value, ActionError>>;
    }
}
