use super::{action, dispatch, param};
use crate::{ActionError, ActionSpec, Args, Behavior, Describe, Value};
use std::ops::Range;

/// The visible window of a fixed-height list. Use a separate [`crate::List`] to query its rows.
#[derive(Debug, Clone)]
pub struct Viewport {
    rows: usize,
    row_height: f64,
    offset: f64,
    height: f64,
    stick_to_bottom: bool,
}

impl Viewport {
    /// Start with no rows and a zero-height window. Invalid row heights use one pixel.
    pub fn new(row_height: f32) -> Self {
        Self {
            rows: 0,
            row_height: if row_height.is_finite() && row_height > 0.0 {
                f64::from(row_height)
            } else {
                1.0
            },
            offset: 0.0,
            height: 0.0,
            stick_to_bottom: false,
        }
    }

    /// Follow the bottom on row count or layout changes when already within half a row of it.
    /// Scrolling farther away suspends following until the viewport returns to the bottom.
    #[must_use]
    pub fn stick_to_bottom(mut self, on: bool) -> Self {
        self.stick_to_bottom = on;
        self
    }

    /// Replace the row count, clamping the offset and following the bottom when enabled.
    pub fn set_rows(&mut self, rows: usize) {
        let follow = self.stick_to_bottom && self.at_bottom();
        self.rows = rows;
        self.adjust_offset(follow);
    }

    /// Append rows, following the bottom when enabled.
    pub fn append(&mut self, n: usize) {
        self.set_rows(self.rows.saturating_add(n));
    }

    /// Set the height from layout. Negative or non-finite heights are ignored.
    pub fn set_height(&mut self, px: f32) {
        if px.is_finite() && px >= 0.0 {
            let follow = self.stick_to_bottom && self.at_bottom();
            self.height = f64::from(px);
            self.adjust_offset(follow);
        }
    }

    /// Scroll by a signed pixel delta within the content bounds. NaN is ignored.
    pub fn scroll_by(&mut self, px: f32) {
        if !px.is_nan() {
            self.offset = (self.offset + f64::from(px)).clamp(0.0, self.max_offset());
        }
    }

    /// Scroll the least distance that shows as much of the row as the window can fit.
    ///
    /// # Errors
    /// Rejects an index outside the list.
    pub fn scroll_to(&mut self, index: usize) -> Result<(), ActionError> {
        if index >= self.rows {
            return Err(ActionError::Rejected(format!(
                "row {index} doesn't exist ({} rows)",
                self.rows
            )));
        }
        let top = self.row_top(index);
        let bottom_aligned = self.row_top(index + 1) - self.height;
        self.offset = self
            .offset
            .clamp(top.min(bottom_aligned), top.max(bottom_aligned));
        self.adjust_offset(false);
        Ok(())
    }

    /// Return the scroll offset in pixels from the top.
    #[allow(clippy::cast_possible_truncation)]
    pub fn offset(&self) -> f32 {
        self.offset as f32
    }

    /// Return the rows intersecting the half-open window `[offset, offset + height)`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn visible_range(&self) -> Range<usize> {
        let first = ((self.offset / self.row_height).floor() as usize).min(self.rows);
        let end = if self.height == 0.0 {
            first
        } else {
            ((self.offset + self.height) / self.row_height).ceil() as usize
        };
        first..end.min(self.rows)
    }

    /// Whether the offset is within half a row of the furthest scroll position.
    pub fn at_bottom(&self) -> bool {
        self.max_offset() - self.offset <= self.row_height / 2.0
    }

    #[allow(clippy::cast_precision_loss)]
    fn row_top(&self, index: usize) -> f64 {
        index as f64 * self.row_height
    }

    fn max_offset(&self) -> f64 {
        (self.row_top(self.rows) - self.height).max(0.0)
    }

    fn adjust_offset(&mut self, follow: bool) {
        let max = self.max_offset();
        self.offset = if follow { max } else { self.offset.min(max) };
    }
}

const ACTIONS: [ActionSpec; 1] = [action(
    "scroll_to",
    "Bring a row into view.",
    &[param("index", "int")],
)];

