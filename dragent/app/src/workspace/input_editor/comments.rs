//! Commenting on lines: the + in the gutter of the line under the pointer,
//! dragging it over several lines, and where the card to write in goes. The
//! card itself belongs to whoever shows the editor.

use super::*;

/// The width the + takes, over the end of the line's number.
const MARK: f32 = 18.0;

/// Where a card `card` tall starts in a view `view` tall, for lines from `top`
/// to `bottom`.
pub(super) fn card_top(top: f32, bottom: f32, card: f32, view: f32) -> f32 {
    let lowest = (view - card).max(0.0);
    if bottom <= lowest || top < card {
        bottom.clamp(0.0, lowest)
    } else {
        (top - card).min(lowest)
    }
}

impl InputEditor {
    /// Offer comments on the lines of a file opened here. Its Git diff always
    /// offers them.
    pub fn offer_line_comments(&mut self) {
        self.line_comments = true;
    }

    fn comments_on_file(&self) -> bool {
        self.line_comments && self.git_diff_projection.is_none() && self.is_source_editor()
    }

    /// The line at `pos` that a comment can be about: `(number, deleted)`.
    pub(crate) fn diff_comment_line_at(
        &self,
        pos: Vector2F,
        ctx: &ViewContext<Self>,
    ) -> Option<(usize, bool)> {
        if self.git_diff_projection.is_none() && !self.comments_on_file() {
            return None;
        }
        let bounds = ctx
            .element_position_by_id(&self.viewport_position_id())
            .or_else(|| ctx.element_position_by_id(&self.position_id()))?;
        let y = pos.y() - bounds.origin().y() + self.scroll_state.scroll_start().as_f32().max(0.0);
        let row = (y.max(0.0) / self.line_height()).floor() as usize;
        let Some(projection) = self.git_diff_projection.as_ref() else {
            if self.document_capabilities.large_file {
                return (row < self.buffer.line_count()).then_some((row + 1, false));
            }
            let rows = self.shown_rows(ctx.font_cache());
            return rows.get(row).map(|row| (row.source_line, false));
        };
        match projection.rows.get(row)? {
            GitDiffDisplayRow::Deleted { old_line, .. } => Some((*old_line, true)),
            GitDiffDisplayRow::Current { line, .. } => Some((*line, false)),
            _ => None,
        }
    }

    /// Track which line the pointer is on, anywhere along it, so its gutter
    /// shows the comment + without aiming at the line numbers.
    pub(crate) fn update_diff_comment_hover(&mut self, pos: Vector2F, ctx: &mut ViewContext<Self>) {
        let inside = ctx
            .element_position_by_id(&self.viewport_position_id())
            .or_else(|| ctx.element_position_by_id(&self.position_id()))
            .is_some_and(|bounds| bounds.contains_point(pos));
        let line = inside.then(|| self.diff_comment_line_at(pos, ctx)).flatten();
        if line != self.diff_comment_hover_line {
            self.diff_comment_hover_line = line;
            ctx.notify();
        }
    }

    /// Where the + is across the gutter of a plain file: over the number,
    /// clear of the breakpoint and folding lanes on either side.
    pub(crate) fn comment_mark_lane(&self) -> std::ops::Range<f32> {
        let end = self.source_gutter_width() - EDITOR_FOLD_ZONE_WIDTH;
        let start = (end - MARK).max(EDITOR_BREAKPOINT_ZONE_WIDTH);
        // Without numbers there is only the space between the lanes.
        start..end.max(start + MARK / 2.0)
    }

    /// A press on a plain file's +, `x` into the gutter: a comment begins.
    pub(crate) fn press_comment_mark(
        &mut self,
        pos: Vector2F,
        x: f32,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        if !self.comments_on_file() || !self.comment_mark_lane().contains(&x) {
            return false;
        }
        let Some(line) = self.diff_comment_line_at(pos, ctx) else {
            return false;
        };
        self.diff_comment_drag = Some(line);
        self.show_commented_lines(line.0, line.0);
        ctx.notify();
        true
    }

    pub(crate) fn show_commented_lines(&mut self, from: usize, to: usize) {
        if self.comments_on_file() {
            self.commented_lines = Some((from.min(to), from.max(to)));
        }
    }

    /// The lines a comment is being written about, first and last.
    #[cfg(test)]
    pub(crate) fn commented_lines(&self) -> Option<(usize, usize)> {
        self.commented_lines
    }

    /// A card `height` tall is open about lines `first` to `last`.
    pub fn set_commented_lines(
        &mut self,
        first: usize,
        last: usize,
        height: f32,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.comment_card == height && self.commented_lines == Some((first, last)) {
            return;
        }
        self.commented_lines = Some((first, last));
        self.comment_card = height;
        self.make_room_for_comment(ctx);
        ctx.notify();
    }

    pub fn clear_commented_lines(&mut self, ctx: &mut ViewContext<Self>) {
        self.comment_card = 0.0;
        if self.commented_lines.take().is_some() {
            ctx.notify();
        }
    }

    /// The text of lines `first` to `last`, counted from 1.
    pub fn lines_between(&self, first: usize, last: usize) -> String {
        let last = last.min(self.buffer.line_count());
        let lines: Vec<String> = (first.max(1)..=last)
            .map(|line| self.source_line_text(line - 1).trim_end_matches(['\r', '\n']).to_string())
            .collect();
        lines.join("\n")
    }

