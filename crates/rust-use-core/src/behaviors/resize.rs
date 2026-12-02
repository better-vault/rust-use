use super::{action, dispatch_value, number, param};
use crate::{ActionError, ActionSpec, Args, Behavior, Describe, Value};

/// Named panes sharing a fixed amount of space along one axis.
#[derive(Debug, Clone)]
pub struct Resize {
    panes: Vec<Pane>,
    requested_total: f64,
}

#[derive(Debug, Clone)]
struct Pane {
    name: String,
    size: f64,
    min: f64,
    max: f64,
    // Preserve each builder input while the set of panes is still being assembled.
    preferred: f64,
}

impl Resize {
    /// Start with no panes and a requested total in pixels. Invalid totals use zero.
    pub fn new(total: f32) -> Self {
        Self {
            panes: Vec::new(),
            requested_total: if total.is_finite() {
                f64::from(total).max(0.0)
            } else {
                0.0
            },
        }
    }

    /// Add a pane with a preferred size, or replace a pane with the same name in place.
    ///
    /// Bounds are nonnegative, and the upper bound is raised to the minimum if needed.
    /// The panes share the nearest feasible total when their bounds exclude the requested total.
    #[must_use]
    pub fn pane(mut self, name: impl Into<String>, size: f32, min: f32, max: f32) -> Self {
        let min = if min.is_nan() { 0.0 } else { min };
        let min = f64::from(min.clamp(0.0, f32::MAX));
        let max = f64::from(max.min(f32::MAX)).max(min);
        let preferred = f64::from(size).max(min).min(max);
        let pane = Pane {
            name: name.into(),
            size: preferred,
            min,
            max,
            preferred,
        };
        if let Some(existing) = self
            .panes
            .iter_mut()
            .find(|existing| existing.name == pane.name)
        {
            *existing = pane;
        } else {
            self.panes.push(pane);
        }
        self.rebalance();
        self
    }

    /// Scale the current panes proportionally and redistribute any space left after clamping.
    ///
    /// Redistribution uses each pane's available room in layout order.
    /// Uses the nearest feasible total if the bounds prevent reaching the requested total.
    /// Negative or non-finite totals are ignored.
    pub fn set_total(&mut self, total: f32) {
        if total.is_finite() && total >= 0.0 {
            self.requested_total = f64::from(total);
            self.remember_sizes();
            self.rebalance();
        }
    }

    /// Iterate the pane names and sizes in layout order.
    #[allow(clippy::cast_possible_truncation)]
    pub fn sizes(&self) -> impl Iterator<Item = (&str, f32)> {
        self.panes
            .iter()
            .map(|pane| (pane.name.as_str(), pane.size as f32))
    }

    /// Set a pane's size in pixels, returning the applied size.
    ///
    /// Exchanges space with the next pane, or the previous pane for the last pane,
    /// respecting both bounds. A lone pane keeps all available space. NaN leaves the size in place.
    ///
    /// # Errors
    /// Rejects an unknown pane name.
    pub fn set(&mut self, pane: &str, size: f32) -> Result<f32, ActionError> {
        let index = self.index(pane)?;
        Ok(self.resize_by(index, f64::from(size) - self.panes[index].size))
    }

    /// Drag the divider by a signed pixel delta, with the same bounds as [`Self::set`].
    ///
    /// # Errors
    /// Rejects an unknown pane name.
    pub fn drag(&mut self, pane: &str, delta: f32) -> Result<f32, ActionError> {
        let index = self.index(pane)?;
        Ok(self.resize_by(index, f64::from(delta)))
    }

    fn index(&self, name: &str) -> Result<usize, ActionError> {
        self.panes
            .iter()
            .position(|pane| pane.name == name)
            .ok_or_else(|| {
                let names: Vec<_> = self.panes.iter().map(|pane| pane.name.as_str()).collect();
                ActionError::Rejected(format!("no pane {name}; panes: {}", names.join(", ")))
            })
    }

    #[allow(clippy::cast_possible_truncation)]
    fn resize_by(&mut self, index: usize, delta: f64) -> f32 {
        let current = self.panes[index].size;
        if self.panes.len() == 1 || delta.is_nan() {
            return current as f32;
        }
        let adjacent = if index + 1 == self.panes.len() {
            index - 1
        } else {
            index + 1
        };
        let pane = &self.panes[index];
        let neighbor = &self.panes[adjacent];
        let min_delta = (pane.min - current).max(neighbor.size - neighbor.max);
        let max_delta = (pane.max - current).min(neighbor.size - neighbor.min);
        let delta = delta.clamp(min_delta, max_delta);
        let applied = (current + delta).clamp(pane.min, pane.max);
        let neighbor_size = (neighbor.size - delta).clamp(neighbor.min, neighbor.max);
        self.panes[index].size = applied;
        self.panes[adjacent].size = neighbor_size;
        self.remember_sizes();
        applied as f32
    }

