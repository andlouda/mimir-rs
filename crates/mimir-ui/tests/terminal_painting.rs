//! What the terminal pane paints besides text: cell backgrounds and the
//! cursor. Text itself cannot be read back from the test window.

use gpui::{rgb, Bounds, Entity, Hsla, Pixels, TestAppContext, VisualContext, VisualTestContext};
use mimir_term::{default_color, Terminal};
use mimir_ui::terminal::{self, Geometry, TerminalView, CURSOR_COLOR};

fn open<'a>(
    cx: &'a mut TestAppContext,
    output: &[u8],
) -> (Entity<TerminalView>, &'a mut VisualTestContext, Geometry) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(80, 24, 100);
    terminal.feed(output);
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx));
    cx.focus(&view);
    let geometry = view
        .read_with(cx, |view, _| view.geometry())
        .expect("the element was painted");
    (view, cx, geometry)
}

/// The quads of one colour, in logical pixels.
fn quads_of(cx: &mut VisualTestContext, color: Hsla) -> Vec<Bounds<Pixels>> {
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(color))
            .map(|quad| quad.bounds.map(|value| Pixels::from(value.0 / scale)))
            .collect()
    })
}

fn cells(geometry: Geometry, row: usize, from: usize, to: usize) -> Bounds<Pixels> {
    let start = geometry.cell_center(row, from);
    Bounds::new(
        gpui::point(
            start.x - geometry.cell_width / 2.,
            start.y - geometry.line_height / 2.,
        ),
        gpui::size(geometry.cell_width * (to - from), geometry.line_height),
    )
}

fn close_to(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let near = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 1.;
    near(a.origin.x, b.origin.x)
        && near(a.origin.y, b.origin.y)
        && near(a.size.width, b.size.width)
        && near(a.size.height, b.size.height)
}

fn color(index: usize) -> Hsla {
    rgb(default_color(index).to_hex()).into()
}

#[gpui::test]
fn a_cell_background_is_painted_behind_its_cells(cx: &mut TestAppContext) {
    let (_view, cx, geometry) = open(cx, b"ab\x1b[44mcd\x1b[0m\r\n\x1b[41m \x1b[0m");

    let blue = quads_of(cx, color(4));
    let red = quads_of(cx, color(1));

    assert_eq!(blue.len(), 1);
    assert!(
        close_to(blue[0], cells(geometry, 0, 2, 4)),
        "{:?} is not {:?}",
        blue[0],
        cells(geometry, 0, 2, 4)
    );
    assert_eq!(red.len(), 1);
    assert!(close_to(red[0], cells(geometry, 1, 0, 1)));
}

#[gpui::test]
fn the_cursor_is_painted_at_its_cell(cx: &mut TestAppContext) {
    let (_view, cx, geometry) = open(cx, b"abc\r\nde");

    let cursor = quads_of(cx, gpui::rgba(CURSOR_COLOR).into());

    assert_eq!(cursor.len(), 1);
    assert!(close_to(cursor[0], cells(geometry, 1, 2, 3)));
}

#[gpui::test]
fn a_cursor_the_program_hid_is_not_painted(cx: &mut TestAppContext) {
    let (view, cx, _geometry) = open(cx, b"abc");
    assert_eq!(quads_of(cx, gpui::rgba(CURSOR_COLOR).into()).len(), 1);

    view.update(cx, |view, cx| view.feed(b"\x1b[?25l", cx));

    assert_eq!(quads_of(cx, gpui::rgba(CURSOR_COLOR).into()).len(), 0);
}

#[gpui::test]
fn the_cursor_stays_on_its_line_when_the_view_scrolls_back(cx: &mut TestAppContext) {
    let mut output = Vec::new();
    for line in 0..100 {
        output.extend_from_slice(format!("line {line}\r\n").as_bytes());
    }
    // Puts the cursor on the tenth row of the screen.
    output.extend_from_slice(b"\x1b[10;1H");
    let (view, cx, geometry) = open(cx, &output);
    let cursor = |cx: &mut VisualTestContext| quads_of(cx, gpui::rgba(CURSOR_COLOR).into());
    assert!(close_to(cursor(cx)[0], cells(geometry, 9, 0, 1)));

    view.update(cx, |view, cx| view.scroll_display(3, cx));
    assert_eq!(cursor(cx).len(), 1);
    assert!(close_to(cursor(cx)[0], cells(geometry, 12, 0, 1)));

    view.update(cx, |view, cx| view.scroll_display(30, cx));
    assert_eq!(cursor(cx).len(), 0, "the cursor row is out of view");
}

#[gpui::test]
fn a_pane_without_the_keyboard_shows_a_hollow_cursor(cx: &mut TestAppContext) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(80, 24, 100);
    terminal.feed(b"abc");
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx));
    let geometry = view.read_with(cx, |view, _| view.geometry()).unwrap();
    let cursor: Hsla = gpui::rgba(CURSOR_COLOR).into();

    // The outline arrives as four quads of the cell's size, each cut down
    // to one edge by what it may paint on.
    let edges: Vec<(f32, f32)> = cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(cursor))
            .map(|quad| {
                let visible = quad.content_mask.bounds.size;
                (visible.width.0 / scale, visible.height.0 / scale)
            })
            .collect()
    });

    assert_eq!(edges.len(), 4);
    for (width, height) in edges {
        let thin = width < f32::from(geometry.cell_width) / 2.
            || height < f32::from(geometry.line_height) / 2.;
        assert!(thin, "a part of the cursor is {width} by {height} pixels");
    }
}

/// The quads as large as the whole pane or larger, whatever their colour.
fn fills(cx: &mut VisualTestContext, geometry: Geometry) -> usize {
    let whole = cells(geometry, 0, 0, 80);
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                quad.bounds.size.width.0 / scale >= f32::from(whole.size.width)
                    && quad.bounds.size.height.0 / scale >= f32::from(geometry.line_height) * 24.
            })
            .count()
    })
}

#[gpui::test]
fn the_pane_fills_its_background(cx: &mut TestAppContext) {
    let (_view, cx, geometry) = open(cx, b"text");

    assert_eq!(fills(cx, geometry), 1);
}

#[gpui::test]
fn the_pane_leaves_its_background_out_where_the_cleared_window_has_its_colour(
    cx: &mut TestAppContext,
) {
    // Drawing in software, every painted area costs time, and a window that
    // was cleared is black already: the colour of the terminal's background.
    cx.update(|cx| {
        cx.set_global(terminal::Drawing {
            fill_background: false,
        })
    });
    let (view, cx, geometry) = open(cx, b"plain \x1b[41mred\x1b[0m");

    assert_eq!(fills(cx, geometry), 0);
    // Cells with a background of their own are still painted.
    let red = quads_of(cx, color(1));
    assert_eq!(red.len(), 1);
    assert!(close_to(red[0], cells(geometry, 0, 6, 9)));
    // The colour a program is told is the one that is seen: black.
    assert_eq!(
        view.read_with(cx, |view, _| view
            .terminal()
            .color(mimir_term::palette::BACKGROUND)),
        mimir_term::Rgb::from_hex(0x000000)
    );
}
