//! The databases of the card, for whoever manages the board: any of them can be opened, whoever made it. The engine is
//! that of the programs (`programs/src/db`), so they can go on using a database while it is open here.
//!
//! Nothing is kept from one request to the next: each one opens the file, and takes it only while it needs it. All
//! of them have the path of the file as a parameter, and the rest as JSON in the content. What takes long is done
//! in parts: the answer has where to go on from.
//!
//! Numbers go as texts, as JavaScript cannot hold all of them, and those with decimals as their bits, in hexadecimal.
//! So do bytes, and the keys and positions of the records.

mod structure;

use super::{
    api::text,
    files,
    json::{self, Object},
};
use crate::{
    Error as SystemError, crypto,
    db::{
        Changes, Database, Error, Kind, Value, View,
        json::Json,
        manage::{Order, Search, Test, simplified},
        schema::{Field, Key, Schema},
    },
    fat, timer,
};
use alloc::{borrow::Cow, format, string::String, vec::Vec};
use core::fmt::Write;

/// How long a file is taken to look for records, or to count them, before answering with what there is.
const SEARCH_MS: u64 = 1_500;
const COUNT_MS: u64 = 300;
/// Records in an answer.
const MAX_ROWS: usize = 500;
/// Records that are removed at once, as those that refer to the others go with them: the programs that use the
/// database have to wait meanwhile.
const MAX_REMOVED: usize = 5_000;
/// Bytes of a value in a list, and in a whole record.
const MAX_CELL: usize = 200;
const MAX_SHOWN: usize = 96 << 10;

pub fn run(action: &str, path: &str, content: &[u8]) -> Result<String, String> {
    if action == "db-create" {
        let result = create(path);
        match &result {
            Ok(()) => note!("admin", "{path}: database created"),
            Err(error) => warning!("admin", "{error}"),
        }
        return result.map(|()| "{}".into());
    }
    let request = match content {
        [] => Json::Null,
        _ => str::from_utf8(content)
            .ok()
            .and_then(Json::parse)
            .ok_or("the request is not valid JSON")?,
    };
    let mut problem = None;
    let mut database = open(path)?;
    let result = match action {
        "db-tables" => database.read(tables),
        "db-table" => database.read(|view| table(view, &request)),
        "db-rows" => database.read(|view| rows(view, &request, &mut problem)),
        "db-count" => database.read(|view| count(view, &request, &mut problem)),
        "db-record" => database.read(|view| record(view, &request, &mut problem)),
        "db-save" => database.change(|changes| save(changes, &request, &mut problem)),
        "db-remove" => database.change(|changes| remove(changes, &request, &mut problem)),
        "db-change" => {
            database.change(|changes| structure::change(changes, &request, &mut problem))
        }
        _ => return Err("the kernel does not know how to do it".into()),
    };
    let result = result.map_err(|error| problem.unwrap_or_else(|| explain(error)));
    let table = text_of(&request, "table");
    match (action, &result) {
        ("db-save" | "db-remove" | "db-change", Err(error)) => warning!("admin", "{path}: {error}"),
        ("db-save", _) => note!("admin", "{path}: record of \"{table}\" saved"),
        ("db-remove", _) => note!("admin", "{path}: record of \"{table}\" removed"),
        ("db-change", Ok(what)) => {
            note!("admin", "{path}: table \"{table}\": {what}");
            return Ok("{}".into());
        }
        _ => {}
    }
    result
}

/// Makes a database without tables. What there is with that name is never touched, even if it is an empty file.
fn create(path: &str) -> Result<(), String> {
    files::check_target(path)?;
    let failed = |error: fat::Error| format!("{path}: {error}");
    match fat::info(path) {
        Ok(_) => return Err(failed(fat::Error::Exists)),
        Err(fat::Error::NotFound) => {}
        Err(error) => return Err(failed(error)),
    }
    Database::open(path).map(|_| ()).map_err(|error| {
        // If the card is full, the file may have been left empty.
        if fat::info(path).is_ok_and(|file| !file.is_directory && file.size == 0) {
            let _ = fat::remove(path);
        }
        format!("{path}: {}", explain(error))
    })
}

