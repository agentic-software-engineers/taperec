//! How a video paces itself: how long a chapter's title and each step's caption hold the video in focus, and
//! how still stretches are squeezed. A tape names it, an edit file may name it in the tape's place, and the
//! timeline keeps it for the render.

use std::borrow::Cow;
use std::time::Duration;

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::tape::{de_duration, ser_duration, without_defaults, DurationSchema};

/// The shortest focus hold: long enough to appear and settle.
pub const SHORTEST_HOLD: Duration = Duration::from_secs(1);

/// How long explanations hold the video, and how still stretches are squeezed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(transform = without_defaults)]
#[serde(default, deny_unknown_fields)]
pub struct Pace {
    /// How long a new chapter's title holds the video in focus before it moves to the bottom left, e.g. `2s`.
    #[serde(serialize_with = "ser_duration", deserialize_with = "de_duration")]
    #[schemars(with = "DurationSchema")]
    pub title: Duration,
    /// How long each step's caption, with the keys pressed right after it, holds the video in focus.
    #[serde(serialize_with = "ser_duration", deserialize_with = "de_duration")]
    #[schemars(with = "DurationSchema")]
    pub caption: Duration,
    /// How a stretch with no change on screen is squeezed, e.g. `{ after: 2s, length: 500ms }`, or `off`.
    pub still: Still,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            title: Duration::from_secs(2),
            caption: Duration::from_millis(1750),
            still: Still::default(),
        }
    }
}

impl Pace {
    /// Whether this is the pace a tape keeps when it names none.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The first rule this pace breaks, as the field it concerns and why.
    #[must_use]
    pub fn violation(&self) -> Option<(&'static str, &'static str)> {
        // Hold each explanation long enough to appear and settle
        if self.title < SHORTEST_HOLD {
            return Some(("title", "a title holds the video for 1s or more"));
        }
        // Hold each caption long enough to appear and settle
        if self.caption < SHORTEST_HOLD {
            return Some(("caption", "a caption holds the video for 1s or more"));
        }
        // Squeeze a still stretch into something shorter than the stillness that starts it
        match self.still {
            Still::Squeeze { length, .. } if length.is_zero() => {
                Some(("still", "a squeezed stretch lasts longer than zero"))
            }
            Still::Squeeze { after, length } if after <= length => Some((
                "still",
                "`after` is longer than the `length` a stretch is squeezed into",
            )),
            _ => None,
        }
    }
}

/// How a still stretch is squeezed: once the screen shows no change for `after`, the rest plays in `length`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Still {
    /// Still stretches play at real speed.
    Off,
    /// Still stretches longer than `after` play in `length`.
    Squeeze {
        /// How long the screen stays unchanged before the stretch counts as still.
        after: Duration,
        /// How long a still stretch lasts in the video.
        length: Duration,
    },
}

impl Default for Still {
    fn default() -> Self {
        Self::Squeeze {
            after: Duration::from_secs(2),
            length: Duration::from_millis(500),
        }
    }
}

/// The map form of [`Still`].
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Squeeze")]
struct SqueezeDoc {
    /// How long the screen stays unchanged before the stretch counts as still, e.g. `2s`.
    #[serde(serialize_with = "ser_duration", deserialize_with = "de_duration")]
    #[schemars(with = "DurationSchema")]
    after: Duration,
    /// How long a still stretch lasts in the video, e.g. `500ms`.
    #[serde(serialize_with = "ser_duration", deserialize_with = "de_duration")]
    #[schemars(with = "DurationSchema")]
    length: Duration,
}

impl<'de> Deserialize<'de> for Still {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Still;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("`off` or `{ after, length }`")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                // Take the one word a still squeeze knows
                if value == "off" {
                    Ok(Still::Off)
                } else {
                    Err(E::custom(format!(
                        "expected `off` or `{{ after, length }}`, found `{value}`"
                    )))
                }
            }

            // YAML 1.1 reads a bare `off` as false
            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                // Take false as `off`
                if value {
                    Err(E::custom("expected `off` or `{ after, length }`"))
                } else {
                    Ok(Still::Off)
                }
            }

            // The map goes straight into `SqueezeDoc`, keeping its own checks and messages.
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                SqueezeDoc::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(
                    |doc| Still::Squeeze {
                        after: doc.after,
                        length: doc.length,
                    },
                )
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

