//! Serde helpers for the casts of the PHP package's `$casts` map that a field type does not cover
//! on its own. A typed struct casts as it deserializes: `i64`, `f64`, `bool`, `String`, `Vec<T>` and
//! enums with serde's own derive cover `int`, `float`, `bool`, `string`, `array` and backed enums.
//!
//! Use these with `#[serde(with = "larameili::casts::datetime")]`.

/// The `datetime` cast: a [`Timestamp`](laravel::time::Timestamp) from an RFC 3339 string or from
/// seconds since the epoch, and written back as an RFC 3339 string.
///
/// ```ignore
/// #[serde(with = "larameili::casts::datetime")]
/// pub published_at: Timestamp,
/// ```
pub mod datetime {
    use laravel::time::Timestamp;
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};
    use serde_json::Value;

    /// Write the timestamp as an RFC 3339 string.
    ///
    /// # Errors
    ///
    /// Fails when the serializer does.
    pub fn serialize<S: Serializer>(timestamp: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(timestamp)
    }

    /// Read a timestamp from a string or a number of seconds.
    ///
    /// # Errors
    ///
    /// Fails when the value is neither.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::String(text) => text.parse().map_err(D::Error::custom),
            Value::Number(number) => number
                .as_i64()
                .ok_or_else(|| D::Error::custom("a timestamp must be a whole number of seconds"))
                .and_then(|seconds| Timestamp::from_second(seconds).map_err(D::Error::custom)),
            other => Err(D::Error::custom(format!("{other} is not a date"))),
        }
    }

    /// The same cast for a field that may be absent.
    pub mod option {
        use laravel::time::Timestamp;
        use serde::{Deserialize, Deserializer, Serializer};
        use serde_json::Value;

        /// Write the timestamp as an RFC 3339 string, or `null`.
        ///
        /// # Errors
        ///
        /// Fails when the serializer does.
        pub fn serialize<S: Serializer>(timestamp: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
            match timestamp {
                Some(timestamp) => serializer.collect_str(timestamp),
                None => serializer.serialize_none(),
            }
        }

        /// Read a timestamp from a string or a number of seconds, or `None` from `null`.
        ///
        /// # Errors
        ///
        /// Fails when the value is neither.
        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Timestamp>, D::Error> {
            let value = Value::deserialize(deserializer)?;

            if value.is_null() {
                return Ok(None);
            }

            super::deserialize(value).map(Some).map_err(serde::de::Error::custom)
        }
    }
}

/// The `array` cast: a list that Meilisearch holds as a JSON array, or as a JSON string of one.
pub mod array {
    use serde::de::{DeserializeOwned, Error};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    /// Write the list as a JSON array.
    ///
    /// # Errors
    ///
    /// Fails when the serializer does.
    pub fn serialize<T: Serialize, S: Serializer>(value: &T, serializer: S) -> Result<S::Ok, S::Error> {
        value.serialize(serializer)
    }

    /// Read the list from a JSON array, or from a string holding one.
    ///
    /// # Errors
    ///
    /// Fails when the value is not a list.
    pub fn deserialize<'de, T: DeserializeOwned, D: Deserializer<'de>>(deserializer: D) -> Result<T, D::Error> {
        let value = match Value::deserialize(deserializer)? {
            Value::String(text) => serde_json::from_str(&text).map_err(D::Error::custom)?,
            other => other,
        };

        serde_json::from_value(value).map_err(D::Error::custom)
    }
}
