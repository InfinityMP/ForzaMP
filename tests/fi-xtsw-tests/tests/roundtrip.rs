//! Synthetic round-trips: every accepted kind with exact bytes, nested structs and arrays, every
//! limit in both directions, hostile input (truncation, trailing bytes, bad UTF-8, bad bools,
//! cyclic schemas, random bytes), JSON leniency, envelopes, and a property-style round-trip of
//! generated values over every struct type of the game's schema. No capture data.

use fi_xtsw::{
    Envelope, Field, Kind, Limits, MAX_ERROR_MESSAGE, Schema, Value, XtswError, decode_params,
    decode_results, encode_params, encode_results, error_envelope, ok_envelope, parse_envelope,
    truncate_utf16,
};
use serde_json::json;

const CLASS: &str = "Test.WebServices.Probe, Test.WebServices";

const PROBE: &str = r#"{
  "services": {
    "Test.WebServices.Probe": {
      "className": "Test.WebServices.Probe, Test.WebServices",
      "methods": {
        "All": {"params": "All", "results": "All"},
        "Empty": {"params": null, "results": null},
        "Weird": {"params": "Weird", "results": null},
        "Loop": {"params": "Loop", "results": "LoopArr"}
      }
    }
  },
  "types": {
    "Inner": {"kind": "struct", "fields": [
      {"name": "id", "kind": "u32"},
      {"name": "tag", "kind": "string", "max_chars": 4}
    ]},
    "All": {"kind": "struct", "fields": [
      {"name": "a_u8", "kind": "u8"},
      {"name": "a_i16", "kind": "i16"},
      {"name": "a_u16", "kind": "u16"},
      {"name": "a_i32", "kind": "i32"},
      {"name": "a_u32", "kind": "u32"},
      {"name": "a_i64", "kind": "i64"},
      {"name": "a_u64", "kind": "u64"},
      {"name": "a_f32", "kind": "f32"},
      {"name": "a_f64", "kind": "f64"},
      {"name": "a_bool", "kind": "bool"},
      {"name": "name", "kind": "string", "max_chars": 8},
      {"name": "free", "kind": "string"},
      {"name": "when", "kind": "datetime"},
      {"name": "id", "kind": "guid"},
      {"name": "small", "kind": "blob", "max_len": 4},
      {"name": "data", "kind": "blob"},
      {"name": "inner", "kind": "struct", "type": "Inner"},
      {"name": "inners", "kind": "array", "elem": {"kind": "struct", "type": "Inner"}, "max_count": 3},
      {"name": "xuids", "kind": "array", "elem": {"kind": "u64"}},
      {"name": "guids", "kind": "array", "elem": {"kind": "guid"}, "max_count": 2},
      {"name": "floats", "kind": "array", "elem": {"kind": "f32"}, "max_count": 4}
    ]},
    "Weird": {"kind": "struct", "fields": [{"name": "x", "kind": "unknown_0xb"}]},
    "Loop": {"kind": "struct", "fields": [{"name": "again", "kind": "struct", "type": "Loop"}]},
    "LoopArr": {"kind": "struct", "fields": [
      {"name": "again", "kind": "array", "elem": {"kind": "struct", "type": "LoopArr"}}
    ]}
  }
}"#;

fn probe() -> Schema {
    Schema::from_json(PROBE).expect("probe schema")
}

fn sample_json() -> serde_json::Value {
    json!({
        "a_u8": 0xab, "a_i16": -2, "a_u16": 0x1234, "a_i32": -1, "a_u32": 0xdead_beef_u32,
        "a_i64": -3, "a_u64": 0x0009_0000_0000_0001_u64, "a_f32": 1.5, "a_f64": -2.25, "a_bool": true,
        "name": "Zé", "free": "", "when": "2026-10-18T00:00:00Z",
        "id": "00112233-4455-6677-8899-aabbccddeeff", "small": "0102", "data": "",
        "inner": {"id": 7, "tag": "x"},
        "inners": [{"id": 1, "tag": ""}],
        "xuids": [1, 2], "guids": [], "floats": [-0.0]
    })
}

fn len(n: u32) -> [u8; 4] {
    n.to_be_bytes()
}