    fn remember_sizes(&mut self) {
        for pane in &mut self.panes {
            pane.preferred = pane.size;
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn rebalance(&mut self) {
        if self.panes.is_empty() {
            return;
        }
        let min = self.panes.iter().map(|pane| pane.min).sum();
        let max = self.panes.iter().map(|pane| pane.max).sum();
        let total = self.requested_total.clamp(min, max);
        let preferred: f64 = self.panes.iter().map(|pane| pane.preferred).sum();
        let equal_share = total / self.panes.len() as f64;
        let mut sum = 0.0;
        for pane in &mut self.panes {
            let scaled = if preferred > 0.0 {
                pane.preferred * (total / preferred)
            } else {
                equal_share
            };
            pane.size = scaled.clamp(pane.min, pane.max);
            sum += pane.size;
        }
        // Fill or remove any space displaced by clamping, using available room in layout order.
        let mut remaining = total - sum;
        for pane in &mut self.panes {
            let adjusted = (pane.size + remaining).clamp(pane.min, pane.max);
            remaining -= adjusted - pane.size;
            pane.size = adjusted;
        }
    }
}

const ACTIONS: [ActionSpec; 1] = [action(
    "set",
    "Set a pane's size in pixels.",
    &[param("pane", "str"), param("size", "float")],
)];

impl Behavior for Resize {
    fn describe(&self, out: &mut Describe) {
        for (name, size) in self.sizes() {
            out.attr(name.to_owned(), number(f64::from(size.round())));
        }
    }

    fn actions(&self) -> Vec<ActionSpec> {
        ACTIONS.to_vec()
    }

    fn owns(&self, action: &str) -> bool {
        action == "set"
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch_value(&ACTIONS, name, args, || {
            let pane: String = args.get(0, "pane")?;
            self.set(&pane, args.get(1, "size")?)
                .map(|size| number(f64::from(size)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Resize;
    use crate::ActionError;

    fn check(resize: &Resize, total: f32, expected: &[f32]) {
        let sizes: Vec<_> = resize.sizes().map(|(_, size)| size).collect();
        assert_eq!(sizes, expected);
        assert!((sizes.iter().sum::<f32>() - total).abs() <= 0.01);
    }

    #[test]
    fn transfers_between_adjacent_panes_within_both_bounds() -> Result<(), ActionError> {
        let mut resize = Resize::new(300.0).pane("left", 100.0, 70.0, 125.0);
        check(&resize, 125.0, &[125.0]);
        resize = resize.pane("center", 100.0, 50.0, 140.0);
        check(&resize, 265.0, &[125.0, 140.0]);
        resize = resize.pane("right", 100.0, 100.0, 150.0);
        check(&resize, 300.0, &[100.0, 100.0, 100.0]);

        assert!((resize.set("left", 200.0)? - 125.0).abs() < f32::EPSILON);
        check(&resize, 300.0, &[125.0, 75.0, 100.0]);
        resize.set("left", 0.0)?;
        check(&resize, 300.0, &[70.0, 130.0, 100.0]);
        resize.set("center", 0.0)?;
        check(&resize, 300.0, &[70.0, 80.0, 150.0]);
        resize.set("center", 200.0)?;
        check(&resize, 300.0, &[70.0, 130.0, 100.0]);
        resize.set("right", 120.0)?;
        check(&resize, 300.0, &[70.0, 110.0, 120.0]);
        assert!((resize.drag("left", 30.0)? - 100.0).abs() < f32::EPSILON);
        check(&resize, 300.0, &[100.0, 80.0, 120.0]);
        assert_eq!(
            resize.set("other", 20.0),
            Err(ActionError::Rejected(
                "no pane other; panes: left, center, right".into()
            ))
        );
        check(&resize, 300.0, &[100.0, 80.0, 120.0]);
        Ok(())
    }

    #[test]
    fn scales_and_redistributes_when_a_pane_hits_a_bound() {
        let mut resize = Resize::new(300.0)
            .pane("left", 100.0, 60.0, 150.0)
            .pane("center", 75.0, 60.0, 300.0)
            .pane("right", 125.0, 60.0, 300.0);
        check(&resize, 300.0, &[100.0, 75.0, 125.0]);
        resize.set_total(360.0);
        check(&resize, 360.0, &[120.0, 90.0, 150.0]);
        resize.set_total(480.0);
        check(&resize, 480.0, &[150.0, 130.0, 200.0]);
        resize.set_total(180.0);
        check(&resize, 180.0, &[60.0, 60.0, 60.0]);
        resize.set_total(120.0);
        check(&resize, 180.0, &[60.0, 60.0, 60.0]);
    }
}
