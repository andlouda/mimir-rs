//! The guard against the grid library itself, where a terminal as Mimir
//! makes it cannot show the difference.

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Handler, KeyboardModes};

use super::{Guard, Titles};

struct Size;

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        4
    }

    fn screen_lines(&self) -> usize {
        4
    }

    fn columns(&self) -> usize {
        10
    }
}

struct Quiet;

impl EventListener for Quiet {
    fn send_event(&self, _event: Event) {}
}

/// Finding TB-10 of the review of this branch. With the keyboard protocol
/// of kitty switched on, the library keeps the modes a program puts aside
/// (`CSI > u`) and, once it holds 4096 of them, takes an entry off the
/// stack of titles instead, which is empty: output alone ends the
/// program. Mimir has the protocol off; this keeps a later switch from
/// bringing the crash along.
///
/// Fails without the count in `Guard::push_keyboard_mode`: the library
/// panics at the 4097th mode.
#[test]
fn modes_of_the_keyboard_put_aside_have_a_limit_before_the_librarys() {
    let config = Config {
        kitty_keyboard: true,
        ..Config::default()
    };
    let mut term = Term::new(config, &Size, Quiet);
    let mut titles = Titles::default();
    let mut guard = Guard::new(&mut term, &mut titles);

    for _ in 0..5000 {
        guard.push_keyboard_mode(KeyboardModes::DISAMBIGUATE_ESC_CODES);
    }
    // Taking some back makes room for as many again, and no more.
    guard.pop_keyboard_modes(3);
    for _ in 0..5000 {
        guard.push_keyboard_mode(KeyboardModes::DISAMBIGUATE_ESC_CODES);
    }
    guard.pop_keyboard_modes(u16::MAX);
}