fn sample_bytes() -> Vec<u8> {
    let mut b = vec![0xab];
    b.extend_from_slice(&(-2i16).to_be_bytes());
    b.extend_from_slice(&[0x12, 0x34]);
    b.extend_from_slice(&[0xff; 4]);
    b.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    b.extend_from_slice(&(-3i64).to_be_bytes());
    b.extend_from_slice(&[0, 9, 0, 0, 0, 0, 0, 1]);
    b.extend_from_slice(&[0x3f, 0xc0, 0, 0]);
    b.extend_from_slice(&[0xc0, 0x02, 0, 0, 0, 0, 0, 0]);
    b.push(1);
    b.extend_from_slice(&len(3));
    b.extend_from_slice("Zé".as_bytes());
    b.extend_from_slice(&len(0));
    b.extend_from_slice(&len(20));
    b.extend_from_slice(b"2026-10-18T00:00:00Z");
    b.extend_from_slice(&[
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ]);
    b.extend_from_slice(&len(2));
    b.extend_from_slice(&[1, 2]);
    b.extend_from_slice(&len(0));
    b.extend_from_slice(&len(7));
    b.extend_from_slice(&len(1));
    b.push(b'x');
    b.extend_from_slice(&len(1));
    b.extend_from_slice(&len(1));
    b.extend_from_slice(&len(0));
    b.extend_from_slice(&len(2));
    b.extend_from_slice(&1u64.to_be_bytes());
    b.extend_from_slice(&2u64.to_be_bytes());
    b.extend_from_slice(&len(0));
    b.extend_from_slice(&len(1));
    b.extend_from_slice(&[0x80, 0, 0, 0]);
    b
}

#[test]
fn every_kind_has_the_documented_bytes() {
    let s = probe();
    let bytes = encode_params(&s, CLASS, "All", &sample_json()).unwrap();
    assert_eq!(bytes, sample_bytes());

    let v = decode_params(&s, CLASS, "All", &bytes).unwrap();
    assert_eq!(v.get("a_u8"), Some(&Value::U8(0xab)));
    assert_eq!(v.get("a_i16"), Some(&Value::I16(-2)));
    assert_eq!(v.get("a_u16"), Some(&Value::U16(0x1234)));
    assert_eq!(v.get("a_i32"), Some(&Value::I32(-1)));
    assert_eq!(v.get("a_u32"), Some(&Value::U32(0xdead_beef)));
    assert_eq!(v.get("a_i64"), Some(&Value::I64(-3)));
    assert_eq!(v.get("a_u64"), Some(&Value::U64(0x0009_0000_0000_0001)));
    assert_eq!(v.get("a_f32"), Some(&Value::F32(1.5)));
    assert_eq!(v.get("a_f64"), Some(&Value::F64(-2.25)));
    assert_eq!(v.get("a_bool"), Some(&Value::Bool(true)));
    assert_eq!(v.get("name").and_then(Value::as_str), Some("Zé"));
    assert_eq!(
        v.get("when"),
        Some(&Value::DateTime("2026-10-18T00:00:00Z".into()))
    );
    assert_eq!(
        v.get("small").and_then(Value::as_bytes),
        Some(&[1u8, 2][..])
    );
    assert_eq!(
        v.get("inner")
            .and_then(|i| i.get("id"))
            .and_then(Value::as_u64),
        Some(7)
    );
    assert_eq!(
        v.get("xuids").and_then(Value::as_array).map(<[Value]>::len),
        Some(2)
    );
    assert_eq!(
        v.get("a_u64").and_then(Value::as_u64),
        Some(0x0009_0000_0000_0001)
    );
    assert_eq!(v.get("a_i32").and_then(Value::as_u64), None);
    assert_eq!(v.get("a_f32").and_then(Value::as_f64), Some(1.5));

    // the typed value and its JSON both re-encode to the same bytes, in both directions
    assert_eq!(encode_params(&s, CLASS, "All", &v).unwrap(), bytes);
    assert_eq!(
        encode_results(&s, CLASS, "All", &v.to_json()).unwrap(),
        bytes
    );
    assert_eq!(decode_results(&s, CLASS, "All", &bytes).unwrap(), v);

    let j = v.to_json();
    assert_eq!(j["id"], "00112233-4455-6677-8899-aabbccddeeff");
    assert_eq!(j["small"], "0102");
    assert_eq!(j["a_u64"], 0x0009_0000_0000_0001_u64);
    assert_eq!(j["inners"][0]["tag"], "");
}

#[test]
fn float_bit_patterns_survive_the_typed_path() {
    let s = probe();
    let mut bytes = sample_bytes();
    // a_f32 at offset 1+2+2+4+4+8+8 = 29, a_f64 at 33
    bytes[29..33].copy_from_slice(&0x7fc0_0001u32.to_be_bytes());
    bytes[33..41].copy_from_slice(&0xfff0_0000_0000_0000u64.to_be_bytes());
    let v = decode_params(&s, CLASS, "All", &bytes).unwrap();
    assert_eq!(encode_params(&s, CLASS, "All", &v).unwrap(), bytes);
    let j = v.to_json();
    assert_eq!(j["a_f32"], "NaN");
    assert_eq!(j["a_f64"], "-Infinity");
    // JSON keeps infinities exactly and NaN as the canonical quiet NaN
    let back = encode_params(&s, CLASS, "All", &j).unwrap();
    assert_eq!(&back[29..33], &0x7fc0_0000u32.to_be_bytes());
    assert_eq!(&back[33..41], &bytes[33..41]);
}