impl Serialize for Still {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Write the word or the map
        match *self {
            Self::Off => serializer.serialize_str("off"),
            Self::Squeeze { after, length } => SqueezeDoc { after, length }.serialize(serializer),
        }
    }
}

impl JsonSchema for Still {
    fn schema_name() -> Cow<'static, str> {
        "Still".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let squeeze = generator.subschema_for::<SqueezeDoc>();
        json_schema!({
            "description": "How a still stretch is squeezed, or `off` to play it at real speed.",
            "oneOf": [{ "const": "off" }, squeeze]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pace written in YAML.
    fn pace(yaml: &str) -> Result<Pace, serde_saphyr::Error> {
        serde_saphyr::from_str(yaml)
    }

    // An empty pace is the default pace.
    #[test]
    fn an_empty_pace_is_the_default() {
        let read = pace("{}").unwrap();

        assert_eq!(read, Pace::default());
    }

    // A pace fills what it leaves out with the defaults.
    #[test]
    fn a_pace_fills_what_it_leaves_out() {
        let quick = pace("title: 1500ms").unwrap();

        assert_eq!(quick.title, Duration::from_millis(1500));
        assert_eq!(quick.caption, Pace::default().caption);
    }

    // A still squeeze reads the word `off`, bare or quoted.
    #[test]
    fn a_still_squeeze_reads_off() {
        // Read each spelling of the word
        for yaml in ["still: off", "still: \"off\""] {
            let still = pace(yaml).unwrap().still;

            assert_eq!(still, Still::Off, "{yaml}");
        }
    }

    // A still squeeze reads a map of two durations.
    #[test]
    fn a_still_squeeze_reads_a_map() {
        let still = pace("still: { after: 3s, length: 1s }").unwrap().still;

        assert_eq!(
            still,
            Still::Squeeze {
                after: Duration::from_secs(3),
                length: Duration::from_secs(1),
            }
        );
    }

    // A still squeeze refuses every form beyond `off` and the map of two durations.
    #[test]
    fn a_still_squeeze_refuses_other_forms() {
        // Refuse other words and maps with other keys
        for yaml in [
            "still: on",
            "still: { after: 3s }",
            "still: { after: 3s, length: 1s, speed: 2 }",
        ] {
            let read = pace(yaml);

            assert!(read.is_err(), "{yaml}");
        }
    }

    // A pace writes back the way it reads.
    #[test]
    fn a_pace_round_trips_through_yaml() {
        // Write and read each kind of still squeeze
        for still in [Still::Off, Still::default()] {
            let written = Pace {
                still,
                ..Pace::default()
            };

            let yaml = serde_saphyr::to_string(&written).unwrap();

            assert_eq!(pace(&yaml).unwrap(), written, "{yaml}");
        }
    }

    // The default pace keeps every rule.
    #[test]
    fn the_default_pace_keeps_every_rule() {
        let violation = Pace::default().violation();

        assert_eq!(violation, None);
    }

    // Each hold lasts long enough to appear and settle, and a squeeze shortens what it squeezes.
    #[test]
    fn a_pace_names_the_rule_it_breaks() {
        let cases = [
            ("title: 500ms", Some("title")),
            ("caption: 900ms", Some("caption")),
            ("still: { after: 2s, length: 0s }", Some("still")),
            ("still: { after: 1s, length: 1s }", Some("still")),
            ("still: off", None),
        ];

        // Name the field each pace breaks
        for (yaml, expected) in cases {
            let field = pace(yaml).unwrap().violation().map(|(field, _)| field);

            assert_eq!(field, expected, "{yaml}");
        }
    }
}
