//! Closed lists of what the core can say, each with a word for it.
//!
//! The core has no sentence for the user: it gives one of these, and the
//! interface has the sentence in the language of the user, under a key that
//! ends in the word (`docs/SPEC.md`, "Sprache der Oberfläche"). The list of
//! all of them comes from the same lines as the enum, so that a test of the
//! interface sees every one, a new one too.

/// Makes an enum of plain codes with `ALL` and `word()`.
macro_rules! closed_codes {
    (
        $(#[$about:meta])*
        pub enum $name:ident {
            $( $(#[$one:meta])* $code:ident = $word:literal, )+
        }
    ) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$one])* $code, )+
        }

        impl $name {
            /// Every code there is.
            pub const ALL: &'static [Self] = &[$( Self::$code, )+];

            /// The word of the code: the last part of the key of its text.
            pub fn word(self) -> &'static str {
                match self {
                    $( Self::$code => $word, )+
                }
            }
        }
    };
}

pub(crate) use closed_codes;