#[test]
fn json_defaults_and_leniency() {
    let s = probe();
    let empty = encode_params(&s, CLASS, "All", &json!(null)).unwrap();
    assert_eq!(empty, encode_params(&s, CLASS, "All", &json!({})).unwrap());
    let v = decode_params(&s, CLASS, "All", &empty).unwrap();
    assert_eq!(
        v.get("when").and_then(Value::as_str),
        Some(fi_xtsw::DEFAULT_DATETIME)
    );
    assert_eq!(v.get("id"), Some(&Value::Guid([0; 16])));
    assert_eq!(v.get("name").and_then(Value::as_str), Some(""));

    let lenient = json!({
        "a_u8": "0x10", "a_i16": "65535", "a_u32": -1, "a_u64": "18446744073709551615", "a_bool": 1,
        "a_f32": "Infinity", "a_i64": 5.0, "id": "{00112233-4455-6677-8899-AABBCCDDEEFF}", "small": [255, 0],
        "unknown key": "ignored"
    });
    let v = s.value_from_json("All", &lenient).unwrap();
    assert_eq!(v.get("a_u8"), Some(&Value::U8(16)));
    assert_eq!(v.get("a_i16"), Some(&Value::I16(-1)));
    assert_eq!(v.get("a_u32"), Some(&Value::U32(u32::MAX)));
    assert_eq!(v.get("a_u64"), Some(&Value::U64(u64::MAX)));
    assert_eq!(v.get("a_bool"), Some(&Value::Bool(true)));
    assert_eq!(v.get("a_f32"), Some(&Value::F32(f32::INFINITY)));
    assert_eq!(v.get("a_i64"), Some(&Value::I64(5)));
    assert_eq!(v.get("small"), Some(&Value::Blob(vec![255, 0])));
    assert_eq!(
        v.get("id").map(|g| g.to_json()),
        Some(json!("00112233-4455-6677-8899-aabbccddeeff"))
    );

    let err = |j: serde_json::Value| s.value_from_json("All", &j).unwrap_err();
    assert_eq!(
        err(json!({"a_u16": 70000})),
        XtswError::InvalidValue {
            path: "All.a_u16".into(),
            reason: "integer out of range for the field"
        }
    );
    assert_eq!(
        err(json!({"a_i16": -40000})),
        XtswError::InvalidValue {
            path: "All.a_i16".into(),
            reason: "integer out of range for the field"
        }
    );
    assert_eq!(
        err(json!({"a_u32": 1.5})),
        XtswError::InvalidValue {
            path: "All.a_u32".into(),
            reason: "not an integer"
        }
    );
    assert_eq!(
        err(json!({"a_u32": "12abc"})),
        XtswError::InvalidValue {
            path: "All.a_u32".into(),
            reason: "not an integer"
        }
    );
    assert_eq!(
        err(json!({"name": 5})),
        XtswError::TypeMismatch {
            path: "All.name".into(),
            expected: "string",
            found: "number"
        }
    );
    assert_eq!(
        err(json!({"inner": [1]})),
        XtswError::TypeMismatch {
            path: "All.inner".into(),
            expected: "object",
            found: "array"
        }
    );
    assert_eq!(
        err(json!({"inners": [{"id": "x"}]})),
        XtswError::InvalidValue {
            path: "All.inners[0].id".into(),
            reason: "not an integer"
        }
    );
    assert!(matches!(
        err(json!({"id": "0011"})),
        XtswError::InvalidValue { .. }
    ));
    assert!(matches!(
        err(json!({"small": "abc"})),
        XtswError::InvalidValue { .. }
    ));
    assert!(matches!(
        err(json!({"small": [256]})),
        XtswError::InvalidValue { .. }
    ));
    assert!(matches!(err(json!([])), XtswError::TypeMismatch { .. }));
    // error messages carry the path and the reason, never the value
    assert!(
        !err(json!({"a_u32": "secret-ish"}))
            .to_string()
            .contains("secret")
    );
}

#[test]
fn typed_values_are_encoded_strictly() {
    let s = probe();
    let mut v = decode_params(&s, CLASS, "All", &sample_bytes()).unwrap();
    let Value::Struct(fields) = &mut v else {
        unreachable!()
    };
    fields[0].1 = Value::U32(1);
    assert_eq!(
        encode_params(&s, CLASS, "All", &v).unwrap_err(),
        XtswError::TypeMismatch {
            path: "All.a_u8".into(),
            expected: "u8",
            found: "u32"
        }
    );
    let Value::Struct(fields) = &mut v else {
        unreachable!()
    };
    fields.remove(0);
    assert_eq!(
        encode_params(&s, CLASS, "All", &v).unwrap_err(),
        XtswError::MissingField {
            path: "All.a_u8".into()
        }
    );
    // fields found by name when out of order
    let mut v = decode_params(&s, CLASS, "All", &sample_bytes()).unwrap();
    let Value::Struct(fields) = &mut v else {
        unreachable!()
    };
    fields.reverse();
    assert_eq!(encode_params(&s, CLASS, "All", &v).unwrap(), sample_bytes());
    assert!(matches!(
        encode_params(&s, CLASS, "All", &Value::Array(vec![])),
        Err(XtswError::TypeMismatch {
            expected: "struct",
            ..
        })
    ));
}

