//! The sizes and surfaces an agent chat is drawn with: one lane for the
//! conversation and the message box.

/// The least margin each side of the lane: the marks and the scrollbar fit in
/// it however narrow the pane is.
pub const MARGIN: f32 = 20.0;
/// How far the conversation fades out over the message box.
pub const FADE: f32 = 28.0;

/// The margin each side of the lane in a pane `width` wide, and the lane, as
/// wide as the person's settings let it get.
pub fn lane(width: f32) -> (f32, f32) {
    lane_up_to(width, crate::theme::chat_lane())
}

fn lane_up_to(width: f32, widest: f32) -> (f32, f32) {
    let lane = (width - 2.0 * MARGIN).clamp(0.0, widest);
    (((width - lane) / 2.0).max(MARGIN), lane)
}

#[cfg(test)]
mod tests {
    use super::lane_up_to;
    use crate::theme::CHAT_LANE;

    #[test]
    fn the_lane_fills_a_narrow_pane_and_stays_centred_in_a_wide_one() {
        let lane = |width| lane_up_to(width, CHAT_LANE);
        assert_eq!(lane(380.0), (20.0, 340.0));
        assert_eq!(lane(700.0), (20.0, 660.0));
        assert_eq!(lane(1000.0), (132.0, 736.0));
        assert_eq!(lane(10.0).1, 0.0);
        assert_eq!(lane_up_to(1600.0, 100_000.0), (20.0, 1560.0));
    }
}
