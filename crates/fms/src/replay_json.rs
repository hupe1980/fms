//! JSON decoding shared by the evidence and feeder replay formats.
use serde::de::{self, DeserializeOwned, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Number, Value, value::RawValue};
use std::fmt;

/// Decode an internally tagged replay event using FMS's integer and binary64 number types.
/// Inspect actual JSON tokens before Serde buffers the event to select its variant.
/// This keeps a dependency's `serde_json/arbitrary_precision` feature out of the wire contract.
pub fn event<'de, D: Deserializer<'de>, T: DeserializeOwned>(de: D) -> Result<T, D::Error> {
    let raw = Box::<RawValue>::deserialize(de)?;
    let value = native(raw.get(), 0).map_err(de::Error::custom)?;
    serde_json::from_value(value).map_err(de::Error::custom)
}

fn native(token: &str, depth: usize) -> serde_json::Result<Value> {
    use serde::de::Error;
    if depth >= 128 {
        return Err(serde_json::Error::custom("replay event nesting limit exceeded"));
    }
    match token.as_bytes().first() {
        Some(b'{') => serde_json::Deserializer::from_str(token).deserialize_map(Object { depth }),
        Some(b'[') => {
            let items: Vec<&RawValue> = serde_json::from_str(token)?;
            items.into_iter().map(|item| native(item.get(), depth + 1)).collect::<Result<_, _>>().map(Value::Array)
        }
        Some(b'-' | b'0'..=b'9') => native_number(token).map(Value::Number),
        _ => serde_json::from_str(token),
    }
}

// Try the integer representation first so message IDs never pass through a float.
// Decimal and exponent spellings, including signed zero, must round as an FMS f64.
fn native_number(token: &str) -> serde_json::Result<Number> {
    if let Ok(id) = token.parse::<u64>() {
        return Ok(Number::from(id));
    }
    if token != "-0"
        && let Ok(integer) = token.parse::<i64>()
    {
        return Ok(Number::from(integer));
    }
    Number::from_f64(serde_json::from_str::<f64>(token)?).ok_or_else(|| de::Error::custom("nonfinite replay number"))
}

struct Object {
    depth: usize,
}

impl<'de> Visitor<'de> for Object {
    type Value = Value;

    fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt.write_str("a replay object with unique fields")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some((key, raw)) = input.next_entry::<String, &'de RawValue>()? {
            let serde_json::map::Entry::Vacant(slot) = fields.entry(key) else {
                return Err(de::Error::custom("duplicate replay field"));
            };
            slot.insert(native(raw.get(), self.depth + 1).map_err(de::Error::custom)?);
        }
        Ok(Value::Object(fields))
    }
}