/// The game's reader parses `YYYY-MM-DD[THH:MM:SS[.mmm]][Z|±hh:mm]` and fails the whole reply on
/// anything else: replies are refused before they leave (encode) and on decode, requests keep the
/// game's text as written.
#[test]
fn reply_datetimes_must_parse_in_the_game() {
    for ok in [
        fi_xtsw::DEFAULT_DATETIME,
        "2026-10-18",
        "2026-10-18Z",
        "2026-10-18T12:34:56",
        "2026-10-18T12:34:56Z",
        "2026-10-18T12:34:56.789Z",
        "2014-09-30T08:00:00.123+02:00",
        "2014-09-30T23:59:59-03:30",
        "2024-02-29T00:00:00Z",
        "2000-02-29",
        "0001-01-01",
        "9999-12-31T23:59:59.999+23:59",
    ] {
        assert!(fi_xtsw::valid_datetime(ok), "{ok}");
    }
    for bad in [
        "",
        "2026",
        "2026-1-18",
        "26-10-18",
        "2026/10/18",
        "0000-01-01",
        "2026-00-10",
        "2026-13-01",
        "2026-10-00",
        "2026-10-32",
        "2026-04-31",
        "2023-02-29",
        "1900-02-29",
        "2026-10-18T",
        "2026-10-18 12:34:56Z",
        "2026-10-18T24:00:00Z",
        "2026-10-18T12:60:00Z",
        "2026-10-18T12:00:60Z",
        "2026-10-18T12:00Z",
        "2026-10-18T12:00:00.Z",
        "2026-10-18T12:00:00.1Z",
        "2026-10-18T12:00:00.1234Z",
        "2026-10-18T12:00:00z",
        "2026-10-18T12:00:00ZZ",
        "2026-10-18T12:00:00+0200",
        "2026-10-18T12:00:00+24:00",
        "2026-10-18T12:00:00+02:60",
        "2026-10-18T12:00:00+02:00x",
        "２０２６-10-18",
        " 2026-10-18",
    ] {
        assert!(!fi_xtsw::valid_datetime(bad), "{bad:?}");
    }
    let s = probe();
    let mut reply = sample_json();
    reply["when"] = json!("2026-10-18 12:00");
    let refused = XtswError::InvalidValue {
        path: "All.when".into(),
        reason: "a datetime the game parses: YYYY-MM-DD[THH:MM:SS[.mmm]][Z|±hh:mm]",
    };
    assert_eq!(
        encode_results(&s, CLASS, "All", &reply).unwrap_err(),
        refused
    );
    // A request keeps whatever the game wrote, byte for byte.
    let bytes = encode_params(&s, CLASS, "All", &reply).unwrap();
    let back = decode_params(&s, CLASS, "All", &bytes).unwrap();
    assert_eq!(
        back.get("when").and_then(Value::as_str),
        Some("2026-10-18 12:00")
    );
    assert_eq!(encode_params(&s, CLASS, "All", &back).unwrap(), bytes);
    // The same body is not a reply the game would read.
    assert_eq!(
        decode_results(&s, CLASS, "All", &bytes).unwrap_err(),
        refused
    );
    assert_eq!(
        encode_results(&s, CLASS, "All", &back).unwrap_err(),
        refused
    );
    // A missing datetime is the default, which parses.
    reply["when"] = json!(null);
    assert!(encode_results(&s, CLASS, "All", &reply).is_ok());
}

/// `into_json` is `to_json` without holding the typed value and its JSON at once.
#[test]
fn into_json_equals_to_json() {
    let s = probe();
    let v = decode_params(&s, CLASS, "All", &sample_bytes()).unwrap();
    let expected = v.to_json();
    assert_eq!(v.into_json(), expected);
    let mut rng = Rng(7);
    let schema = Schema::fh2();
    let logon = schema
        .method("Forza.WebServices.User", "Logon")
        .unwrap()
        .params
        .as_deref()
        .unwrap();
    for finite in [false, true] {
        let v = gen_struct(schema, &mut rng, logon, finite);
        let expected = v.to_json();
        assert_eq!(v.into_json(), expected);
    }
}

/// Offsets inside `sample_bytes()`.
const NAME_AT: usize = 42;

fn with_name(name: &[u8]) -> Vec<u8> {
    let full = sample_bytes();
    let mut b = full[..NAME_AT].to_vec();
    b.extend_from_slice(&len(name.len() as u32));
    b.extend_from_slice(name);
    b.extend_from_slice(&full[NAME_AT + 4 + 3..]);
    b
}

