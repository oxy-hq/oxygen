//! What each DuckDB value becomes, one row per `Value` variant, read from a
//! real in-memory DuckDB so the table records which variant the driver hands
//! back for each SQL type, not only what we do with it.
//!
//! A DuckDB upgrade changes behaviour here without a compile error: a type
//! that used to come back as `Text` arrives as `Enum`, a new variant lands in
//! the fallback arm and is rendered with `Debug`. These tests make that a
//! failure with a name.

use duckdb::Connection;

use super::*;

/// The version of DuckDB this crate bundles. Bump it only after reading the
/// failures of this module and deciding each one.
const BUNDLED_DUCKDB_VERSION: &str = "v1.5.1";

/// The variant's name: `Debug` of a `Value` opens with it (`Date32(..)`,
/// `Interval { .. }`, `Null`), so a variant the driver adds shows up under its
/// own name, and fails the row-by-row comparison below until it has a row.
fn variant_name(v: &Value) -> String {
    let debug = format!("{v:?}");
    debug
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// The variants the converters name, and the ones that fall to the `Debug`
/// rendering. Together they are every variant of the bundled driver.
const NAMED_VARIANTS: &[&str] = &[
    "Null",
    "Boolean",
    "TinyInt",
    "SmallInt",
    "Int",
    "BigInt",
    "HugeInt",
    "UTinyInt",
    "USmallInt",
    "UInt",
    "UBigInt",
    "Float",
    "Double",
    "Decimal",
    "Timestamp",
    "Text",
    "Blob",
    "Date32",
    "Time64",
    "Enum",
];
const DEBUG_RENDERED_VARIANTS: &[&str] = &["Interval", "List", "Struct", "Array", "Map", "Union"];

fn text(s: &str) -> CellValue {
    CellValue::Text(s.to_string())
}

/// What a row is expected to convert to. `None` for a cell means the
/// converters render the value with `Debug`.
struct Row {
    sql: &'static str,
    variant: &'static str,
    cell: Option<CellValue>,
    typed: Option<TypedValue>,
}

const fn row(
    sql: &'static str,
    variant: &'static str,
    cell: Option<CellValue>,
    typed: Option<TypedValue>,
) -> Row {
    Row {
        sql,
        variant,
        cell,
        typed,
    }
}

fn rows() -> Vec<Row> {
    use CellValue::Number;
    vec![
        row(
            "NULL",
            "Null",
            Some(CellValue::Null),
            Some(TypedValue::Null),
        ),
        row(
            "true",
            "Boolean",
            Some(Number(1.0)),
            Some(TypedValue::Bool(true)),
        ),
        row(
            "false",
            "Boolean",
            Some(Number(0.0)),
            Some(TypedValue::Bool(false)),
        ),
        row(
            "(-128)::TINYINT",
            "TinyInt",
            Some(Number(-128.0)),
            Some(TypedValue::Int32(-128)),
        ),
        row(
            "(-300)::SMALLINT",
            "SmallInt",
            Some(Number(-300.0)),
            Some(TypedValue::Int32(-300)),
        ),
        row(
            "70000::INTEGER",
            "Int",
            Some(Number(70_000.0)),
            Some(TypedValue::Int32(70_000)),
        ),
        row(
            "5000000000::BIGINT",
            "BigInt",
            Some(Number(5e9)),
            Some(TypedValue::Int64(5_000_000_000)),
        ),
        row(
            "170141183460469231731687303715884105727::HUGEINT",
            "HugeInt",
            Some(Number(i128::MAX as f64)),
            Some(TypedValue::Decimal(i128::MAX.to_string())),
        ),
        row(
            "200::UTINYINT",
            "UTinyInt",
            Some(Number(200.0)),
            Some(TypedValue::Int32(200)),
        ),
        row(
            "60000::USMALLINT",
            "USmallInt",
            Some(Number(60_000.0)),
            Some(TypedValue::Int32(60_000)),
        ),
        row(
            "4000000000::UINTEGER",
            "UInt",
            Some(Number(4e9)),
            Some(TypedValue::Int64(4_000_000_000)),
        ),
        row(
            "7::UBIGINT",
            "UBigInt",
            Some(Number(7.0)),
            Some(TypedValue::Int64(7)),
        ),
        row(
            "18446744073709551615::UBIGINT",
            "UBigInt",
            Some(Number(u64::MAX as f64)),
            Some(TypedValue::Decimal(u64::MAX.to_string())),
        ),
        row(
            "1.5::FLOAT",
            "Float",
            Some(Number(1.5)),
            Some(TypedValue::Float64(1.5)),
        ),
        row(
            "2.25::DOUBLE",
            "Double",
            Some(Number(2.25)),
            Some(TypedValue::Float64(2.25)),
        ),
        row(
            "12.50::DECIMAL(10,2)",
            "Decimal",
            None,
            Some(TypedValue::Decimal("12.50".to_string())),
        ),
        row(
            "'héllo'::VARCHAR",
            "Text",
            Some(text("héllo")),
            Some(TypedValue::Text("héllo".to_string())),
        ),
        row(
            "'sad'::mood",
            "Enum",
            Some(text("sad")),
            Some(TypedValue::Text("sad".to_string())),
        ),
        row(
            "'\\xAA\\xBB'::BLOB",
            "Blob",
            Some(text("<blob 2 bytes>")),
            Some(TypedValue::Bytes(vec![0xAA, 0xBB])),
        ),
        row(
            "DATE '2026-06-23'",
            "Date32",
            Some(text("2026-06-23")),
            Some(TypedValue::Date(20_627)),
        ),
        row(
            "TIMESTAMP '2026-06-23 13:05:09.5'",
            "Timestamp",
            Some(text("2026-06-23 13:05:09.500000")),
            Some(TypedValue::Timestamp(1_782_219_909_500_000)),
        ),
        row(
            "TIMESTAMP_S '2026-06-23 13:05:09'",
            "Timestamp",
            Some(text("2026-06-23 13:05:09")),
            Some(TypedValue::Timestamp(1_782_219_909_000_000)),
        ),
        row(
            "TIMESTAMP_MS '2026-06-23 13:05:09.5'",
            "Timestamp",
            Some(text("2026-06-23 13:05:09.500")),
            Some(TypedValue::Timestamp(1_782_219_909_500_000)),
        ),
        row(
            "TIMESTAMP_NS '2026-06-23 13:05:09.123456789'",
            "Timestamp",
            Some(text("2026-06-23 13:05:09.123456789")),
            Some(TypedValue::Timestamp(1_782_219_909_123_456)),
        ),
        row(
            "TIMESTAMPTZ '2026-06-23 13:05:09+00'",
            "Timestamp",
            Some(text("2026-06-23 13:05:09")),
            Some(TypedValue::Timestamp(1_782_219_909_000_000)),
        ),
        row("TIME '13:05:09'", "Time64", Some(text("13:05:09")), None),
        row("INTERVAL 3 DAY", "Interval", None, None),
        row("[1, 2]", "List", None, None),
        row("{'a': 1}", "Struct", None, None),
        row("MAP {'k': 1}", "Map", None, None),
        row("[1, 2, 3]::INTEGER[3]", "Array", None, None),
        row("union_value(num := 1)", "Union", None, None),
    ]
}

fn connection() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TYPE mood AS ENUM ('happy', 'sad')")
        .unwrap();
    conn
}

