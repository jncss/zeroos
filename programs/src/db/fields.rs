//! The structs that are the records of a table, and the types that their fields can have.

use super::{Error, Kind, Value};
use crate::time::Time;
pub use alloc::vec::Vec; // for `record!`
use alloc::{string::String, vec};

/// Makes a struct whose values can be saved in a table:
///
/// ```ignore
/// record! {
///     #[derive(Clone, Debug)]
///     pub struct Client in "clients" {
///         pub id: i64 => key serial,
///         pub name: String => index(text),
///         pub city: Option<String> => index,
///         pub email: String => unique,
///         pub since: Time,
///     }
/// }
/// ```
///
/// The fields can be whole numbers, `f32`, `f64`, `bool`, `String`, `Vec<u8>` and `Time`. With `Option`, they can
/// also have nothing. Each one can have some marks, with spaces between them:
///
/// - `key`: part of the key, which each record has a different one of. There must be one at least.
/// - `serial`: if it is 0 when it is inserted, it gets the next number.
/// - `index`: the records can be looked for by this field, or sorted by it.
/// - `unique`: the same, and there cannot be two with the same value.
/// - `references("table")`: it is the key of a record of that table, which cannot be removed while there is
///   this one. With `references("table", cascade)`, this one is removed with it. It also needs `index`.
/// - `was("name")`: the name that it had before. What it has is kept.
///
/// `key`, `index` and `unique` can have more in parentheses: `descending`; `text`, which ignores capital letters
/// and accents, except in `key`; and a number, to put the fields of a key in another order than that of the
/// struct. An index of several fields has a name, the same in all of them: `index("city_name")`.
#[macro_export]
macro_rules! record {
    (@option descending) => { $crate::db::fields::Choice::Descending };
    (@option text) => { $crate::db::fields::Choice::Text };
    (@option $position:literal) => { $crate::db::fields::Choice::Position($position) };

    (@mark key $(($($option:tt),+))?) => {
        $crate::db::fields::Mark::Key(&[$($($crate::record!(@option $option)),+)?])
    };
    (@mark serial) => { $crate::db::fields::Mark::Serial };
    (@mark index ($name:literal $(, $option:tt)*)) => {
        $crate::db::fields::Mark::Index($name, &[$($crate::record!(@option $option)),*])
    };
    (@mark index $(($($option:tt),+))?) => {
        $crate::db::fields::Mark::Index("", &[$($($crate::record!(@option $option)),+)?])
    };
    (@mark unique ($name:literal $(, $option:tt)*)) => {
        $crate::db::fields::Mark::Unique($name, &[$($crate::record!(@option $option)),*])
    };
    (@mark unique $(($($option:tt),+))?) => {
        $crate::db::fields::Mark::Unique("", &[$($($crate::record!(@option $option)),+)?])
    };
    (@mark references($table:literal)) => { $crate::db::fields::Mark::References($table, false) };
    (@mark references($table:literal, cascade)) => {
        $crate::db::fields::Mark::References($table, true)
    };
    (@mark was($name:literal)) => { $crate::db::fields::Mark::Was($name) };

    (
        $(#[$meta:meta])*
        $visibility:vis struct $name:ident in $table:literal {
            $(
                $(#[$field_meta:meta])*
                $field_visibility:vis $field:ident: $type:ty
                    $(=> $($mark:ident $(($($argument:tt)*))?)+)?
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $visibility struct $name {
            $($(#[$field_meta])* $field_visibility $field: $type),*
        }

        impl $crate::db::Record for $name {
            const TABLE: &'static str = $table;
            const COLUMNS: &'static [$crate::db::fields::Column] = &[$(
                $crate::db::fields::Column {
                    name: stringify!($field),
                    kind: <$type as $crate::db::FieldType>::KIND,
                    is_nullable: <$type as $crate::db::FieldType>::IS_NULLABLE,
                    is_time: <$type as $crate::db::FieldType>::IS_TIME,
                    marks: &[$($($crate::record!(@mark $mark $(($($argument)*))?)),+)?],
                }
            ),*];

            fn to_values(&self) -> $crate::db::fields::Vec<$crate::db::Value> {
                [$($crate::db::FieldType::to_value(&self.$field)),*].into()
            }

            fn from_values(
                values: $crate::db::fields::Vec<$crate::db::Value>,
            ) -> Result<Self, $crate::db::Error> {
                let mut values = values.into_iter();
                Ok(Self {
                    $($field: $crate::db::fields::take(values.next(), stringify!($field))?),*
                })
            }
        }
    };
}

/// What the records of a table are. `record!` makes them.
pub trait Record: Sized {
    const TABLE: &'static str;
    const COLUMNS: &'static [Column];

    fn to_values(&self) -> Vec<Value>;
    fn from_values(values: Vec<Value>) -> Result<Self, Error>;
}

pub struct Column {
    pub name: &'static str,
    pub kind: Kind,
    pub is_nullable: bool,
    pub is_time: bool,
    pub marks: &'static [Mark],
}

/// Those of the indexes have their name, which is that of the field if it is empty.
pub enum Mark {
    Key(&'static [Choice]),
    Serial,
    Index(&'static str, &'static [Choice]),
    Unique(&'static str, &'static [Choice]),
    /// The other table, and whether it is in cascade.
    References(&'static str, bool),
    Was(&'static str),
}

pub enum Choice {
    Descending,
    Text,
    Position(u32),
}

impl Column {
    /// Without what Rust needs in front of some names.
    pub fn name(&self) -> &'static str {
        self.name.trim_start_matches("r#")
    }
}

/// Type that a field of a record can have. To use one of yours, tell how it is saved.
pub trait FieldType: Sized {
    const KIND: Kind;
    const IS_NULLABLE: bool = false;
    /// The value is a number, in microseconds since 1970.
    const IS_TIME: bool = false;

    fn to_value(&self) -> Value;
    /// `None` if it cannot be that one.
    fn from_value(value: Value) -> Option<Self>;
}

pub fn take<T: FieldType>(value: Option<Value>, name: &str) -> Result<T, Error> {
    let value = value.and_then(T::from_value);
    value.ok_or_else(|| Error::WrongType(name.into()))
}

/// Values of the first fields of a key: only one, or several in parentheses.
pub trait Values {
    fn values(self) -> Vec<Value>;
}

/// Types that are a value by themselves.
macro_rules! values {
    ($($type:ty),*) => {
        $(
            impl Values for $type {
                fn values(self) -> Vec<Value> {
                    vec![self.into()]
                }
            }
        )*
    };
}

/// Numbers that are saved as larger ones.
macro_rules! numbers {
    ($kind:ident($large:ty): $($type:ty),*) => {
        $(
            impl From<$type> for Value {
                fn from(value: $type) -> Self {
                    Self::$kind(value as $large)
                }
            }

            impl FieldType for $type {
                const KIND: Kind = Kind::$kind;

                fn to_value(&self) -> Value {
                    (*self).into()
                }

                fn from_value(value: Value) -> Option<Self> {
                    match value {
                        Value::$kind(value) => value.try_into().ok(),
                        _ => None,
                    }
                }
            }
        )*
        values!($($type),*);
    };
}

numbers!(Int(i64): i8, i16, i32, i64, isize);
numbers!(Unsigned(u64): u8, u16, u32, u64, usize);

macro_rules! same {
    ($($kind:ident($type:ty)),*) => {
        $(
            impl From<$type> for Value {
                fn from(value: $type) -> Self {
                    Self::$kind(value)
                }
            }

            impl FieldType for $type {
                const KIND: Kind = Kind::$kind;

                fn to_value(&self) -> Value {
                    self.clone().into()
                }

                fn from_value(value: Value) -> Option<Self> {
                    match value {
                        Value::$kind(value) => Some(value),
                        _ => None,
                    }
                }
            }
        )*
        values!($($type),*);
    };
}

same!(Float(f64), Text(String), Bytes(Vec<u8>), Bool(bool));

impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Self::Float(value.into())
    }
}

impl FieldType for f32 {
    const KIND: Kind = Kind::Float;

    fn to_value(&self) -> Value {
        (*self).into()
    }

    fn from_value(value: Value) -> Option<Self> {
        f64::from_value(value).map(|value| value as f32)
    }
}

impl From<Time> for Value {
    fn from(time: Time) -> Self {
        let microseconds = time.unix_ms.saturating_mul(1000);
        Self::Int(microseconds.try_into().unwrap_or(i64::MAX))
    }
}

impl FieldType for Time {
    const KIND: Kind = Kind::Int;
    const IS_TIME: bool = true;

    fn to_value(&self) -> Value {
        (*self).into()
    }

    /// Milliseconds are enough here. Those from before 1970 are `None`.
    fn from_value(value: Value) -> Option<Self> {
        let microseconds =
            u64::from_value(Value::Unsigned(i64::from_value(value)?.try_into().ok()?))?;
        let unix_ms = microseconds / 1000;
        Some(Self { unix_ms })
    }
}

impl<T: FieldType> FieldType for Option<T> {
    const KIND: Kind = T::KIND;
    const IS_NULLABLE: bool = true;
    const IS_TIME: bool = T::IS_TIME;

    fn to_value(&self) -> Value {
        self.as_ref().map_or(Value::Null, T::to_value)
    }

    fn from_value(value: Value) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            value => T::from_value(value).map(Some),
        }
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}

impl From<&String> for Value {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

impl From<&[u8]> for Value {
    fn from(bytes: &[u8]) -> Self {
        Self::Bytes(bytes.into())
    }
}

impl<V: Into<Value>> From<Option<V>> for Value {
    fn from(value: Option<V>) -> Self {
        value.map_or(Self::Null, V::into)
    }
}

values!(f32, Time, &str, &String, &[u8]);

impl<V: Into<Value>> Values for Option<V> {
    fn values(self) -> Vec<Value> {
        vec![self.into()]
    }
}

macro_rules! tuples {
    ($($($name:ident)+;)*) => {
        $(
            impl<$($name: Into<Value>),+> Values for ($($name,)+) {
                #[allow(non_snake_case)]
                fn values(self) -> Vec<Value> {
                    let ($($name,)+) = self;
                    vec![$($name.into()),+]
                }
            }
        )*
    };
}

tuples! {
    A;
    A B;
    A B C;
    A B C D;
}