#[test]
fn string_limits() {
    let s = probe();
    assert_eq!(
        decode_params(&s, CLASS, "All", &with_name("Zé".as_bytes())).unwrap(),
        decode_params(&s, CLASS, "All", &sample_bytes()).unwrap()
    );
    // max_chars counts UTF-16 units: 2 + 2 (surrogate pair) + 4 = 8 fits, 9 does not
    assert!(decode_params(&s, CLASS, "All", &with_name("ab😀cdef".as_bytes())).is_ok());
    let over = XtswError::LimitExceeded {
        path: "All.name".into(),
        what: "UTF-16 units",
        len: 9,
        limit: 8,
    };
    assert_eq!(
        decode_params(&s, CLASS, "All", &with_name("ab😀cdefg".as_bytes())).unwrap_err(),
        over
    );
    let mut j = sample_json();
    j["name"] = json!("ab😀cdefg");
    assert_eq!(encode_params(&s, CLASS, "All", &j).unwrap_err(), over);
    j["name"] = json!(truncate_utf16("ab😀cdefg", 8));
    assert!(encode_params(&s, CLASS, "All", &j).is_ok());
    assert_eq!(truncate_utf16("ab😀", 3), "ab");
    assert_eq!(truncate_utf16("abc", 8), "abc");

    // 0x2000 bytes of string at most, checked before reading
    let mut j = sample_json();
    j["free"] = json!("x".repeat(0x2000));
    assert!(encode_params(&s, CLASS, "All", &j).is_ok());
    j["free"] = json!("x".repeat(0x2001));
    let too_long = XtswError::LimitExceeded {
        path: "All.free".into(),
        what: "string bytes",
        len: 0x2001,
        limit: 0x2000,
    };
    assert_eq!(encode_results(&s, CLASS, "All", &j).unwrap_err(), too_long);
    let full = sample_bytes();
    let mut b = full[..NAME_AT + 7].to_vec();
    b.extend_from_slice(&len(0x2001));
    assert_eq!(decode_params(&s, CLASS, "All", &b).unwrap_err(), too_long);

    // invalid UTF-8
    let bad = with_name(&[b'a', 0xff]);
    assert_eq!(
        decode_params(&s, CLASS, "All", &bad).unwrap_err(),
        XtswError::InvalidUtf8 {
            path: "All.name".into(),
            offset: NAME_AT + 4
        }
    );
}

#[test]
fn array_limits() {
    let s = probe();
    let mut j = sample_json();
    j["inners"] = json!([{}, {}, {}]);
    assert!(encode_params(&s, CLASS, "All", &j).is_ok());
    j["inners"] = json!([{}, {}, {}, {}]);
    let over = |limit| XtswError::LimitExceeded {
        path: "All.inners".into(),
        what: "array count",
        len: 4,
        limit,
    };
    assert_eq!(encode_results(&s, CLASS, "All", &j).unwrap_err(), over(3));
    let mut j = sample_json();
    j["xuids"] = json!(vec![0; 0x2001]);
    assert_eq!(
        encode_results(&s, CLASS, "All", &j).unwrap_err(),
        XtswError::LimitExceeded {
            path: "All.xuids".into(),
            what: "array count",
            len: 0x2001,
            limit: 0x2000
        }
    );
    j["xuids"] = json!(vec![0; 0x2000]);
    let bytes = encode_results(&s, CLASS, "All", &j).unwrap();
    assert_eq!(
        encode_results(
            &s,
            CLASS,
            "All",
            &decode_results(&s, CLASS, "All", &bytes).unwrap()
        )
        .unwrap(),
        bytes
    );

    // decoding: a count above the capacity or 0x2000 fails before any element is read
    let inners_at = sample_bytes().len() - (4 + 4 + 4) - (4 + 16) - 4 - (4 + 4);
    let mut b = sample_bytes()[..inners_at].to_vec();
    b.extend_from_slice(&len(4));
    assert_eq!(decode_params(&s, CLASS, "All", &b).unwrap_err(), over(3));
    let mut b = sample_bytes()[..inners_at].to_vec();
    b.extend_from_slice(&len(0));
    b.extend_from_slice(&len(u32::MAX));
    assert_eq!(
        decode_params(&s, CLASS, "All", &b).unwrap_err(),
        XtswError::LimitExceeded {
            path: "All.xuids".into(),
            what: "array count",
            len: u32::MAX as usize,
            limit: 0x2000
        }
    );
}