fn fetch(conn: &Connection, sql: &str) -> Value {
    conn.query_row(&format!("SELECT {sql}"), [], |r| r.get::<_, Value>(0))
        .unwrap_or_else(|e| panic!("SELECT {sql}: {e}"))
}

#[test]
fn every_value_variant_converts_as_recorded() {
    let conn = connection();
    let mut seen = std::collections::BTreeSet::new();
    for row in rows() {
        let value = fetch(&conn, row.sql);
        let sql = row.sql;
        assert_eq!(variant_name(&value), row.variant, "variant of {sql}");
        seen.insert(row.variant);
        let debug = format!("{value:?}");
        let want_cell = row.cell.unwrap_or_else(|| CellValue::Text(debug.clone()));
        let want_typed = row.typed.unwrap_or_else(|| TypedValue::Text(debug.clone()));
        let want_opt = match row.variant {
            "Null" | "Blob" => None,
            _ => Some(want_cell.clone()),
        };
        assert_eq!(duckdb_to_cell(value.clone()), want_cell, "cell of {sql}");
        assert_eq!(
            duckdb_to_cell_opt(value.clone()),
            want_opt,
            "opt cell of {sql}"
        );
        assert_eq!(
            duckdb_value_to_typed(value, &TypedDataType::Unknown),
            want_typed,
            "typed value of {sql}"
        );
    }
    let all: std::collections::BTreeSet<&str> = NAMED_VARIANTS
        .iter()
        .chain(DEBUG_RENDERED_VARIANTS)
        .copied()
        .collect();
    assert_eq!(seen, all, "a variant has no row, or a row is not a variant");
}