fn open(path: &str) -> Result<Database, String> {
    files::check(path)?;
    let failed = |error: fat::Error| format!("{path}: {error}");
    let file = fat::info(path).map_err(failed)?;
    if file.is_directory {
        return Err(failed(fat::Error::NotAFile));
    }
    // The engine would make a new one in an empty file.
    if file.size == 0 {
        return Err(explain(Error::NotADatabase));
    }
    Database::open(path).map_err(explain)
}

fn explain(error: Error) -> String {
    match error {
        Error::File(SystemError::Timeout) => "a program is using the database: try again".into(),
        // There is no struct here.
        Error::Definition(what) => what,
        error => text(error),
    }
}

/// To stop halfway with an error that is not of the engine.
type Problem = Option<String>;

fn refuse(problem: &mut Problem, error: impl Into<String>) -> Error {
    *problem = Some(error.into());
    Error::Cancelled
}

fn text_of<'a>(request: &'a Json, name: &str) -> &'a str {
    match request.get(name) {
        Json::Text(text) => text,
        _ => "",
    }
}

fn is_set(request: &Json, name: &str) -> bool {
    *request.get(name) == Json::Bool(true)
}

/// A key or a position, if there is one.
fn bytes_of(request: &Json, name: &str) -> Option<Vec<u8>> {
    from_hex(text_of(request, name)).filter(|bytes| !bytes.is_empty())
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Int => "int",
        Kind::Unsigned => "unsigned",
        Kind::Float => "float",
        Kind::Text => "text",
        Kind::Bytes => "bytes",
        Kind::Bool => "bool",
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| char::from(byte).to_digit(16);
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let pairs = pairs
        .iter()
        .map(|&[high, low]| Some((digit(high)? << 4 | digit(low)?) as u8));
    rest.is_empty().then(|| pairs.collect())?
}

/// A value as a text, with `max` bytes of it at most, and how many it has if they are more.
fn show(value: &Value, max: usize) -> Option<(Cow<'_, str>, Option<usize>)> {
    let whole = |text: String| (Cow::Owned(text), None);
    Some(match value {
        Value::Null => return None,
        Value::Int(number) => whole(format!("{number}")),
        Value::Unsigned(number) => whole(format!("{number}")),
        Value::Float(number) => whole(format!("{:016x}", number.to_bits())),
        Value::Bool(value) => whole(format!("{value}")),
        Value::Text(text) => {
            let end = text.floor_char_boundary(max);
            let size = Some(text.len()).filter(|&size| size > end);
            (Cow::Borrowed(&text[..end]), size)
        }
        Value::Bytes(bytes) => {
            let end = bytes.len().min(max / 2);
            let size = Some(bytes.len()).filter(|&size| size > end);
            (Cow::Owned(to_hex(&bytes[..end])), size)
        }
    })
}

/// The opposite of `show`, for a whole value.
fn parse(kind: Kind, text: &str) -> Option<Value> {
    Some(match kind {
        Kind::Int => Value::Int(text.parse().ok()?),
        Kind::Unsigned => Value::Unsigned(text.parse().ok()?),
        Kind::Float => Value::Float(f64::from_bits(u64::from_str_radix(text, 16).ok()?)),
        Kind::Bool => Value::Bool(text.parse().ok()?),
        Kind::Text => Value::Text(text.into()),
        Kind::Bytes => Value::Bytes(from_hex(text)?),
    })
}

/// To know whether a record has changed since somebody saw it.
fn version(record: &[u8]) -> String {
    to_hex(&crypto::sha256(&[record])[..16])
}

