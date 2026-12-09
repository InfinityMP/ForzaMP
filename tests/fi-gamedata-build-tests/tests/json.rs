//! Python's float repr, round() and json.dumps escapes (values checked against CPython 3.13).

use fi_gamedata_build::pyjson::{Style, Value, dumps, float_repr, loads, round_int, round_to};

#[test]
fn floats_print_as_python_repr() {
    for (f, py) in [
        (0.0, "0.0"),
        (-0.0, "-0.0"),
        (1.0, "1.0"),
        (44.704, "44.704"),
        (2.5e-5, "2.5e-05"),
        (1e-4, "0.0001"),
        (1e16, "1e+16"),
        (1.5e16, "1.5e+16"),
        (123456789012345.6, "123456789012345.6"),
        (-1e-7, "-1e-07"),
        (1e300, "1e+300"),
        (0.1 + 0.2, "0.30000000000000004"),
    ] {
        assert_eq!(float_repr(f), py, "{f:e}");
    }
}

#[test]
fn round_is_correct_and_ties_to_even() {
    assert_eq!(round_to(0.0625, 3), 0.062);
    assert_eq!(round_to(0.1875, 3), 0.188);
    assert_eq!(round_to(2.675, 2), 2.67);
    assert_eq!(round_to(1.0005, 3), 1.0);
    assert_eq!(round_int(612.5), Some(612));
    assert_eq!(round_int(613.5), Some(614));
    assert_eq!(round_int(0.6125 * 1000.0), Some(612));
}

#[test]
fn strings_escape_as_json_dumps() {
    let v = Value::List(vec![Value::str("a\"\\\n\u{1}\u{7f}é\u{1F697}")]);
    assert_eq!(
        dumps(&v, Style::COMPACT),
        r#"["a\"\\\n\u0001\u007f\u00e9\ud83d\ude97"]"#
    );
    assert_eq!(
        dumps(&v, Style::indented(false, false)),
        "[\n \"a\\\"\\\\\\n\\u0001\u{7f}é\u{1F697}\"\n]"
    );
    assert_eq!(
        dumps(
            &Value::dict([("b", Value::Int(1)), ("a", Value::Dict(vec![]))]),
            Style::indented(true, true)
        ),
        "{\n \"a\": {},\n \"b\": 1\n}"
    );
}

#[test]
fn loads_keeps_ints_and_the_last_duplicate() {
    let v = loads(r#"{"a": 1, "b": 1.0, "a": [2e0, -0, "🚗"]}"#).unwrap();
    assert_eq!(
        v,
        Value::dict([
            (
                "a",
                Value::List(vec![
                    Value::Float(2.0),
                    Value::Int(0),
                    Value::str("\u{1F697}")
                ])
            ),
            ("b", Value::Float(1.0))
        ])
    );
    assert!(loads("[1,]").is_err());
    assert!(loads("NaN").is_err());
    assert!(loads(r#""\ud800""#).is_err());
    assert!(loads(&"[".repeat(100)).is_err());
}