#[test]
fn blob_limits_differ_by_direction() {
    let s = probe();
    let mut j = sample_json();
    j["small"] = json!("0102030405");
    assert_eq!(
        encode_params(&s, CLASS, "All", &j).unwrap_err(),
        XtswError::LimitExceeded {
            path: "All.small".into(),
            what: "blob bytes",
            len: 5,
            limit: 4
        }
    );
    let mut j = sample_json();
    j["data"] = json!(vec![7; 0x80001]);
    // replies: the game's reader stops at 0x80000
    assert_eq!(
        encode_results(&s, CLASS, "All", &j).unwrap_err(),
        XtswError::LimitExceeded {
            path: "All.data".into(),
            what: "blob bytes",
            len: 0x80001,
            limit: 0x80000
        }
    );
    // requests: uploads without a capacity may be bigger
    let bytes = encode_params(&s, CLASS, "All", &j).unwrap();
    let v = decode_params(&s, CLASS, "All", &bytes).unwrap();
    assert_eq!(
        v.get("data").and_then(Value::as_bytes).map(<[u8]>::len),
        Some(0x80001)
    );
    assert_eq!(encode_params(&s, CLASS, "All", &v).unwrap(), bytes);
    assert!(matches!(
        decode_results(&s, CLASS, "All", &bytes),
        Err(XtswError::LimitExceeded {
            what: "blob bytes",
            ..
        })
    ));
    // a length word above 32 MiB is refused without reading or allocating
    let data_at = NAME_AT + 7 + 4 + 24 + 16 + 6;
    let mut b = sample_bytes()[..data_at].to_vec();
    b.extend_from_slice(&len(0x0200_0001));
    assert_eq!(
        decode_params(&s, CLASS, "All", &b).unwrap_err(),
        XtswError::LimitExceeded {
            path: "All.data".into(),
            what: "blob bytes",
            len: 0x0200_0001,
            limit: 32 << 20
        }
    );
}

#[test]
fn truncated_and_trailing_input() {
    let s = probe();
    let full = sample_bytes();
    for cut in 0..full.len() {
        let err = decode_params(&s, CLASS, "All", &full[..cut]).unwrap_err();
        assert!(
            matches!(err, XtswError::Truncated { .. }),
            "cut {cut}: {err}"
        );
    }
    assert_eq!(
        decode_params(&s, CLASS, "All", &[]).unwrap_err(),
        XtswError::Truncated {
            path: "All.a_u8".into(),
            offset: 0,
            needed: 1,
            available: 0
        }
    );
    let mut long = full.clone();
    long.extend_from_slice(&[0, 0]);
    assert_eq!(
        decode_params(&s, CLASS, "All", &long).unwrap_err(),
        XtswError::TrailingBytes {
            ty: "All".into(),
            count: 2
        }
    );
    // bool bytes other than 0 and 1
    let mut b = full.clone();
    b[41] = 2;
    assert_eq!(
        decode_params(&s, CLASS, "All", &b).unwrap_err(),
        XtswError::InvalidBool {
            path: "All.a_bool".into(),
            offset: 41
        }
    );
}

#[test]
fn methods_without_types_unsupported_kinds_and_cycles() {
    let s = probe();
    assert_eq!(
        decode_params(&s, CLASS, "Empty", &[]).unwrap(),
        Value::Struct(vec![])
    );
    assert_eq!(
        decode_results(&s, CLASS, "Empty", &[]).unwrap().to_json(),
        json!({})
    );
    assert_eq!(
        decode_params(&s, CLASS, "Empty", &[1]).unwrap_err(),
        XtswError::TrailingBytes {
            ty: "(no _Parameters)".into(),
            count: 1
        }
    );
    assert_eq!(
        encode_results(&s, CLASS, "Empty", &json!({"anything": 1})).unwrap(),
        Vec::<u8>::new()
    );
    assert_eq!(
        encode_params(&s, CLASS, "Empty", &json!(null)).unwrap(),
        Vec::<u8>::new()
    );

    let unsupported = XtswError::UnsupportedKind {
        path: "Weird.x".into(),
        kind: "unknown_0xb".into(),
    };
    assert_eq!(
        decode_params(&s, CLASS, "Weird", &[0; 8]).unwrap_err(),
        unsupported
    );
    assert_eq!(
        encode_params(&s, CLASS, "Weird", &json!({})).unwrap_err(),
        unsupported
    );

    // a cyclic schema stops at MAX_DEPTH instead of overflowing the stack
    let deep = decode_params(&s, CLASS, "Loop", &[]).unwrap_err();
    assert!(
        matches!(deep, XtswError::TooDeep { limit: 32, .. }),
        "{deep}"
    );
    assert!(matches!(
        encode_params(&s, CLASS, "Loop", &json!(null)),
        Err(XtswError::TooDeep { .. })
    ));
    let nested: Vec<u8> = std::iter::repeat_n(len(1), 40).flatten().collect();
    assert!(matches!(
        decode_results(&s, CLASS, "Loop", &nested),
        Err(XtswError::TooDeep { .. })
    ));
    let mut j = json!({"again": []});
    for _ in 0..40 {
        j = json!({"again": [j]});
    }
    assert!(matches!(
        encode_results(&s, CLASS, "Loop", &j),
        Err(XtswError::TooDeep { .. })
    ));

    assert_eq!(
        s.decode("Nope", &[], &Limits::PARAMS).unwrap_err(),
        XtswError::UnknownType { ty: "Nope".into() }
    );
}