/// All of them, with how many records they have: of those that are large, at least.
fn tables(view: &View) -> Result<String, Error> {
    let end = timer::uptime_ms() + COUNT_MS;
    let all = Search {
        order: Order::Key,
        is_reversed: false,
        tests: Vec::new(),
    };
    let mut list = Vec::new();
    for schema in view.schemas()? {
        let name = &schema.definition.name;
        let (count, next) = count_until(view, name, &all, None, end)?;
        let table = Object::new()
            .text("name", name)
            .number("count", count)
            .number("exact", next.is_none());
        list.push(table.end());
    }
    Ok(json::list(list.into_iter()))
}

/// What a table is like.
fn table(view: &View, request: &Json) -> Result<String, Error> {
    let schema = view.schema(text_of(request, "table"))?;
    let indexes = schema.definition.indexes.iter().zip(&schema.indexes);
    let indexes = indexes.map(|(index, key)| {
        Object::new()
            .text("name", &index.name)
            .number("unique", index.is_unique)
            .raw("fields", &key_fields(key))
            .end()
    });
    let table = Object::new()
        .raw("fields", &json::list(schema.fields().map(describe)))
        .raw("key", &key_fields(&schema.primary))
        .raw("indexes", &json::list(indexes))
        .text("serial", &text(schema.definition.serial));
    Ok(table.end())
}

fn describe(field: &Field) -> String {
    let reference = field.reference.as_ref();
    Object::new()
        .text("name", &field.name)
        .text("kind", kind_name(field.kind))
        .number("time", field.is_time)
        .number("nullable", field.is_nullable)
        .number("serial", field.is_serial)
        .text("refers", reference.map_or("", |reference| &reference.table))
        .number("cascade", reference.is_some_and(|other| other.is_cascade))
        .end()
}

fn key_fields(key: &Key) -> String {
    json::list(key.fields.iter().map(|field| {
        Object::new()
            .text("name", &field.name)
            .number("descending", field.is_descending)
            .number("simplified", field.is_text)
            .end()
    }))
}

/// What to look for: `where` has the tests, each one with its `field`, `test` and `value`.
fn read_search(schema: &Schema, request: &Json, problem: &mut Problem) -> Result<Search, Error> {
    let mut tests = Vec::new();
    let list = match request.get("where") {
        Json::List(list) => &list[..],
        _ => &[],
    };
    for item in list {
        let name = text_of(item, "field");
        let found = schema.fields().position(|field| field.name == name);
        let Some((place, field)) = found.and_then(|at| Some((at, schema.fields().nth(at)?))) else {
            let error = format!("the table no longer has the field \"{name}\"");
            return Err(refuse(problem, error));
        };
        let value = text_of(item, "value");
        let compared =
            |results| parse(field.kind, value).map(|value| Test::Compared(value, results));
        let is_text = field.kind == Kind::Text;
        let test = match text_of(item, "test") {
            "null" => Some(Test::Null),
            "not-null" => Some(Test::NotNull),
            "contains" if is_text => Some(Test::Contains(simplified(value))),
            "starts" if is_text => Some(Test::StartsWith(simplified(value))),
            "different" => parse(field.kind, value).map(Test::Different),
            "equal" => compared(Test::EQUAL),
            "less" => compared(Test::LESS),
            "up-to" => compared(Test::UP_TO),
            "more" => compared(Test::MORE),
            "from" => compared(Test::FROM),
            _ => None,
        };
        let error = || Error::WrongType(name.into());
        tests.push((place, test.ok_or_else(error)?));
    }
    let order = match (request.get("index"), is_set(request, "any")) {
        (_, true) => Order::Any,
        (Json::Text(index), _) => Order::Index(index.clone()),
        _ => Order::Key,
    };
    Ok(Search {
        order,
        is_reversed: is_set(request, "reverse"),
        tests,
    })
}

