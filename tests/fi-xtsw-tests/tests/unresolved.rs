//! A schema whose type names a registration the extractor could not resolve (`?<address>`, as
//! FH3's real schema does for its tune parts) loads (OD-254 FH3, S-FH3-3 review): the methods that
//! never touch it encode and decode, a value of it fails with `UnknownType`, and a `?` reference
//! that is not in `unresolved_registrations` is still refused. Synthetic schemas only.

use fi_xtsw::{Schema, SchemaError, XtswError, decode_results, encode_results};
use serde_json::json;

const CLASS: &str = "Test.WebServices.Tune, Test.WebServices";

fn text(unresolved: &[&str]) -> String {
    json!({
        "services": {
            "Test.WebServices.Tune": {
                "className": CLASS,
                "methods": {
                    "Plain": { "params": null, "results": "Plain" },
                    "Parts": { "params": null, "results": "Parts" },
                }
            }
        },
        "types": {
            "Plain": { "kind": "struct", "fields": [{ "name": "id", "kind": "i32" }] },
            "Parts": { "kind": "struct", "fields": [
                { "name": "base", "kind": "struct", "type": "?0x100" },
            ]},
        },
        "unresolved_registrations": unresolved,
    })
    .to_string()
}

#[test]
fn an_unresolved_registration_loads_and_only_its_methods_fail() {
    let s = Schema::from_json(&text(&["0x100"])).unwrap();
    let bytes = encode_results(&s, CLASS, "Plain", &json!({"id": 7})).unwrap();
    assert_eq!(
        decode_results(&s, CLASS, "Plain", &bytes)
            .unwrap()
            .into_json(),
        json!({"id": 7})
    );
    let e = encode_results(&s, CLASS, "Parts", &json!({})).unwrap_err();
    assert!(matches!(e, XtswError::UnknownType { .. }), "{e:?}");
    // Not listed as unresolved: the schema is refused as before.
    let e = Schema::from_json(&text(&[])).unwrap_err();
    assert!(matches!(e, SchemaError::UnknownTypeRef { .. }), "{e:?}");
}