#[test]
fn envelopes() {
    assert_eq!(
        ok_envelope(&[1, 2]),
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2]
    );
    assert_eq!(
        parse_envelope(&ok_envelope(&[1, 2])).unwrap(),
        Envelope::Ok { results: &[1, 2] }
    );
    assert_eq!(
        parse_envelope(&ok_envelope(&[])).unwrap(),
        Envelope::Ok { results: &[] }
    );

    let err = error_envelope(1, "no account");
    assert_eq!(&err[..12], &[0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 10]);
    assert_eq!(&err[12..], b"no account");
    assert_eq!(
        parse_envelope(&err).unwrap(),
        Envelope::Error {
            code: 1,
            message: "no account"
        }
    );
    assert_eq!(
        parse_envelope(&error_envelope(0xffff_ffff, "")).unwrap(),
        Envelope::Error {
            code: u32::MAX,
            message: ""
        }
    );

    assert!(matches!(
        parse_envelope(&err[..11]),
        Err(XtswError::Truncated {
            needed: 12,
            available: 11,
            ..
        })
    ));
    assert!(matches!(
        parse_envelope(&err[..20]),
        Err(XtswError::Truncated {
            needed: 10,
            available: 8,
            ..
        })
    ));
    let mut long = err.clone();
    long.push(0);
    assert!(matches!(
        parse_envelope(&long),
        Err(XtswError::TrailingBytes { count: 1, .. })
    ));
    let mut bad = error_envelope(3, "ab");
    bad[13] = 0xff;
    assert!(matches!(
        parse_envelope(&bad),
        Err(XtswError::InvalidUtf8 { .. })
    ));
    let mut status1 = ok_envelope(&[]);
    status1[3] = 1;
    assert_eq!(
        parse_envelope(&status1).unwrap_err(),
        XtswError::UnknownStatus { status: 1 }
    );

    // long messages are cut at a character boundary
    let huge = format!("{}é", "x".repeat(MAX_ERROR_MESSAGE - 1));
    let cut = error_envelope(5, &huge);
    assert_eq!(cut.len(), 12 + MAX_ERROR_MESSAGE - 1);
    assert!(matches!(
        parse_envelope(&cut).unwrap(),
        Envelope::Error { code: 5, .. }
    ));
}

// --- generated values ---------------------------------------------------------------------------

/// splitmix64: deterministic, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

const CHARS: [char; 8] = ['a', 'Z', '0', ' ', 'é', 'ß', '中', '😀'];

fn gen_struct(s: &Schema, rng: &mut Rng, ty: &str, finite: bool) -> Value {
    let def = s.type_def(ty).expect("type");
    Value::Struct(
        def.fields
            .iter()
            .map(|f| {
                (
                    f.name.clone(),
                    gen_value(s, rng, &f.kind, f.ty.as_deref(), Some(f), finite),
                )
            })
            .collect(),
    )
}

fn gen_value(
    s: &Schema,
    rng: &mut Rng,
    kind: &Kind,
    ty: Option<&str>,
    field: Option<&Field>,
    finite: bool,
) -> Value {
    let cap = |f: Option<usize>, small: usize| f.map_or(small, |f| f.min(small));
    match kind {
        Kind::U8 => Value::U8(rng.next() as u8),
        Kind::I16 => Value::I16(rng.next() as i16),
        Kind::U16 => Value::U16(rng.next() as u16),
        Kind::I32 => Value::I32(rng.next() as i32),
        Kind::U32 => Value::U32(rng.next() as u32),
        Kind::I64 => Value::I64(rng.next() as i64),
        Kind::U64 => Value::U64(rng.next()),
        Kind::F32 if finite => Value::F32((rng.next() as i32) as f32 / 1024.0),
        Kind::F64 if finite => Value::F64((rng.next() as i64) as f64 / 3.0),
        Kind::F32 => Value::F32(f32::from_bits(rng.next() as u32)),
        Kind::F64 => Value::F64(f64::from_bits(rng.next())),
        Kind::Bool => Value::Bool(rng.next() & 1 == 1),
        Kind::String => {
            let max = cap(field.and_then(|f| f.max_chars), 12);
            let mut out = String::new();
            let mut units = 0;
            for _ in 0..rng.below(max + 1) {
                let c = CHARS[rng.below(CHARS.len())];
                if units + c.len_utf16() > max {
                    break;
                }
                units += c.len_utf16();
                out.push(c);
            }
            Value::String(out)
        }
        Kind::DateTime => Value::DateTime(
            [
                "2026-10-18T12:34:56Z",
                "2000-01-01",
                "2014-09-30T08:00:00.123+02:00",
            ][rng.below(3)]
            .into(),
        ),
        Kind::Guid => Value::Guid(std::array::from_fn(|_| rng.next() as u8)),
        Kind::Blob => {
            let n = rng.below(cap(field.and_then(|f| f.max_len), 16) + 1);
            Value::Blob((0..n).map(|_| rng.next() as u8).collect())
        }
        Kind::Struct => gen_struct(s, rng, ty.expect("struct type"), finite),
        Kind::Array => {
            let elem = field.and_then(|f| f.elem.as_ref()).expect("elem");
            let n = rng.below(cap(field.and_then(|f| f.max_count), 3) + 1);
            Value::Array(
                (0..n)
                    .map(|_| gen_value(s, rng, &elem.kind, elem.ty.as_deref(), None, finite))
                    .collect(),
            )
        }
        Kind::Unsupported(_) => unreachable!("filtered"),
    }
}