/// Some records of a search, after a position. `next` is where the following ones start, if there can be any; `first`
/// and `last` are the positions of those that are here, to go on from them in any of the two directions.
fn rows(view: &View, request: &Json, problem: &mut Problem) -> Result<String, Error> {
    let table = text_of(request, "table");
    let schema = view.schema(table)?;
    let search = read_search(&schema, request, problem)?;
    let max = match request.get("count") {
        Json::Number(count) => usize::try_from(*count).unwrap_or(0).clamp(1, MAX_ROWS),
        _ => MAX_ROWS,
    };
    let end = timer::uptime_ms() + SEARCH_MS;
    let after = bytes_of(request, "after");
    let (mut rows, mut last, mut next) = (Vec::new(), None, None);
    let mut ends: Option<(String, String)> = None;
    view.search(table, &search, after.as_deref(), &mut |found| {
        if last.is_some() && (rows.len() == max || timer::uptime_ms() >= end) {
            next = last.take();
            return Ok(false);
        }
        let position = to_hex(found.position);
        last = Some(position.clone());
        let Some(row) = found.read()? else {
            return Ok(true);
        };
        ends = Some((
            ends.take().map_or(position.clone(), |(first, _)| first),
            position,
        ));
        let cells = json::list(row.iter().map(|value| match show(value, MAX_CELL) {
            None => "null".into(),
            Some((text, None)) => json::text(&text),
            Some((text, Some(_))) => json::text(&format!("{text}…")),
        }));
        let row = Object::new()
            .text("key", &to_hex(found.key))
            .raw("cells", &cells);
        rows.push(row.end());
        Ok(true)
    })?;
    let index = view.order_of(table, &search)?;
    let index = index.and_then(|at| schema.definition.indexes.get(at));
    let (first, last) = ends.unwrap_or_default();
    Ok(Object::new()
        .raw(
            "index",
            &index.map_or("null".into(), |index| json::text(&index.name)),
        )
        .raw("rows", &json::list(rows.into_iter()))
        .text("first", &first)
        .text("last", &last)
        .text("next", &next.unwrap_or_default())
        .end())
}

/// Counts the records of a search after a position, as far as there is time.
fn count(view: &View, request: &Json, problem: &mut Problem) -> Result<String, Error> {
    let table = text_of(request, "table");
    let search = read_search(&*view.schema(table)?, request, problem)?;
    let end = timer::uptime_ms() + SEARCH_MS;
    let after = bytes_of(request, "after");
    let (count, next) = count_until(view, table, &search, after.as_deref(), end)?;
    Ok(Object::new()
        .number("count", count)
        .text("next", &next.unwrap_or_default())
        .end())
}

/// Returns how many there are and, if the time has ended, where the rest start.
fn count_until(
    view: &View,
    table: &str,
    search: &Search,
    after: Option<&[u8]>,
    end: u64,
) -> Result<(usize, Option<String>), Error> {
    let (mut count, mut seen, mut next) = (0, 0, None);
    view.search(table, search, after, &mut |found| {
        count += usize::from(found.is_right()?);
        seen += 1;
        // Asking for the time takes longer than going to the next one.
        if seen % 64 == 0 && timer::uptime_ms() >= end {
            next = Some(to_hex(found.position));
            return Ok(false);
        }
        Ok(true)
    })?;
    Ok((count, next))
}

/// A whole record, and how many there are in each table that refer to it.
fn record(view: &View, request: &Json, problem: &mut Problem) -> Result<String, Error> {
    let table = text_of(request, "table");
    let (record, row) = find(view, request, problem)?;
    let values = json::list(row.iter().map(|value| match show(value, MAX_SHOWN) {
        None => "null".into(),
        Some((text, size)) => Object::new().text("text", &text).option("size", size).end(),
    }));
    let end = timer::uptime_ms() + COUNT_MS;
    let primary = view.schema(table)?.primary.places[0];
    let mut referring = Vec::new();
    for (schema, place, reference) in view.references_to(table)? {
        let search = Search {
            order: Order::Any,
            is_reversed: false,
            tests: [(place, Test::Compared(row[primary].clone(), Test::EQUAL))].into(),
        };
        let name = &schema.definition.name;
        let (count, next) = count_until(view, name, &search, None, end)?;
        let field = schema.fields().nth(place);
        let item = Object::new()
            .text("table", name)
            .text("field", field.map_or("", |field| &field.name))
            .number("cascade", reference.is_cascade)
            .number("count", count)
            .number("exact", next.is_none());
        referring.push(item.end());
    }
    Ok(Object::new()
        .text("version", &version(&record))
        .raw("values", &values)
        .raw("referring", &json::list(referring.into_iter()))
        .end())
}

