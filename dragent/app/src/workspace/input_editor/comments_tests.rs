use super::comments::card_top;

#[test]
fn the_card_goes_under_the_lines_or_over_them_when_only_that_has_room() {
    // Room under them.
    assert_eq!(card_top(40.0, 60.0, 100.0, 400.0), 60.0);
    // The file ends here: over them.
    assert_eq!(card_top(340.0, 360.0, 100.0, 400.0), 240.0);
    // Neither: it stays in the view.
    assert_eq!(card_top(20.0, 380.0, 100.0, 400.0), 300.0);
    // Scrolled out at the top, and at the bottom.
    assert_eq!(card_top(-90.0, -60.0, 100.0, 400.0), 0.0);
    assert_eq!(card_top(900.0, 920.0, 100.0, 400.0), 300.0);
}
