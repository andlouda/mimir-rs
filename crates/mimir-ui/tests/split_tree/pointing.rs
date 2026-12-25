//! What lies under a point.

use super::*;

#[test]
fn the_pane_at_a_point_is_the_one_laid_out_there() {
    let tree = one_beside_two();
    let at = |x: f32, y: f32| tree.pane_at(ROOM, 1., x, y);

    assert_eq!(at(10., 10.).map(|(pane, _)| pane), Some(1));
    assert_eq!(at(600., 10.).map(|(pane, _)| pane), Some(2));
    assert_eq!(
        at(600., 400.),
        Some((
            3,
            Rect {
                x: 501.,
                y: 301.,
                width: 500.,
                height: 300.
            }
        ))
    );
    assert_eq!(at(500.5, 10.), None, "a gap belongs to no pane");
    assert_eq!(at(600., 300.5), None);
    assert_eq!(at(2000., 10.), None, "outside the room");
    assert_eq!(at(-1., 10.), None);
}

#[test]
fn a_rectangle_holds_its_left_and_top_border_only() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert!(rect.contains(100., 50.));
    assert!(rect.contains(499.9, 249.9));
    assert!(!rect.contains(500., 150.), "the right border is outside");
    assert!(!rect.contains(300., 250.), "the bottom border is outside");
    assert!(!rect.contains(99.9, 150.));
    assert!(!rect.contains(300., 49.9));
}

#[test]
fn a_point_in_a_rectangle_belongs_to_the_side_its_triangle_is_on() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(rect.side_at(110., 150.), Some(Edge::Left));
    assert_eq!(rect.side_at(490., 150.), Some(Edge::Right));
    assert_eq!(rect.side_at(300., 60.), Some(Edge::Top));
    assert_eq!(rect.side_at(300., 240.), Some(Edge::Bottom));
    // The diagonals decide, not the distance in pixels: this point is 100
    // from the left and 90 from the top, but a quarter of the width against
    // nearly half of the height.
    assert_eq!(rect.side_at(200., 140.), Some(Edge::Left));
    assert_eq!(rect.side_at(400., 160.), Some(Edge::Right));
    assert_eq!(rect.side_at(280., 90.), Some(Edge::Top));
    assert_eq!(rect.side_at(320., 210.), Some(Edge::Bottom));
}

#[test]
fn on_a_diagonal_left_and_right_come_before_top_and_bottom() {
    let rect = Rect {
        x: 0.,
        y: 0.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(rect.side_at(200., 100.), Some(Edge::Left), "the middle");
    assert_eq!(rect.side_at(0., 0.), Some(Edge::Left), "a corner");
    assert_eq!(rect.side_at(100., 50.), Some(Edge::Left));
    assert_eq!(rect.side_at(300., 50.), Some(Edge::Right));
}

#[test]
fn a_point_outside_a_rectangle_belongs_to_no_side() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(rect.side_at(99., 150.), None);
    assert_eq!(rect.side_at(500., 150.), None);
    assert_eq!(rect.side_at(300., 49.), None);
    assert_eq!(rect.side_at(300., 250.), None);
    assert_eq!(rect.side_at(f32::NAN, 150.), None);
}

#[test]
fn a_rectangle_without_room_has_no_sides() {
    let flat = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 0.,
    };
    let thin = Rect {
        x: 100.,
        y: 50.,
        width: 0.,
        height: 200.,
    };

    assert_eq!(flat.side_at(300., 50.), None);
    assert_eq!(thin.side_at(100., 150.), None);
}

#[test]
fn the_half_on_a_side_is_where_a_dropped_pane_goes() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(
        rect.half(Edge::Left),
        Rect {
            x: 100.,
            y: 50.,
            width: 200.,
            height: 200.
        }
    );
    assert_eq!(
        rect.half(Edge::Right),
        Rect {
            x: 300.,
            y: 50.,
            width: 200.,
            height: 200.
        }
    );
    assert_eq!(
        rect.half(Edge::Top),
        Rect {
            x: 100.,
            y: 50.,
            width: 400.,
            height: 100.
        }
    );
    assert_eq!(
        rect.half(Edge::Bottom),
        Rect {
            x: 100.,
            y: 150.,
            width: 400.,
            height: 100.
        }
    );
}
