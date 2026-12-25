//! The room of each pane.

use super::*;

#[test]
fn the_layout_divides_the_room_by_the_shares() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);
    let room = Rect {
        x: 0.,
        y: 0.,
        width: 1000.,
        height: 600.,
    };

    let layout = tree.layout(room, 0.);

    assert_eq!(
        layout,
        [
            (
                1,
                Rect {
                    x: 0.,
                    y: 0.,
                    width: 500.,
                    height: 600.
                }
            ),
            (
                2,
                Rect {
                    x: 500.,
                    y: 0.,
                    width: 500.,
                    height: 300.
                }
            ),
            (
                3,
                Rect {
                    x: 500.,
                    y: 300.,
                    width: 500.,
                    height: 300.
                }
            ),
        ]
    );
}

#[test]
fn the_layout_leaves_a_gap_between_panes() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    let room = Rect {
        x: 10.,
        y: 20.,
        width: 204.,
        height: 100.,
    };

    let layout = tree.layout(room, 4.);

    assert_eq!(layout[0].1.x, 10.);
    assert_eq!(layout[0].1.width, 100.);
    assert_eq!(layout[1].1.x, 114.);
    assert_eq!(layout[1].1.width, 100.);
    assert_eq!(layout[1].1.y, 20.);
}

#[test]
fn a_divider_can_be_dragged_within_limits() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Right);

    // Moves the border between 1 and 2 by a tenth of the whole to the right.
    assert!(tree.move_divider(1, Edge::Right, 0.1));
    let Some(Node::Split { shares, .. }) = tree.root() else {
        panic!("a split");
    };
    assert!((shares[0] - 0.6).abs() < 1e-5 && (shares[1] - 0.15).abs() < 1e-5);
    assert_well_formed(&tree);

    // Far too much: the neighbour keeps a minimum.
    tree.move_divider(1, Edge::Right, 5.);
    let Some(Node::Split { shares, .. }) = tree.root() else {
        panic!("a split");
    };
    assert!(shares[1] >= 0.05, "{shares:?}");
    assert_well_formed(&tree);

    assert!(
        !tree.move_divider(1, Edge::Left, 0.1),
        "no border on that side"
    );
    assert!(!tree.move_divider(1, Edge::Top, 0.1));
}

#[test]
fn the_neighbour_in_a_direction_is_the_pane_that_touches_that_side() {
    // [1 {2 3}]
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);

    assert_eq!(tree.neighbour(1, Edge::Right), Some(2));
    assert_eq!(tree.neighbour(2, Edge::Left), Some(1));
    assert_eq!(tree.neighbour(3, Edge::Left), Some(1));
    assert_eq!(tree.neighbour(2, Edge::Bottom), Some(3));
    assert_eq!(tree.neighbour(3, Edge::Top), Some(2));
    assert_eq!(tree.neighbour(1, Edge::Left), None);
    assert_eq!(tree.neighbour(3, Edge::Bottom), None);
    assert_eq!(tree.neighbour(9, Edge::Left), None);
}
