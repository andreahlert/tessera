//! Strongly typed identifiers.
//!
//! A bare `Uuid` for both nodes and workloads invites mixing them up at call
//! sites. These newtypes make a `NodeId` and a `WorkloadId` distinct types, so
//! passing one where the other is expected fails to compile.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! typed_id {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a fresh, random identifier.
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Wrap an existing UUID, e.g. when loading from the store.
            pub fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            /// The underlying UUID.
            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}-{}", $prefix, self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                let trimmed = s.strip_prefix(concat!($prefix, "-")).unwrap_or(s);
                Ok(Self(Uuid::parse_str(trimmed)?))
            }
        }
    };
}

typed_id!(
    /// Identifies a single node in the fleet.
    NodeId,
    "node"
);

typed_id!(
    /// Identifies a single workload.
    WorkloadId,
    "wl"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        assert_ne!(NodeId::new(), NodeId::new());
        assert_ne!(WorkloadId::new(), WorkloadId::new());
    }

    #[test]
    fn display_carries_a_prefix() {
        let id = NodeId::new();
        assert!(id.to_string().starts_with("node-"));
    }

    #[test]
    fn parse_round_trips_with_and_without_prefix() {
        let id = WorkloadId::new();
        let with_prefix: WorkloadId = id.to_string().parse().unwrap();
        let without_prefix: WorkloadId = id.as_uuid().to_string().parse().unwrap();
        assert_eq!(id, with_prefix);
        assert_eq!(id, without_prefix);
    }
}
