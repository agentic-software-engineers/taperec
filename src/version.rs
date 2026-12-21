//! The format version that tapes, edit files and timelines state, so a format change can tell files apart.
//!
//! Each file names the version it is written for at its top, e.g. `version: 1`. A later format adds its
//! number here and a single-step upgrade from the version before it, and a file from a newer taperec is
//! refused rather than misread.

use std::borrow::Cow;
use std::fmt;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The format version a file is written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version(u64);

impl Version {
    /// The version this taperec reads and writes.
    pub const CURRENT: Self = Self(1);
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let number = u64::deserialize(deserializer)?;
        // Accept the version this taperec reads
        if number == Version::CURRENT.0 {
            Ok(Version::CURRENT)
        } else {
            // Refuse any other version instead of misreading it
            Err(serde::de::Error::custom(format!(
                "this taperec reads version {}, and the file is written for version {number}",
                Version::CURRENT
            )))
        }
    }
}

impl JsonSchema for Version {
    fn schema_name() -> Cow<'static, str> {
        "Version".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The format version the file is written for; taperec reads version 1.",
            "const": Version::CURRENT.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The current version reads from its plain number.
    #[test]
    fn reads_the_current_version() {
        let read = serde_saphyr::from_str::<Version>("1").unwrap();

        assert_eq!(read, Version::CURRENT);
    }

    // Another version is refused with a message that names both versions.
    #[test]
    fn refuses_other_versions_naming_both() {
        let read = serde_saphyr::from_str::<Version>("2");

        let error = read.unwrap_err().to_string();
        assert!(error.contains("reads version 1"), "{error}");
        assert!(error.contains("version 2"), "{error}");
    }

    // A version spelled as a word is refused.
    #[test]
    fn refuses_a_version_spelled_as_a_word() {
        let read = serde_saphyr::from_str::<Version>("one");

        assert!(read.is_err());
    }

    // The current version writes as a plain number.
    #[test]
    fn writes_a_plain_number() {
        let written = serde_saphyr::to_string(&Version::CURRENT).unwrap();

        assert_eq!(written.trim(), "1");
    }
}
