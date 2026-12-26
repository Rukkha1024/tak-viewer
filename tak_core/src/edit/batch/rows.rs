//! Read object entries before a JSON map could discard duplicate keys.
use serde::{Deserialize, Deserializer, de::{Error, MapAccess, SeqAccess, Visitor}};
use serde_json::{Map, Value};
use std::fmt;

pub(super) struct Rows(pub Vec<Value>);

impl<'de> Deserialize<'de> for Rows {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct List;
        impl<'de> Visitor<'de> for List {
            type Value = Rows;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("편집 목록 배열")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Rows, A::Error> {
                let mut rows = Vec::new();
                while let Some(Field(row)) = seq.next_element().map_err(|e|
                    A::Error::custom(format!("{}행 오류. {e}", rows.len() + 1)))? {
                    rows.push(row);
                }
                Ok(Rows(rows))
            }
        }
        d.deserialize_seq(List)
    }
}

// No edit field accepts null. Leave visit_unit unsupported, even for optional
// fields, so only an absent key can select a default in the typed operation.
struct Field(Value);

impl<'de> Deserialize<'de> for Field {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Field;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null이 아닌 편집 값")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Field, E> { Ok(Field(v.into())) }
            fn visit_u64<E>(self, v: u64) -> Result<Field, E> { Ok(Field(v.into())) }
            fn visit_i64<E>(self, v: i64) -> Result<Field, E> { Ok(Field(v.into())) }
            fn visit_f64<E>(self, v: f64) -> Result<Field, E> { Ok(Field(v.into())) }
            fn visit_str<E>(self, v: &str) -> Result<Field, E> { Ok(Field(v.into())) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Field, A::Error> {
                let mut items = Vec::new();
                while let Some(Field(item)) = seq.next_element()? { items.push(item); }
                Ok(Field(Value::Array(items)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Field, A::Error> {
                let mut fields = Map::new();
                while let Some(key) = input.next_key::<String>()? {
                    if fields.contains_key(&key) {
                        return Err(A::Error::custom(format!("항목을 두 번 썼어요. {key}")));
                    }
                    let Field(value) = input.next_value()?;
                    fields.insert(key, value);
                }
                Ok(Field(Value::Object(fields)))
            }
        }
        d.deserialize_any(Read)
    }
}