/// The record with the `key` of the request. If it also has a `version`, it must be that one.
fn find(
    view: &View,
    request: &Json,
    problem: &mut Problem,
) -> Result<(Vec<u8>, Vec<Value>), Error> {
    let key = bytes_of(request, "key").unwrap_or_default();
    let found = view.record(text_of(request, "table"), &key)?;
    let (record, row) = found.ok_or(Error::NotFound)?;
    match request.get("version") {
        Json::Null => Ok((record, row)),
        Json::Text(seen) if *seen == version(&record) => Ok((record, row)),
        _ => {
            let error = "the record has changed since you opened it: open it again";
            Err(refuse(problem, error))
        }
    }
}

/// Saves the `values` of a record, which has the others as they were. With `new` it is another one, which starts
/// like that of the key if there is one.
fn save(changes: &mut Changes, request: &Json, problem: &mut Problem) -> Result<String, Error> {
    let table = text_of(request, "table");
    let schema = changes.view().schema(table)?;
    let is_new = is_set(request, "new");
    let key = bytes_of(request, "key");
    let mut row = match key {
        None if is_new => schema.fields().map(empty).collect(),
        _ => find(&changes.view(), request, problem)?.1,
    };
    if is_new && let Some(serial) = schema.serial {
        row[serial] = Value::Int(0);
    }
    let Json::Object(values) = request.get("values") else {
        return Err(refuse(problem, "there is nothing to save"));
    };
    for (name, value) in values {
        let Some(place) = schema.fields().position(|field| field.name == *name) else {
            let error = format!("the table no longer has the field \"{name}\"");
            return Err(refuse(problem, error));
        };
        let kind = schema.fields().nth(place).map(|field| field.kind);
        row[place] = match (value, kind) {
            (Json::Null, _) => Value::Null, // the engine checks whether it can be
            (Json::Text(text), Some(kind)) => {
                parse(kind, text).ok_or_else(|| Error::WrongType(name.clone()))?
            }
            _ => return Err(Error::WrongType(name.clone())),
        };
    }
    let key = changes.save_row(table, key.as_deref().filter(|_| !is_new), row)?;
    Ok(Object::new().text("key", &to_hex(&key)).end())
}

/// What a new record has where nothing has been written.
fn empty(field: &Field) -> Value {
    match (field.is_nullable, field.kind) {
        (true, _) => Value::Null,
        (_, Kind::Int) => Value::Int(0),
        (_, Kind::Unsigned) => Value::Unsigned(0),
        (_, Kind::Float) => Value::Float(0.0),
        (_, Kind::Text) => Value::Text(String::new()),
        (_, Kind::Bytes) => Value::Bytes(Vec::new()),
        (_, Kind::Bool) => Value::Bool(false),
    }
}

fn remove(changes: &mut Changes, request: &Json, problem: &mut Problem) -> Result<String, Error> {
    find(&changes.view(), request, problem)?;
    let key = bytes_of(request, "key").unwrap_or_default();
    let table = text_of(request, "table");
    let count = changes.view().count_cascade(table, &key)?;
    if count > MAX_REMOVED {
        let error = format!(
            "{} records would be removed with it, which are too many",
            count - 1
        );
        return Err(refuse(problem, error));
    }
    changes.remove_row(table, &key)?;
    Ok("{}".into())
}
