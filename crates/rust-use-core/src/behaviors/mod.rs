mod combobox;

mod dialog;

mod drag_drop;

mod inline_edit;

mod list;

mod menu;

mod popup;

mod press;

mod range;

mod resize;

mod roving_focus;

mod selection;

mod tabs;

mod text_input;

mod toast;

mod toggle;

mod transfer;

mod tree;

mod typeahead;

mod value;

mod viewport;

pub use combobox::Combobox;
pub use dialog::Dialog;
pub use drag_drop::DragDrop;
pub use inline_edit::InlineEdit;
pub use list::List;
pub use menu::{Menu, MenuItem};
pub use popup::Popup;
pub use press::Press;
pub use range::Range;
pub use resize::Resize;
pub use roving_focus::{Key, Orientation, RovingFocus};
pub use selection::{Selection, SelectionMode};
pub use tabs::Tabs;
pub use text_input::TextInput;
pub use toast::{Toast, ToastLevel, ToastMessage};
pub use toggle::Toggle;
pub use transfer::Transfer;
pub use tree::{Tree, TreeRow};
pub use typeahead::Typeahead;
pub use value::Field;
pub use viewport::Viewport;

use crate::{ActionError, ActionSpec, Args, ParamSpec, Value};

type TextValidator = dyn Fn(&str) -> Result<(), String> + Send;

fn valid_path(path: &str) -> bool {
    path.split('/').all(|label| !label.is_empty())
}

fn validate_text(
    validator: Option<&TextValidator>,
    error: &mut Option<String>,
    text: &str,
) -> Result<(), ActionError> {
    *error = validator.and_then(|validate| validate(text).err());
    match error {
        Some(message) => Err(ActionError::Rejected(message.clone())),
        None => Ok(()),
    }
}

const fn param(name: &'static str, ty: &'static str) -> ParamSpec {
    ParamSpec::new(name, ty)
}

const fn param_opt(name: &'static str, ty: &'static str) -> ParamSpec {
    param(name, ty).optional()
}

const fn action(name: &'static str, doc: &'static str, params: &'static [ParamSpec]) -> ActionSpec {
    ActionSpec::new(name, doc, params)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn number(value: f64) -> Value {
    // The upper bounds are exclusive because MAX rounds up when cast to f64.
    if value.fract() == 0.0 {
        if (0.0..18_446_744_073_709_551_616.0).contains(&value) {
            return Value::from(value as u64);
        }
        if (-9_223_372_036_854_775_808.0..0.0).contains(&value) {
            return Value::from(value as i64);
        }
    }
    Value::from(value)
}

fn dispatch(
    specs: &[ActionSpec],
    name: &str,
    args: &Args,
    apply: impl FnOnce() -> Result<(), ActionError>,
) -> Option<Result<Value, ActionError>> {
    dispatch_value(specs, name, args, || apply().map(|()| Value::Null))
}

fn dispatch_value(
    specs: &[ActionSpec],
    name: &str,
    args: &Args,
    apply: impl FnOnce() -> Result<Value, ActionError>,
) -> Option<Result<Value, ActionError>> {
    let spec = specs.iter().find(|spec| spec.name == name)?;
    Some(if args.len() > spec.params.len() {
        Err(ActionError::InvalidArg {
            name: "args",
            reason: format!("expected {}, got {}", spec.params.len(), args.len()),
        })
    } else {
        apply()
    })
}
