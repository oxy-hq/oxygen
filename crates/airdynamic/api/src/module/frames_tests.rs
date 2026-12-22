use super::*;
use oxy_decision_wire::wire::{AnswerBuilder, decode_batch};

fn stage(columns: Vec<(&str, Column)>) -> StageRows {
    let n = columns.first().map_or(2, |(_, c)| c.len());
    StageRows {
        entity: (0..n).map(|i| Arc::from(format!("e{i}"))).collect(),
        t: (0..n as i64).collect(),
        columns: columns
            .into_iter()
            .map(|(k, c)| (k.to_string(), c))
            .collect(),
    }
}

fn typed_of(header: &str, data: &[u8]) -> BTreeMap<String, BTreeMap<String, TypedColumn>> {
    let (h, _) = decode_batch(header, data).unwrap();
    decode_typed(&h.typed, data).unwrap()
}

fn dict_strings(c: &TypedColumn) -> Vec<Option<String>> {
    match c {
        TypedColumn::Dict(d) => d.to_strings(),
        other => panic!("not a dictionary column: {other:?}"),
    }
}

#[test]
fn a_stage_encodes_as_its_frame() {
    let rows = stage(vec![
        ("units", Column::F64(vec![Some(1.5), None])),
        ("count", Column::I64(vec![Some(3), Some(-4)])),
        ("big", Column::I64(vec![Some(1 << 40), Some(0)])),
        ("gap", Column::I64(vec![None, Some(1)])),
        ("label", Column::Str(vec![Some(Arc::from("x")), None])),
    ]);
    let mut b = BatchBuilder::new(0.0, 2);
    encode_stage(&rows, "rows", &mut b).unwrap();
    let (header, data) = b.finish();
    let (_, f64s) = decode_batch(&header, &data).unwrap();
    let units = f64s.get("rows", "units").unwrap();
    assert_eq!(units[0], 1.5);
    assert!(units[1].is_nan(), "a null f64 is NaN");
    assert_eq!(
        f64s.get("rows", "big"),
        Some(&[(1u64 << 40) as f64, 0.0][..])
    );
    assert!(
        f64s.get("rows", "gap").unwrap()[0].is_nan(),
        "an i64 with a null goes as f64"
    );
    let typed = typed_of(&header, &data);
    assert_eq!(typed["rows"]["count"], TypedColumn::I32(vec![3, -4]));
    assert_eq!(typed["rows"][T], TypedColumn::I32(vec![0, 1]));
    assert_eq!(
        dict_strings(&typed["rows"][SERIES]),
        [Some("e0".into()), Some("e1".into())]
    );
    assert_eq!(
        dict_strings(&typed["rows"]["label"]),
        [Some("x".into()), None]
    );
}

#[test]
fn a_bad_stage_is_refused() {
    let mut far = stage(vec![]);
    far.t[0] = i64::from(i32::MIN) - 1;
    let mut b = BatchBuilder::new(0.0, 2);
    let e = encode_stage(&far, "rows", &mut b).unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m == "t outside i32 at row 0"),
        "{e:?}"
    );

    let short = StageRows {
        columns: [("units".to_string(), Column::F64(vec![None]))].into(),
        ..stage(vec![])
    };
    let e = encode_stage(&short, "rows", &mut BatchBuilder::new(0.0, 2)).unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m.contains("rows.units has 1 values")),
        "{e:?}"
    );

    let clash = stage(vec![(SERIES, Column::F64(vec![None, None]))]);
    let e = encode_stage(&clash, "aux", &mut BatchBuilder::new(0.0, 2)).unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m.contains("`series` collides")),
        "{e:?}"
    );
}

/// An answer header as the isolate writes it: the packer's, with its `length`.
fn answer(length: usize, b: AnswerBuilder) -> (String, Vec<u8>) {
    let (header, data) = b.finish();
    let mut header: serde_json::Value = serde_json::from_str(&header).unwrap();
    header["length"] = length.into();
    (header.to_string(), data)
}

#[test]
fn every_column_must_be_the_frames_length() {
    let mut b = AnswerBuilder::new();
    b.column(OUT, "lo", &[1.0, 2.0])
        .typed_i32(OUT, T, &[1, 2, 3]);
    let (header, data) = answer(3, b);
    let e = read_answer("observe", &header, &data).unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m == "observe: lo has 2 values; the frame's length is 3"),
        "{e:?}"
    );
}

#[test]
fn a_derived_frame_reads_back_as_stage_rows() {
    let mut b = AnswerBuilder::new();
    b.column(OUT, "revenue", &[2.0, 4.0])
        .typed_dict(OUT, SERIES, &[Some("A"), Some("B")])
        .typed_i32(OUT, T, &[7, 8])
        .typed_u8(OUT, "flag", &[1, 0]);
    let (header, data) = answer(2, b);
    let f = read_answer("derive", &header, &data).unwrap();
    let rows = decode_stage(&f).unwrap();
    assert_eq!(rows.entity, vec![Arc::from("A"), Arc::from("B")]);
    assert_eq!(rows.t, vec![7, 8]);
    assert_eq!(
        rows.columns["revenue"],
        Column::F64(vec![Some(2.0), Some(4.0)])
    );
    assert_eq!(rows.columns["flag"], Column::I64(vec![Some(1), Some(0)]));
    assert_eq!(rows.columns.len(), 2);
}

#[test]
fn a_missing_or_mistyped_column_is_refused() {
    let mut b = AnswerBuilder::new();
    b.column(OUT, T, &[1.0]).typed_dict(OUT, SERIES, &[None]);
    let (header, data) = answer(1, b);
    let f = read_answer("derive", &header, &data).unwrap();
    let e = decode_stage(&f).unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m == "derive: series is null at row 0"),
        "{e:?}"
    );
    let e = f.steps(T).unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m == "derive: `t` is a Float64Array, not an Int32Array"),
        "{e:?}"
    );
    let e = f.f64s("hi").unwrap_err();
    assert!(
        matches!(&e, PortError::Refused(m) if m == "derive: the answer has no `hi` column"),
        "{e:?}"
    );
}

#[test]
fn a_repeated_series_reads_back_as_one_shared_string() {
    let long = "s".repeat(1024);
    let n = 5_000;
    let mut b = AnswerBuilder::new();
    b.typed_dict(OUT, SERIES, &vec![Some(long.as_str()); n])
        .typed_i32(OUT, T, &vec![0; n])
        .typed_dict(OUT, "label", &vec![Some("x"); n]);
    let (header, data) = answer(n, b);
    let rows = decode_stage(&read_answer("derive", &header, &data).unwrap()).unwrap();
    assert!(
        rows.entity.iter().all(|e| Arc::ptr_eq(e, &rows.entity[0])),
        "every row's entity is the dictionary's one string"
    );
    let Column::Str(label) = &rows.columns["label"] else {
        panic!("label is a string column");
    };
    let first = label[0].as_ref().unwrap();
    assert!(
        label
            .iter()
            .all(|l| Arc::ptr_eq(l.as_ref().unwrap(), first))
    );
}
