//! An integer id where the schema says guid (OD-254 FH3, S-FH3-3): FH3's UserData `clubId` is a
//! guid where FH2's is an i32, and one builder writes both. The schema's type decides: an i32
//! field takes the number as before (same bytes); a guid field of a schema
//! `with_integer_guids` (FH3's) the id in Data1 (big-endian), the rest zero, 0 the nil guid; a
//! guid field of any other schema (FH2's, FM5's) refuses the integer, as before. The decode
//! direction (S-FH3-6, FH3's club ids in requests): `Schema::id_in_guid` reads Data1 back only in
//! such a schema and only when every other byte is zero; a hostile guid is no id, never truncated.
//! Synthetic schemas of the two shapes only.

use fi_xtsw::{
    MAX_GUID_TEXT, XtswError, decode_results, encode_results, guid_of_id, guid_of_text,
    guid_string, id_of_guid,
};
use serde_json::json;

const CLASS: &str = "Test.WebServices.User, Test.WebServices";

/// The same reply in two shapes: `clubId` an i32 (FH2's) or a guid (FH3's).
fn schema(club_kind: &str) -> fi_xtsw::Schema {
    let text = json!({
        "services": {
            "Test.WebServices.User": {
                "className": CLASS,
                "methods": { "GetUserData": { "params": null, "results": "Card_Results" } }
            }
        },
        "types": {
            "UserData": { "kind": "struct", "fields": [
                { "name": "qwXuid", "kind": "u64" },
                { "name": "clubId", "kind": club_kind },
                { "name": "clubTag", "kind": "string" },
            ]},
            "Card_Results": { "kind": "struct", "fields": [
                { "name": "userData", "kind": "struct", "type": "UserData" },
                { "name": "others", "kind": "array", "elem": { "kind": "guid" }, "max_count": 4 },
            ]},
        }
    })
    .to_string();
    fi_xtsw::Schema::from_json(&text).unwrap()
}

