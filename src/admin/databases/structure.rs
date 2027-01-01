//! Changes to what the tables of a database are like. Each request makes one, of the `change` that it says.

use super::{empty, is_set, kind_name, parse, refuse, text_of};
use crate::db::{
    Changes, Error, Kind,
    json::Json,
    schema::{Field, Reference},
    structure::IndexField,
};
use alloc::{format, string::String, vec::Vec};

/// Returns what has been done, for the log.
pub fn change(
    changes: &mut Changes,
    request: &Json,
    problem: &mut super::Problem,
) -> Result<String, Error> {
    let table = text_of(request, "table");
    let (field, name) = (text_of(request, "field"), text_of(request, "name"));
    let done = match text_of(request, "change") {
        "create-table" => {
            let fields = list(request, "fields").iter().map(read_field);
            changes.create_table(table, fields.collect::<Result<_, _>>()?)?;
            "created".into()
        }
        "rename-table" => {
            changes.rename_table(table, name)?;
            format!("it is \"{name}\" now")
        }
        "clear-table" => {
            changes.clear_table(table)?;
            "all its records removed".into()
        }
        "drop-table" => {
            changes.drop_table(table)?;
            "removed".into()
        }
        "add-field" => {
            let field = read_field(request)?;
            let value = match request.get("value") {
                Json::Text(text) => {
                    parse(field.kind, text).ok_or_else(|| Error::WrongType(field.name.clone()))?
                }
                _ => empty(&field),
            };
            let done = format!("field \"{}\" added", field.name);
            changes.add_field(table, field, value)?;
            done
        }
        "rename-field" => {
            changes.rename_field(table, field, name)?;
            format!("field \"{field}\" is \"{name}\" now")
        }
        "set-time" => {
            let is_time = is_set(request, "time");
            changes.set_time(table, field, is_time)?;
            let what = if is_time { "dates" } else { "numbers" };
            format!("field \"{field}\" has {what} now")
        }
        "drop-field" => {
            changes.drop_field(table, field)?;
            format!("field \"{field}\" removed")
        }
        "set-reference" => {
            let target = text_of(request, "refers");
            let reference = (!target.is_empty()).then(|| Reference {
                table: target.into(),
                is_cascade: is_set(request, "cascade"),
            });
            let result = changes.set_reference(table, field, reference);
            if let Err(Error::NoReference(_)) = result {
                let error = format!("some values of \"{field}\" are not in \"{target}\"");
                return Err(refuse(problem, error));
            }
            result?;
            match target {
                "" => format!("field \"{field}\" refers to nothing now"),
                _ => format!("field \"{field}\" refers to \"{target}\" now"),
            }
        }
        "add-index" => {
            let field = |field: &Json| IndexField {
                name: text_of(field, "name").into(),
                is_descending: is_set(field, "descending"),
                is_text: is_set(field, "simplified"),
            };
            let fields: Vec<_> = list(request, "fields").iter().map(field).collect();
            let result = changes.add_index(table, name, is_set(request, "unique"), &fields);
            if let Err(Error::Duplicate(fields)) = result {
                let error = format!("some records have the same {fields}");
                return Err(refuse(problem, error));
            }
            result?;
            format!("index \"{name}\" added")
        }
        "rename-index" => {
            let index = text_of(request, "index");
            changes.rename_index(table, index, name)?;
            format!("index \"{index}\" is \"{name}\" now")
        }
        "drop-index" => {
            let index = text_of(request, "index");
            changes.drop_index(table, index)?;
            format!("index \"{index}\" removed")
        }
        _ => return Err(refuse(problem, "the kernel does not know how to do it")),
    };
    Ok(done)
}

fn list<'a>(request: &'a Json, name: &str) -> &'a [Json] {
    match request.get(name) {
        Json::List(list) => list,
        _ => &[],
    }
}

/// A new field, as the page tells it.
fn read_field(request: &Json) -> Result<Field, Error> {
    use Kind::*;
    let name = text_of(request, "name");
    let kind = text_of(request, "kind");
    let kinds = [Int, Unsigned, Float, Text, Bytes, Bool];
    let found = kinds.into_iter().find(|other| kind_name(*other) == kind);
    let error = || Error::Definition(format!("wrong type for the field \"{name}\""));
    let mut field = Field::new(name, found.ok_or_else(error)?);
    field.is_time = is_set(request, "time");
    field.is_serial = is_set(request, "serial");
    field.is_nullable = is_set(request, "nullable");
    Ok(field)
}
