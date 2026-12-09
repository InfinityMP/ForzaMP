//! The game data's FH2 schema: it loads, its counts match the file, every method type resolves, the
//! types the xtsw reader cannot carry are exactly the Live / Thunderhead / Xbox Music ones, and
//! every other struct type round-trips its default value.

use std::collections::{BTreeSet, HashMap};

use fi_xtsw::{FH2_SCHEMA_FILE, Kind, Limits, Schema, XtswError, decode_params, decode_results};

/// The game data's FH2 schema text (FI_GAME_DATA_DIR).
fn fh2_schema_json() -> String {
    fi_gamedata::dir().unwrap().read(FH2_SCHEMA_FILE).unwrap()
}
use serde_json::json;

fn schema() -> &'static Schema {
    Schema::fh2()
}

/// Types reachable from `ty` (itself included).
fn reachable<'s>(s: &'s Schema, ty: &'s str, seen: &mut BTreeSet<&'s str>) {
    if !seen.insert(ty) {
        return;
    }
    for f in &s.type_def(ty).expect("resolved").fields {
        let next =
            f.ty.as_deref()
                .or_else(|| f.elem.as_ref().and_then(|e| e.ty.as_deref()));
        if let Some(next) = next {
            reachable(s, next, seen);
        }
    }
}

fn has_unsupported(s: &Schema, ty: &str) -> bool {
    let mut seen = BTreeSet::new();
    reachable(s, ty, &mut seen);
    seen.iter().any(|t| {
        s.type_def(t).expect("resolved").fields.iter().any(|f| {
            matches!(f.kind, Kind::Unsupported(_))
                || f.elem
                    .as_ref()
                    .is_some_and(|e| matches!(e.kind, Kind::Unsupported(_)))
        })
    })
}

#[test]
fn counts_match_the_file() {
    let s = schema();
    let raw: serde_json::Value = serde_json::from_str(&fh2_schema_json()).unwrap();
    assert_eq!(s.source(), Some("forza_durango_release_final.exe"));
    assert_eq!(s.kinds().len(), 16);
    assert_eq!(s.services().count(), 30);
    assert_eq!(
        s.services().count(),
        raw["services"].as_object().unwrap().len()
    );
    assert_eq!(
        s.services()
            .map(|(_, svc)| svc.methods.len())
            .sum::<usize>(),
        201
    );
    assert_eq!(s.types().count(), 571);
    assert_eq!(s.types().count(), raw["types"].as_object().unwrap().len());
    assert_eq!(s.unresolved_registrations().len(), 7);
    assert_eq!(s.unmatched_stubs().len(), 1);
    assert_eq!(
        s.unmatched_stubs()[0].class,
        "Forza.WebServices.LiveMatch, Forza.WebServices"
    );
    let methods = || s.services().flat_map(|(_, svc)| svc.methods.values());
    assert_eq!(methods().filter(|m| m.params.is_none()).count(), 29);
    assert_eq!(methods().filter(|m| m.results.is_none()).count(), 66);
    // every kind of the table parses to a supported kind
    for name in s.kinds().values() {
        assert!(
            !matches!(Kind::from(name.clone()), Kind::Unsupported(_)),
            "{name}"
        );
    }
}

#[test]
fn every_method_type_resolves_to_a_struct() {
    let s = schema();
    for (class, svc) in s.services() {
        assert!(svc.class_name.starts_with(class), "{class}");
        for (name, m) in &svc.methods {
            for ty in [&m.params, &m.results].into_iter().flatten() {
                let def = s
                    .type_def(ty)
                    .unwrap_or_else(|| panic!("{class}.{name}: {ty}"));
                assert_eq!(def.kind, Kind::Struct, "{class}.{name}: {ty}");
            }
        }
    }
}

#[test]
fn unsupported_kinds_are_only_in_live_thunderhead_and_music_methods() {
    let s = schema();
    let mut types = BTreeSet::new();
    let mut classes = BTreeSet::new();
    let mut methods = 0;
    for (class, svc) in s.services() {
        for m in svc.methods.values() {
            let hit: Vec<&String> = [&m.params, &m.results]
                .into_iter()
                .flatten()
                .filter(|ty| has_unsupported(s, ty))
                .collect();
            if !hit.is_empty() {
                methods += 1;
                classes.insert(class);
                types.extend(hit);
            }
        }
    }
    assert_eq!(types.len(), 23, "{types:?}");
    assert_eq!(
        classes.into_iter().collect::<Vec<_>>(),
        [
            "Forza.WebServices.LiveMarketplace",
            "Forza.WebServices.LiveMatch",
            "Forza.WebServices.LiveServices",
            "Forza.WebServices.LiveThunderhead",
            "Forza.WebServices.XboxMusic",
        ]
    );
    // the game reaches these services through Xbox Live JSON hosts instead (SER-M3 port map §1.2)
    assert_eq!(methods, 21);
}

