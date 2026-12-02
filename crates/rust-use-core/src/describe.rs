use std::borrow::Cow;

use crate::Value;
use serde::Serialize;

/// Collects a primary value and named attributes in insertion order.
///
/// ```
/// use rust_use_core::Describe;
/// let mut out = Describe::new();
/// out.value(2).flag("selected", true);
/// assert_eq!(out.get("selected"), Some(&true.into()));
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Describe {
    primary: Option<Value>,
    attrs: Vec<Attribute>,
}

#[derive(Debug, Clone, PartialEq)]
struct Attribute {
    key: Cow<'static, str>,
    value: Value,
    explicit_bool: bool,
}

impl Describe {
    /// Construct an empty description.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set or replace the primary value.
    pub fn value(&mut self, v: impl Serialize) -> &mut Self {
        self.primary = Some(serde_json::to_value(v).unwrap_or(Value::Null));
        self
    }

    /// Set a named attribute, preserving its first insertion position.
    pub fn attr(&mut self, key: impl Into<Cow<'static, str>>, v: impl Serialize) -> &mut Self {
        self.set_attr(
            key.into(),
            serde_json::to_value(v).unwrap_or(Value::Null),
            false,
        )
    }

    /// Set a boolean attribute rendered as `key=true` or `key=false` in compact snapshots.
    pub fn bool_attr(&mut self, key: impl Into<Cow<'static, str>>, value: bool) -> &mut Self {
        self.set_attr(key.into(), Value::Bool(value), true)
    }

    fn set_attr(&mut self, key: Cow<'static, str>, value: Value, explicit_bool: bool) -> &mut Self {
        let attr = Attribute {
            key,
            value,
            explicit_bool,
        };
        if let Some(old) = self.attrs.iter_mut().find(|old| old.key == attr.key) {
            *old = attr;
        } else {
            self.attrs.push(attr);
        }
        self
    }

    /// Add a true attribute when the flag is on.
    pub fn flag(&mut self, key: impl Into<Cow<'static, str>>, on: bool) -> &mut Self {
        if on {
            self.attr(key, true);
        }
        self
    }

    /// Borrow the primary value, if set.
    pub fn primary(&self) -> Option<&Value> {
        self.primary.as_ref()
    }

    /// Iterate attributes in insertion order.
    pub fn attrs(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.attrs
            .iter()
            .map(|attr| (attr.key.as_ref(), &attr.value))
    }

    /// Whether the attribute was set with [`Describe::bool_attr`].
    pub fn is_explicit_bool(&self, key: &str) -> bool {
        self.attrs
            .iter()
            .any(|attr| attr.explicit_bool && attr.key == key)
    }

    /// Borrow a named attribute.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.attrs().find(|(k, _)| *k == key).map(|(_, v)| v)
    }
}
