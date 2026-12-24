//! The jump hosts on the way to the host of a profile (`docs/SPEC.md`,
//! "Ketten von Jump Hosts"): an ordered list, the first one the one this
//! machine connects to itself.
//!
//! On the wire and in files the list stands under the name one jump host
//! always had (`jump`), in one form for each length ([`as_chain`]): `null`
//! or nothing for none, the hop itself for one, a list for more. So a
//! profile with at most one hop reads, and is sealed, as before; and a
//! Mimir that knows only one hop refuses a longer chain whole instead of
//! connecting past a part of it.

use serde::{Deserialize, Serialize};

use super::{SshAuth, SshField, SshProfile, WayHop, SSH_PORT};
use crate::SecretSlot;

/// The most jump hosts one profile may have.
pub const MAX_JUMPS: usize = 5;
/// The highest number a place for the secret of a jump host has. More than
/// two whole chains need, so that a hop that is new in a form never takes
/// the place of one that has just gone.
pub const MAX_JUMP_SLOT: u8 = 16;
/// The place of the secret of a jump host that names none: that of the one
/// jump host of a profile from before the chains.
const FIRST_JUMP_SLOT: u8 = 1;

fn first_jump_slot() -> u8 {
    FIRST_JUMP_SLOT
}

fn is_first_jump_slot(slot: &u8) -> bool {
    *slot == FIRST_JUMP_SLOT
}

/// A host a connection goes through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshJump {
    pub host: String,
    pub port: u16,
    /// Empty: the same user as on the target.
    pub user: String,
    pub auth: SshAuth,
    pub key_path: String,
    /// Which place of the vault holds the secret of this hop
    /// ([`SecretSlot::of_jump`]). It goes with the hop wherever it stands in
    /// the chain: a secret is bound to its hop and not to a position, so
    /// that moving a hop never hands its password to another one. Left out
    /// of the message for the first place, so that a profile from before the
    /// chains reads as before.
    #[serde(
        default = "first_jump_slot",
        skip_serializing_if = "is_first_jump_slot"
    )]
    pub slot: u8,
}

impl Default for SshJump {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: SSH_PORT,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
            slot: FIRST_JUMP_SLOT,
        }
    }
}

impl SshJump {
    /// Who logs in where at this hop, on the way to a target with this
    /// user: a hop without a user of its own is reached as that one.
    pub fn way_hop(&self, target_user: &str) -> WayHop {
        WayHop {
            user: if self.user.is_empty() {
                target_user.to_owned()
            } else {
                self.user.clone()
            },
            host: self.host.clone(),
            port: self.port,
        }
    }
}

impl SshProfile {
    /// The jump hosts of the profile in the order of the way, each with the
    /// user it is reached as.
    pub fn way_hops(&self) -> Vec<WayHop> {
        self.jumps
            .iter()
            .map(|jump| jump.way_hop(&self.user))
            .collect()
    }

    /// The host of the profile itself, as the end of the way.
    pub fn way_end(&self) -> WayHop {
        WayHop {
            user: self.user.clone(),
            host: self.host.clone(),
            port: self.port,
        }
    }
}

/// One jump host of a chain as a message names it: its place, counted from
/// 1 at this machine, and its host as the profile says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HopAt {
    pub number: u8,
    pub host: String,
}

/// A field of a jump host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HopPart {
    Host,
    Port,
    User,
    KeyPath,
}

impl SshField {
    /// The field of the hop with this number, counted from 1. The first one
    /// has the names it had when it was the only one.
    pub fn of_hop(number: usize, part: HopPart) -> Self {
        match (number, part) {
            (0 | 1, HopPart::Host) => SshField::JumpHost,
            (0 | 1, HopPart::Port) => SshField::JumpPort,
            (0 | 1, HopPart::User) => SshField::JumpUser,
            (0 | 1, HopPart::KeyPath) => SshField::JumpKeyPath,
            (number, part) => SshField::Hop {
                number: u8::try_from(number).unwrap_or(u8::MAX),
                part,
            },
        }
    }

    /// Which hop, counted from 1, and which of its fields this is; `None`
    /// for a field of the profile itself.
    pub fn hop(self) -> Option<(usize, HopPart)> {
        match self {
            SshField::JumpHost => Some((1, HopPart::Host)),
            SshField::JumpPort => Some((1, HopPart::Port)),
            SshField::JumpUser => Some((1, HopPart::User)),
            SshField::JumpKeyPath => Some((1, HopPart::KeyPath)),
            SshField::Hop { number, part } => Some((usize::from(number), part)),
            _ => None,
        }
    }
}

impl SecretSlot {
    /// The place of the secret of a jump host by its number
    /// ([`SshJump::slot`]). The first one has the name it had when it was
    /// the only one.
    pub fn of_jump(slot: u8) -> Self {
        match slot {
            FIRST_JUMP_SLOT => SecretSlot::Jump,
            other => SecretSlot::Hop(other),
        }
    }

    /// The number of the place, for that of a jump host.
    pub fn jump(self) -> Option<u8> {
        match self {
            SecretSlot::Login => None,
            SecretSlot::Jump => Some(FIRST_JUMP_SLOT),
            SecretSlot::Hop(slot) => Some(slot),
        }
    }

    /// Every place a secret of a profile can have.
    pub fn all() -> impl Iterator<Item = SecretSlot> {
        std::iter::once(SecretSlot::Login)
            .chain((FIRST_JUMP_SLOT..=MAX_JUMP_SLOT).map(SecretSlot::of_jump))
    }
}

/// The one form of a chain in a message and in a file, for `#[serde(with)]`:
/// `null` for no hop, the hop itself for one, a list for two and more. A
/// list of fewer than two, or of far more than a chain can have, is refused:
/// what can be written in two ways could be sealed in one and read in the
/// other.
pub mod as_chain {
    use std::fmt;
    use std::marker::PhantomData;

    use serde::de::value::MapAccessDeserializer;
    use serde::de::{Error, MapAccess, SeqAccess, Visitor};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// The most hops that are read at all. A chain longer than
    /// [`super::MAX_JUMPS`] is refused with words by the check of a profile;
    /// this keeps a file from growing without an end.
    const MAX_READ: usize = 32;

    pub fn serialize<T: Serialize, S: Serializer>(
        hops: &[T],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match hops {
            [] => serializer.serialize_none(),
            [one] => one.serialize(serializer),
            more => more.serialize(serializer),
        }
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<T>, D::Error> {
        deserializer.deserialize_any(Chain(PhantomData))
    }

    struct Chain<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Chain<T> {
        type Value = Vec<T>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("nothing, one hop, or a list of two and more")
        }

        fn visit_none<E: Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_some<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_any(self)
        }

        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            T::deserialize(MapAccessDeserializer::new(map)).map(|hop| vec![hop])
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut hops: A) -> Result<Self::Value, A::Error> {
            let mut read = Vec::new();
            while let Some(hop) = hops.next_element()? {
                if read.len() == MAX_READ {
                    return Err(A::Error::invalid_length(MAX_READ + 1, &self));
                }
                read.push(hop);
            }
            if read.len() < 2 {
                return Err(A::Error::invalid_length(read.len(), &self));
            }
            Ok(read)
        }
    }
}
