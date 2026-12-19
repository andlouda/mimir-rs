//! Colours of the terminal.

/// A colour with eight bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// From `0xRRGGBB`.
    pub const fn from_hex(hex: u32) -> Self {
        Self {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
        }
    }

    /// As `0xRRGGBB`.
    pub const fn to_hex(self) -> u32 {
        (self.r as u32) << 16 | (self.g as u32) << 8 | self.b as u32
    }

    /// Two thirds of the brightness, for the "dim" attribute.
    pub const fn dimmed(self) -> Self {
        Self {
            r: (self.r as u16 * 2 / 3) as u8,
            g: (self.g as u16 * 2 / 3) as u8,
            b: (self.b as u16 * 2 / 3) as u8,
        }
    }
}

/// Index of the default text colour.
pub const FOREGROUND: usize = 256;
/// Index of the default background colour.
pub const BACKGROUND: usize = 257;
/// Index of the cursor colour.
pub const CURSOR: usize = 258;
/// Number of colour indices: 256 indexed colours and the named ones of the
/// terminal library (foreground, background, cursor, dim colours).
pub const COLOR_COUNT: usize = 269;

const DEFAULT_FOREGROUND: Rgb = Rgb::from_hex(0xd0d4dc);
// Black, not a dark tint: a window that was cleared has this colour already,
// so an interface that draws in software need not paint the background.
const DEFAULT_BACKGROUND: Rgb = Rgb::from_hex(0x000000);

/// The sixteen ANSI colours: black, red, green, yellow, blue, magenta, cyan,
/// white, then their bright variants.
const ANSI: [Rgb; 16] = [
    Rgb::from_hex(0x1d1f21),
    Rgb::from_hex(0xcc6666),
    Rgb::from_hex(0xb5bd68),
    Rgb::from_hex(0xf0c674),
    Rgb::from_hex(0x81a2be),
    Rgb::from_hex(0xb294bb),
    Rgb::from_hex(0x8abeb7),
    Rgb::from_hex(0xc5c8c6),
    Rgb::from_hex(0x666666),
    Rgb::from_hex(0xd54e53),
    Rgb::from_hex(0xb9ca4a),
    Rgb::from_hex(0xe7c547),
    Rgb::from_hex(0x7aa6da),
    Rgb::from_hex(0xc397d8),
    Rgb::from_hex(0x70c0b1),
    Rgb::from_hex(0xeaeaea),
];

/// The colour behind an index while the program has not set its own.
///
/// 0 to 15 are the ANSI colours, 16 to 231 the colour cube and 232 to 255
/// the grey ramp of xterm, then follow foreground, background, cursor, the
/// eight dim colours, bright foreground and dim foreground.
pub fn default_color(index: usize) -> Rgb {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => ANSI[index],
        16..=231 => {
            let index = index - 16;
            Rgb {
                r: CUBE[index / 36],
                g: CUBE[index / 6 % 6],
                b: CUBE[index % 6],
            }
        }
        232..=255 => {
            let grey = (8 + 10 * (index - 232)) as u8;
            Rgb {
                r: grey,
                g: grey,
                b: grey,
            }
        }
        BACKGROUND => DEFAULT_BACKGROUND,
        259..=266 => ANSI[index - 259].dimmed(),
        268 => DEFAULT_FOREGROUND.dimmed(),
        // Foreground, cursor, bright foreground, and anything out of range.
        _ => DEFAULT_FOREGROUND,
    }
}