/// Values the SQL above cannot reach: the edges of each integer width and a
/// timestamp unit the driver may or may not hand out.
#[test]
fn integer_edges_and_time_units_convert_as_recorded() {
    use CellValue::Number;
    let typed = |v: Value| duckdb_value_to_typed(v, &TypedDataType::Unknown);
    assert_eq!(typed(Value::TinyInt(i8::MIN)), TypedValue::Int32(-128));
    assert_eq!(typed(Value::UTinyInt(u8::MAX)), TypedValue::Int32(255));
    assert_eq!(typed(Value::USmallInt(u16::MAX)), TypedValue::Int32(65_535));
    assert_eq!(
        typed(Value::UInt(u32::MAX)),
        TypedValue::Int64(4_294_967_295)
    );
    assert_eq!(typed(Value::BigInt(i64::MIN)), TypedValue::Int64(i64::MIN));
    assert_eq!(
        typed(Value::UBigInt(i64::MAX as u64)),
        TypedValue::Int64(i64::MAX)
    );
    assert_eq!(
        typed(Value::UBigInt(i64::MAX as u64 + 1)),
        TypedValue::Decimal("9223372036854775808".to_string())
    );
    assert_eq!(
        typed(Value::HugeInt(-1)),
        TypedValue::Decimal("-1".to_string())
    );
    assert_eq!(
        duckdb_to_cell(Value::UBigInt(u64::MAX)),
        Number(u64::MAX as f64)
    );
    assert_eq!(duckdb_to_cell(Value::Float(0.1)), Number(0.1_f32 as f64));
    for (unit, value, micros) in [
        (TimeUnit::Second, 3, 3_000_000),
        (TimeUnit::Millisecond, 3, 3_000),
        (TimeUnit::Microsecond, 3, 3),
        (TimeUnit::Nanosecond, 3_999, 3),
        (TimeUnit::Nanosecond, -1, -1),
        (TimeUnit::Second, i64::MAX, i64::MAX),
    ] {
        assert_eq!(
            typed(Value::Timestamp(unit, value)),
            TypedValue::Timestamp(micros),
            "{unit:?} {value}"
        );
    }
    // Time of day counts whole seconds in each unit.
    for (unit, value) in [
        (TimeUnit::Second, 47_109),
        (TimeUnit::Millisecond, 47_109_999),
        (TimeUnit::Microsecond, 47_109_999_999),
        (TimeUnit::Nanosecond, 47_109_999_999_999),
    ] {
        assert_eq!(
            duckdb_to_cell(Value::Time64(unit, value)),
            text("13:05:09"),
            "{unit:?}"
        );
    }
    // A blob is a count of bytes to a cell, and nothing to a schema sample.
    assert_eq!(duckdb_to_cell(Value::Blob(vec![])), text("<blob 0 bytes>"));
    assert_eq!(duckdb_to_cell_opt(Value::Blob(vec![1])), None);
}

/// The bundled DuckDB and the variants these converters handle, recorded
/// together. Upgrading DuckDB changes the first; read the failures of
/// `every_value_variant_converts_as_recorded` and the table functions test in
/// `read_only_tests` before changing either constant.
#[test]
fn bundled_duckdb_version_and_handled_variants_are_pinned() {
    let conn = Connection::open_in_memory().unwrap();
    let version: String = conn
        .query_row("SELECT version()", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        version, BUNDLED_DUCKDB_VERSION,
        "DuckDB was upgraded: re-read every row of this module before updating the pin"
    );
    assert_eq!(NAMED_VARIANTS.len(), 20);
    assert_eq!(
        DEBUG_RENDERED_VARIANTS,
        ["Interval", "List", "Struct", "Array", "Map", "Union"]
    );
}
