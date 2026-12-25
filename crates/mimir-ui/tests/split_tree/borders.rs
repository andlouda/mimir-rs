//! The borders between panes.

use super::*;

/// `[{[1 2] 3} 4]`: three levels of splits.
fn three_levels() -> SplitTree<u32> {
    let mut tree = tree_of(1);
    tree.insert(4, Some(1), Edge::Right);
    tree.insert(3, Some(1), Edge::Bottom);
    tree.insert(2, Some(1), Edge::Right);
    assert_eq!(shape_of(&tree), "[{[1 2] 3} 4]");
    tree
}

#[test]
fn the_borders_lie_in_the_gaps_between_neighbours() {
    let tree = one_beside_two();

    assert_eq!(
        tree.borders(ROOM, 1.),
        [
            Border {
                pane: 1,
                edge: Edge::Right,
                rect: Rect {
                    x: 500.,
                    y: 0.,
                    width: 1.,
                    height: 601.
                },
                extent: 1000.,
            },
            Border {
                pane: 2,
                edge: Edge::Bottom,
                rect: Rect {
                    x: 501.,
                    y: 300.,
                    width: 500.,
                    height: 1.
                },
                extent: 600.,
            },
        ]
    );
}

#[test]
fn a_tree_without_a_split_has_no_borders() {
    assert!(SplitTree::<u32>::new().borders(ROOM, 1.).is_empty());
    assert!(tree_of(1).borders(ROOM, 1.).is_empty());
}

#[test]
fn a_border_is_named_by_a_pane_that_reaches_it() {
    // The border between `{[1 2] 3}` and 4 is on the right of pane 2, not of
    // pane 1: the right side of pane 1 is the border to pane 2.
    let names: Vec<(u32, Edge)> = three_levels()
        .borders(ROOM, 1.)
        .iter()
        .map(|border| (border.pane, border.edge))
        .collect();

    assert_eq!(
        names,
        [(2, Edge::Right), (1, Edge::Bottom), (1, Edge::Right)]
    );
}

#[test]
fn moving_a_border_by_its_name_moves_that_border_and_none_before_it() {
    let tree = three_levels();
    let before = tree.borders(ROOM, 1.);

    for (index, border) in before.iter().enumerate() {
        let mut moved = tree.clone();
        assert!(moved.move_divider(border.pane, border.edge, border.amount(10.)));

        let after = moved.borders(ROOM, 1.);
        assert_eq!(
            (after[index].pane, after[index].edge),
            (border.pane, border.edge)
        );
        let distance = after[index].position() - border.position();
        assert!(
            (distance - 10.).abs() < 1e-2,
            "border {index} moved by {distance}"
        );
        assert_eq!(after[..index], before[..index], "those before it stay");
    }
}

#[test]
fn the_position_of_a_border_is_where_its_gap_starts() {
    let borders = one_beside_two().borders(ROOM, 1.);

    assert_eq!(borders[0].position(), 500., "from the left");
    assert_eq!(borders[1].position(), 300., "from the top");
}

#[test]
fn the_grip_of_a_border_is_wider_than_its_gap() {
    let borders = one_beside_two().borders(ROOM, 1.);

    assert_eq!(
        borders[0].grip(6.),
        Rect {
            x: 497.5,
            y: 0.,
            width: 6.,
            height: 601.
        }
    );
    assert_eq!(
        borders[1].grip(6.),
        Rect {
            x: 501.,
            y: 297.5,
            width: 500.,
            height: 6.
        }
    );
    assert_eq!(
        borders[0].grip(0.5),
        borders[0].rect,
        "never narrower than the gap"
    );
}

#[test]
fn a_distance_is_a_part_of_the_room_the_neighbours_share() {
    let borders = one_beside_two().borders(ROOM, 1.);

    assert_eq!(borders[0].amount(100.), 0.1, "of 1000 across");
    assert_eq!(borders[1].amount(-150.), -0.25, "of 600 down");
}

#[test]
fn in_a_room_without_size_no_border_moves() {
    let mut tree = one_beside_two();
    let unchanged = tree.clone();
    let nothing = Rect {
        x: 0.,
        y: 0.,
        width: 0.,
        height: 0.,
    };

    let borders = tree.borders(nothing, 1.);

    assert_eq!(borders.len(), 2);
    for border in borders {
        assert_eq!(border.extent, 0.);
        assert_eq!(border.amount(10.), 0., "nothing is divided by nothing");
        assert!(tree.move_divider(border.pane, border.edge, border.amount(10.)));
    }
    assert_eq!(tree, unchanged);
    assert_eq!(tree.pane_at(nothing, 1., 0., 0.), None);
    assert_eq!(nothing.side_at(0., 0.), None);
}