impl Behavior for Viewport {
    fn describe(&self, out: &mut Describe) {
        out.attr("rows", self.rows);
        if self.rows > 0 {
            out.attr("top", self.visible_range().start)
                .flag("bottom", self.at_bottom());
        }
    }

    fn actions(&self) -> Vec<ActionSpec> {
        ACTIONS.to_vec()
    }

    fn owns(&self, action: &str) -> bool {
        action == "scroll_to"
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch(&ACTIONS, name, args, || {
            self.scroll_to(args.get(0, "index")?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Viewport;
    use crate::ActionError;

    #[test]
    fn visible_rows_intersect_the_window() {
        let mut viewport = Viewport::new(10.0);
        viewport.set_rows(10);
        viewport.set_height(20.0);
        assert_eq!(viewport.visible_range(), 0..2);
        viewport.scroll_by(15.0);
        assert_eq!(viewport.visible_range(), 1..4);
        viewport.scroll_by(5.0);
        assert_eq!(viewport.visible_range(), 2..4);
        viewport.scroll_by(100.0);
        assert_eq!(viewport.visible_range(), 8..10);
        viewport.set_rows(4);
        assert_eq!(viewport.visible_range(), 2..4);
        viewport.scroll_by(-100.0);
        assert_eq!(viewport.visible_range(), 0..2);
    }

    #[test]
    fn scroll_to_moves_just_far_enough() -> Result<(), ActionError> {
        let mut viewport = Viewport::new(10.0);
        viewport.set_rows(10);
        viewport.set_height(25.0);
        viewport.scroll_to(4)?;
        assert!((viewport.offset() - 25.0).abs() < f32::EPSILON);
        viewport.scroll_to(3)?;
        assert!((viewport.offset() - 25.0).abs() < f32::EPSILON);
        viewport.scroll_to(2)?;
        assert!((viewport.offset() - 20.0).abs() < f32::EPSILON);

        viewport.set_height(5.0);
        viewport.scroll_to(4)?;
        assert!((viewport.offset() - 40.0).abs() < f32::EPSILON);
        viewport.scroll_to(2)?;
        assert!((viewport.offset() - 25.0).abs() < f32::EPSILON);
        assert_eq!(viewport.visible_range(), 2..3);
        assert_eq!(
            viewport.scroll_to(10),
            Err(ActionError::Rejected(
                "row 10 doesn't exist (10 rows)".into()
            ))
        );
        assert_eq!(viewport.visible_range(), 2..3);
        Ok(())
    }

    #[test]
    fn follows_the_bottom_until_scrolled_away() {
        let mut viewport = Viewport::new(10.0).stick_to_bottom(true);
        viewport.set_height(20.0);
        viewport.set_rows(4);
        assert_eq!(viewport.visible_range(), 2..4);
        viewport.append(2);
        assert_eq!(viewport.visible_range(), 4..6);
        viewport.scroll_by(-5.0);
        assert!(viewport.at_bottom());
        viewport.scroll_by(-1.0);
        assert!(!viewport.at_bottom());
        viewport.append(2);
        assert_eq!(viewport.visible_range(), 3..6);
        viewport.scroll_by(100.0);
        viewport.append(1);
        assert!(viewport.at_bottom());
        assert_eq!(viewport.visible_range(), 7..9);
        viewport.set_height(30.0);
        assert_eq!(viewport.visible_range(), 6..9);
    }

    #[test]
    fn empty_content_and_empty_layout() {
        let mut viewport = Viewport::new(10.0);
        assert_eq!(viewport.visible_range(), 0..0);
        assert!(viewport.at_bottom());
        assert_eq!(
            viewport.scroll_to(0),
            Err(ActionError::Rejected("row 0 doesn't exist (0 rows)".into()))
        );
        viewport.set_rows(4);
        viewport.scroll_by(15.0);
        assert_eq!(viewport.visible_range(), 1..1);
        viewport.set_height(10.0);
        for invalid in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            viewport.set_height(invalid);
            assert_eq!(viewport.visible_range(), 1..3);
        }
        viewport.set_rows(0);
        assert_eq!(viewport.visible_range(), 0..0);
        assert!(viewport.at_bottom());
    }
}