    /// The first row of line `line`'s text on screen, among the rows shown.
    fn shown_row_of(&self, line: usize, app: &AppContext) -> usize {
        if self.document_capabilities.large_file {
            return line.saturating_sub(1);
        }
        let rows = self.shown_rows(app.font_cache());
        // Rows come in order of their lines.
        let (mut low, mut high) = (0, rows.len());
        while low < high {
            let middle = (low + high) / 2;
            if rows.get(middle).is_some_and(|row| row.source_line < line) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Scroll so the card fits under the commented lines, as far as the file
    /// goes.
    fn make_room_for_comment(&mut self, ctx: &mut ViewContext<Self>) {
        let Some((_, last)) = self.commented_lines else { return };
        let Some(bounds) = ctx.element_position_by_id(&self.viewport_position_id()) else {
            return;
        };
        let scroll = self.scroll_state.scroll_start().as_f32().max(0.0);
        let bottom = (self.shown_row_of(last, ctx) + 1) as f32 * self.line_height();
        let over = bottom - scroll + self.comment_card - bounds.height();
        // The line itself stays in view.
        let most = (bottom - scroll - self.line_height()).max(0.0);
        if over > 0.0 {
            let rows = self.shown_row_of(self.buffer.line_count(), ctx) + 1;
            let end = (rows as f32 * self.line_height() - bounds.height()).max(scroll);
            self.scroll_state.scroll_to((scroll + over.min(most)).min(end).into_pixels());
            ctx.notify();
        }
    }

    /// The saved position the card goes under.
    pub fn comment_anchor_id(&self) -> String {
        format!("{}_comment", self.position_id())
    }

    /// A diff line's gutter with the comment +. It shows while the pointer
    /// is anywhere on the line (`line` is `(number, deleted)`), and the
    /// gutter's own hover state is kept per line so it survives redraws.
    pub(crate) fn render_diff_comment_gutter(
        &self,
        line: (usize, bool),
        gutter: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let line_hovered = self.diff_comment_hover_line == Some(line);
        let hover = {
            let mut handles = self.diff_comment_hover.borrow_mut();
            if handles.len() > 4096 {
                handles.clear();
            }
            handles
                .entry(format!("{}:{}", line.0, line.1))
                .or_default()
                .clone()
        };
        let mark = self.comment_mark(20.0);
        Hoverable::new(hover, move |state| {
            if !state.is_hovered() && !line_hovered {
                return gutter;
            }
            Stack::new()
                .with_child(gutter)
                .with_positioned_child(
                    mark,
                    OffsetPositioning::offset_from_parent(
                        vec2f(0.0, 0.0),
                        ParentOffsetBounds::ParentByPosition,
                        ParentAnchor::MiddleRight,
                        ChildAnchor::MiddleRight,
                    ),
                )
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .finish()
    }

    fn comment_mark(&self, width: f32) -> Box<dyn Element> {
        let badge = Container::new(render_icon(
            AppIcon::Plus,
            self.theme.background,
            crate::theme::scaled(10.0),
        ))
        .with_uniform_padding(2.0)
        .with_background_color(self.theme.accent)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .finish();
        ConstrainedBox::new(Align::new(badge).finish())
            .with_width(width)
            .with_height(self.line_height())
            .finish()
    }

    /// A plain line's gutter, with the + while the pointer is on the line.
    pub(crate) fn with_comment_mark(
        &self,
        line: usize,
        gutter: Box<dyn Element>,
    ) -> Box<dyn Element> {
        if !self.comments_on_file()
            || self.diff_comment_drag.is_some()
            || self.diff_comment_hover_line != Some((line, false))
        {
            return gutter;
        }
        let lane = self.comment_mark_lane();
        // Covers the digits under it: a + over half a number reads badly.
        let mark = Container::new(self.comment_mark(lane.end - lane.start))
            .with_background_color(self.theme.content_background())
            .finish();
        Stack::new()
            .with_child(gutter)
            .with_positioned_child(
                mark,
                OffsetPositioning::offset_from_parent(
                    vec2f(lane.start, 0.0),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::MiddleLeft,
                    ChildAnchor::MiddleLeft,
                ),
            )
            .finish()
    }

    /// The lines being commented on stand out.
    pub(crate) fn with_comment_tint(
        &self,
        line: usize,
        code: Box<dyn Element>,
    ) -> Box<dyn Element> {
        match self.commented_lines {
            Some((first, last)) if (first..=last).contains(&line) => Container::new(code)
                .with_background_color(ColorU { a: 40, ..self.theme.accent })
                .finish(),
            _ => code,
        }
    }

    /// Marks where the card's top goes: under the last commented line, or over
    /// the first when only that has room; at the edge of the view while the
    /// lines are scrolled out of it.
    pub(crate) fn with_comment_anchor(
        &self,
        editor: Box<dyn Element>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let Some((first, last)) = self.commented_lines.filter(|_| self.comments_on_file()) else {
            return editor;
        };
        let scroll = self.scroll_state.scroll_start().as_f32().max(0.0);
        let y = card_top(
            self.shown_row_of(first, app) as f32 * self.line_height() - scroll,
            (self.shown_row_of(last, app) + 1) as f32 * self.line_height() - scroll,
            self.comment_card,
            self.available_height.get(),
        );
        let anchor = SavePosition::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(1.0)
                .with_height(1.0)
                .finish(),
            &self.comment_anchor_id(),
        )
        .finish();
        Stack::new()
            .with_child(editor)
            .with_positioned_child(
                anchor,
                OffsetPositioning::offset_from_parent(
                    vec2f(self.source_gutter_width(), y),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            )
            .finish()
    }
}