#[test]
fn a_guid_field_takes_an_integer_id_in_data1_and_an_i32_field_is_unchanged() {
    let reply = json!({
        "userData": { "qwXuid": 7u64, "clubId": 42, "clubTag": "ABC" },
        "others": [0, 1, -1, "0000002a-0000-0000-0000-000000000000"],
    });
    // FH2's shape: the i32 bytes as before.
    let fh2 = schema("i32");
    let fh2_reply = json!({ "userData": reply["userData"].clone() });
    let bytes = encode_results(&fh2, CLASS, "GetUserData", &fh2_reply).unwrap();
    let mut expected = 7u64.to_be_bytes().to_vec();
    expected.extend_from_slice(&42i32.to_be_bytes());
    expected.extend_from_slice(&3u32.to_be_bytes());
    expected.extend_from_slice(b"ABC");
    assert_eq!(&bytes[..expected.len()], expected.as_slice());
    let back = decode_results(&fh2, CLASS, "GetUserData", &bytes)
        .unwrap()
        .into_json();
    assert_eq!(back["userData"]["clubId"], 42);
    // FH3's shape: the same JSON writes the id in Data1, the rest zero.
    let fh3 = schema("guid").with_integer_guids();
    assert!(fh3.integer_guids() && !fh2.integer_guids());
    let bytes = encode_results(&fh3, CLASS, "GetUserData", &reply).unwrap();
    let mut expected = 7u64.to_be_bytes().to_vec();
    expected.extend_from_slice(&[0, 0, 0, 42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&bytes[..expected.len()], expected.as_slice());
    let back = decode_results(&fh3, CLASS, "GetUserData", &bytes)
        .unwrap()
        .into_json();
    assert_eq!(
        back["userData"]["clubId"],
        "0000002a-0000-0000-0000-000000000000"
    );
    assert_eq!(
        back["others"],
        json!([
            "00000000-0000-0000-0000-000000000000",
            "00000001-0000-0000-0000-000000000000",
            "ffffffff-0000-0000-0000-000000000000",
            "0000002a-0000-0000-0000-000000000000",
        ])
    );
    // The helpers are each other's inverse; a guid with more than Data1 set is no id.
    for id in [0u32, 1, 42, u32::MAX] {
        assert_eq!(id_of_guid(&guid_of_id(id)), Some(id));
    }
    assert_eq!(
        guid_string(&guid_of_id(42)),
        "0000002a-0000-0000-0000-000000000000"
    );
    let mut g = guid_of_id(42);
    g[15] = 1;
    assert_eq!(id_of_guid(&g), None);
}

#[test]
fn a_guid_id_out_of_the_32_bit_range_or_not_an_integer_is_refused() {
    let fh3 = schema("guid").with_integer_guids();
    for bad in [json!(1u64 << 32), json!(-(1i64 << 31) - 1), json!(1.5)] {
        let reply = json!({ "userData": { "clubId": bad } });
        let e = encode_results(&fh3, CLASS, "GetUserData", &reply).unwrap_err();
        assert!(matches!(e, XtswError::InvalidValue { .. }), "{bad}: {e:?}");
    }
    let reply = json!({ "userData": { "clubId": true } });
    let e = encode_results(&fh3, CLASS, "GetUserData", &reply).unwrap_err();
    assert!(matches!(e, XtswError::TypeMismatch { .. }), "{e:?}");
}

#[test]
fn a_schema_without_integer_guids_refuses_an_integer_in_a_guid_field() {
    // FH2's and FM5's schemas: an integer where the schema says guid fails loudly (a builder bug),
    // in a struct field and in an array; a guid string still encodes.
    let plain = schema("guid");
    assert!(!plain.integer_guids());
    for reply in [
        json!({ "userData": { "clubId": 42 } }),
        json!({ "userData": { "clubId": 0 } }),
        json!({ "others": [1] }),
    ] {
        let e = encode_results(&plain, CLASS, "GetUserData", &reply).unwrap_err();
        assert!(
            matches!(
                e,
                XtswError::TypeMismatch {
                    expected: "guid string",
                    ..
                }
            ),
            "{reply}: {e:?}"
        );
    }
    let ok = json!({ "userData": { "clubId": "0000002a-0000-0000-0000-000000000000" } });
    encode_results(&plain, CLASS, "GetUserData", &ok).unwrap();
}

#[test]
fn a_request_guid_reads_back_as_its_id_only_in_a_schema_with_integer_guids() {
    let fh3 = schema("guid").with_integer_guids();
    let fh2 = schema("guid");
    // Every id the reply side writes reads back, through the decoded text, as the same i32.
    for id in [0i32, 1, 42, 0x7fff_ffff, -1, i32::MIN] {
        let guid = guid_of_id(id.cast_unsigned());
        let text = guid_string(&guid);
        assert_eq!(guid_of_text(&text), Some(guid));
        assert_eq!(
            fh3.id_in_guid(&text).map(u32::cast_signed),
            Some(id),
            "{text}"
        );
        // The same text in a schema without integer guids is no id.
        assert_eq!(fh2.id_in_guid(&text), None);
    }
    // Through the codec: a reply's integer, decoded, is the text the game sends back.
    let reply = json!({ "userData": { "clubId": 42 } });
    let bytes = encode_results(&fh3, CLASS, "GetUserData", &reply).unwrap();
    let back = decode_results(&fh3, CLASS, "GetUserData", &bytes)
        .unwrap()
        .into_json();
    assert_eq!(
        fh3.id_in_guid(back["userData"]["clubId"].as_str().unwrap()),
        Some(42)
    );
    // Braces, upper case and no dashes read as the same guid.
    assert_eq!(
        fh3.id_in_guid("{0000002A-0000-0000-0000-000000000000}"),
        Some(42)
    );
    assert_eq!(fh3.id_in_guid("0000002a000000000000000000000000"), Some(42));
}

#[test]
fn a_hostile_request_guid_is_no_id_and_never_truncated_to_data1() {
    let fh3 = schema("guid").with_integer_guids();
    // Data1 names id 42, but another byte is set: no id (not 42).
    for text in [
        "0000002a-0000-0000-0000-000000000001",
        "0000002a-0001-0000-0000-000000000000",
        "0000002a-0000-0000-8000-000000000000",
        "ffffffff-ffff-ffff-ffff-ffffffffffff",
    ] {
        assert_eq!(fh3.id_in_guid(text), None, "{text}");
        assert!(guid_of_text(text).is_some());
    }
    // Not a guid at all: too short, too long, odd digits, not hex, empty, oversized; whitespace,
    // dashes outside the 8-4-4-4-12 positions, a second or a lone brace.
    for text in [
        " 0000002a-0000-0000-0000-000000000000",
        "0000002a-0000-0000-0000-000000000000 ",
        "0000002a-00000000-0000-0000-00000000",
        "0000002a-0000-0000-0000000000000000-",
        "-0000002a00000000000000000000000000",
        "{{0000002a-0000-0000-0000-000000000000}}",
        "{0000002a-0000-0000-0000-000000000000",
        "0000002a-0000-0000-0000-000000000000}",
        "0000002a 0000 0000 0000 000000000000",
    ] {
        assert_eq!(guid_of_text(text), None, "{text}");
    }
    assert!(guid_of_text("{0000002a000000000000000000000000}").is_some());
    // Not a guid at all: too short, too long, odd digits, not hex, empty, oversized.
    let long = format!("{}{}", "0".repeat(MAX_GUID_TEXT), "2a");
    let huge = "0".repeat(1 << 20);
    for text in [
        "",
        "2a",
        "0000002a-0000-0000-0000-00000000000",
        "0000002a-0000-0000-0000-0000000000000",
        "0000002a-0000-0000-0000-00000000000000",
        "0000002g-0000-0000-0000-000000000000",
        "42",
        long.as_str(),
        huge.as_str(),
    ] {
        assert_eq!(guid_of_text(text), None, "{}", text.len());
        assert_eq!(fh3.id_in_guid(text), None);
    }
}