fn reaches_unsupported(s: &Schema, ty: &str, depth: usize) -> bool {
    depth > 16
        || s.type_def(ty)
            .expect("type")
            .fields
            .iter()
            .any(|f| match &f.kind {
                Kind::Unsupported(_) => true,
                Kind::Struct => reaches_unsupported(s, f.ty.as_deref().expect("type"), depth + 1),
                Kind::Array => f.elem.as_ref().is_some_and(|e| {
                    matches!(e.kind, Kind::Unsupported(_))
                        || e.ty
                            .as_deref()
                            .is_some_and(|t| reaches_unsupported(s, t, depth + 1))
                }),
                _ => false,
            })
}

/// Every struct type of the game's schema the reader can carry: random values (random float bits
/// included) encode, decode and re-encode to the same bytes; finite values also survive JSON.
#[test]
fn generated_values_round_trip_over_the_game_schema() {
    let s = Schema::fh2();
    let mut rng = Rng(0x5eed_f00d);
    let mut types: Vec<&str> = s
        .types()
        .filter(|(n, d)| d.kind == Kind::Struct && !reaches_unsupported(s, n, 0))
        .map(|(n, _)| n)
        .collect();
    types.sort_unstable();
    assert!(types.len() > 500, "{}", types.len());
    for ty in &types {
        for round in 0..4 {
            let v = gen_struct(s, &mut rng, ty, round % 2 == 1);
            let bytes = s
                .encode(ty, &v, &Limits::PARAMS)
                .unwrap_or_else(|e| panic!("{ty}: {e}"));
            let back = s
                .decode(ty, &bytes, &Limits::PARAMS)
                .unwrap_or_else(|e| panic!("{ty}: {e}"));
            assert_eq!(s.encode(ty, &back, &Limits::PARAMS).unwrap(), bytes, "{ty}");
            if round % 2 == 1 {
                assert_eq!(back, v, "{ty}");
                assert_eq!(
                    s.encode(ty, &v.to_json(), &Limits::PARAMS).unwrap(),
                    bytes,
                    "{ty} via JSON"
                );
            }
        }
    }
    // the logon request in particular, with friends and car ids
    let logon = s
        .method("Forza.WebServices.User", "Logon")
        .unwrap()
        .params
        .as_deref()
        .unwrap();
    for _ in 0..50 {
        let v = gen_struct(s, &mut rng, logon, false);
        let bytes = encode_params(s, "Forza.WebServices.User", "Logon", &v).unwrap();
        assert_eq!(
            encode_params(
                s,
                "Forza.WebServices.User",
                "Logon",
                &decode_params(s, "Forza.WebServices.User", "Logon", &bytes).unwrap()
            )
            .unwrap(),
            bytes
        );
    }
}

/// Random bytes and random mutations of valid bodies never panic: they decode or fail cleanly, and
/// whatever decodes re-encodes to the same bytes.
#[test]
fn hostile_bytes_never_panic() {
    let s = Schema::fh2();
    let mut rng = Rng(42);
    let targets = [
        ("Forza.WebServices.User", "Logon"),
        ("Forza.WebServices.Scoreboard", "SubmitScore"),
        ("Forza.WebServices.OnlineProfile", "UpdateAll"),
        ("Xls.WebServices.Notifications", "RetrieveForUser"),
    ];
    for (class, method) in targets {
        let m = s
            .method(class, method)
            .unwrap_or_else(|| panic!("{class}.{method}"));
        let params = m.params.as_deref().expect("params");
        let valid = s
            .encode(
                params,
                &gen_struct(s, &mut rng, params, true),
                &Limits::PARAMS,
            )
            .unwrap();
        for i in 0..2000 {
            let input: Vec<u8> = if i % 2 == 0 {
                (0..rng.below(256)).map(|_| rng.next() as u8).collect()
            } else {
                let mut b = valid.clone();
                for _ in 0..1 + rng.below(4) {
                    let at = rng.below(b.len());
                    b[at] = rng.next() as u8;
                }
                b.truncate(b.len() - rng.below(3));
                b
            };
            if let Ok(v) = decode_params(s, class, method, &input) {
                assert_eq!(encode_params(s, class, method, &v).unwrap(), input);
            }
            let _ = parse_envelope(&input);
            if let Some(results) = m.results.as_deref() {
                let _ = s.decode(results, &input, &Limits::RESULTS);
            }
        }
    }
}