#[test]
fn primitive_named_registrations_are_refused() {
    let s = schema();
    let names = [
        "GUID",
        "Int64",
        "UInt64",
        "bool",
        "byte",
        "float",
        "unsigned int",
        "unsigned short",
    ];
    let mut non_struct: Vec<&str> = s
        .types()
        .filter(|(_, d)| d.kind != Kind::Struct)
        .map(|(n, _)| n)
        .collect();
    non_struct.sort_unstable();
    let mut expected = names.to_vec();
    expected.sort_unstable();
    assert_eq!(non_struct, expected);
    for name in names {
        assert_eq!(
            s.decode(name, &[0; 16], &Limits::RESULTS),
            Err(XtswError::NotAStruct { ty: name.into() })
        );
        assert!(matches!(
            s.encode(name, &json!({}), &Limits::RESULTS),
            Err(XtswError::NotAStruct { .. })
        ));
    }
}

#[test]
fn method_lookup_accepts_the_header_form() {
    let s = schema();
    let plain = s.method("Forza.WebServices.User", "Logon").unwrap();
    let header = s
        .method("Forza.WebServices.User, Forza.WebServices", "Logon")
        .unwrap();
    assert_eq!(plain.params.as_deref(), Some("ForzaUserLogon_Parameters"));
    assert_eq!(header.params, plain.params);
    assert_eq!(header.results.as_deref(), Some("ForzaUserLogon_Results"));
    // Xls.WebServices.User is another class with other methods
    assert!(s.method("Xls.WebServices.User", "GetUserData").is_some());
    assert!(s.method("Xls.WebServices.User", "Logon").is_none());
    assert_eq!(
        decode_params(s, "Forza.WebServices.Nope", "Logon", &[]),
        Err(XtswError::UnknownMethod {
            class: "Forza.WebServices.Nope".into(),
            method: "Logon".into()
        })
    );
    assert!(matches!(
        decode_results(s, "Forza.WebServices.User", "Nope", &[]),
        Err(XtswError::UnknownMethod { .. })
    ));
}

/// Every struct type the reader can carry encodes its JSON default (`null`: zeros, empty strings
/// and arrays, the default datetime) and decodes back to the same bytes, in both directions'
/// limits.
#[test]
fn every_supported_struct_round_trips_its_default() {
    let s = schema();
    let mut checked = 0;
    let mut sizes = HashMap::new();
    for (name, def) in s.types() {
        if def.kind != Kind::Struct || has_unsupported(s, name) {
            continue;
        }
        for limits in [Limits::RESULTS, Limits::PARAMS] {
            let bytes = s
                .encode(name, &serde_json::Value::Null, &limits)
                .unwrap_or_else(|e| panic!("{e}"));
            let value = s
                .decode(name, &bytes, &limits)
                .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(s.encode(name, &value, &limits).unwrap(), bytes, "{name}");
            assert_eq!(
                s.encode(name, &value.to_json(), &limits).unwrap(),
                bytes,
                "{name}"
            );
            sizes.insert(name, bytes.len());
        }
        checked += 1;
    }
    let unsupported = s
        .types()
        .filter(|(n, d)| d.kind == Kind::Struct && has_unsupported(s, n))
        .count();
    assert_eq!(checked + unsupported + 8, 571);
    // a fixed-size probe: ForzaUserLogon_Results with every field at its default
    assert!(sizes["ForzaUserLogon_Results"] > 0);
}

#[test]
fn custom_schema_with_a_dangling_reference_is_refused() {
    let bad = r#"{"services": {"A.B": {"className": "A.B, A", "methods": {"M": {"params": "Missing", "results": null}}}}, "types": {}}"#;
    let err = Schema::from_json(bad).unwrap_err().to_string();
    assert_eq!(err, "A.B.M: references unknown type Missing");
    let bad = r#"{"services": {}, "types": {"T": {"kind": "struct", "fields": [{"name": "a", "kind": "array"}]}}}"#;
    assert_eq!(
        Schema::from_json(bad).unwrap_err().to_string(),
        "T.a: array without element"
    );
    let bad = r#"{"services": {}, "types": {"T": {"kind": "struct", "fields": [{"name": "s", "kind": "struct", "type": "U"}]}}}"#;
    assert_eq!(
        Schema::from_json(bad).unwrap_err().to_string(),
        "T.s: references unknown type U"
    );
    assert!(Schema::from_json("[]").is_err());
}
