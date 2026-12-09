//! Forza Motorsport 5's schema of the game data (OD-206): it loads, FH2's stays what it was, and the
//! capacities the game's replies depend on are the ones RE read.

use fi_xtsw::{FH2_SCHEMA_FILE, Kind, Schema, decode_results, encode_results};

/// The game data's FH2 schema text (FI_GAME_DATA_DIR).
fn fh2_schema_json() -> String {
    fi_gamedata::dir().unwrap().read(FH2_SCHEMA_FILE).unwrap()
}
use serde_json::json;

#[test]
fn both_games_have_their_own_schema() {
    assert!(std::ptr::eq(
        Schema::for_game("fh2").unwrap(),
        Schema::fh2()
    ));
    assert!(std::ptr::eq(
        Schema::for_game("fm5").unwrap(),
        Schema::fm5()
    ));
    assert!(Schema::for_game("fh3").is_none());
    assert!(!fh2_schema_json().contains("Logon2"));
    assert!(
        Schema::fh2()
            .method("Forza.WebServices.User", "Logon2")
            .is_none()
    );
    assert!(
        Schema::fm5()
            .method("Forza.WebServices.User", "Logon2")
            .is_some()
    );
}

#[test]
fn logon2_has_the_capacities_of_the_game() {
    let s = Schema::fm5();
    let fields = &s.type_def("UserLogonResponse").unwrap().fields;
    let capacity = |name: &str| {
        fields
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("{name}"))
            .max_count
    };
    assert_eq!(capacity("permissions"), Some(256));
    assert_eq!(capacity("notificationCategories"), Some(6));
}

#[test]
fn an_empty_logon2_reply_round_trips_with_valid_dates() {
    let s = Schema::fm5();
    let (class, method) = ("Forza.WebServices.User", "Logon2");
    let bytes = encode_results(s, class, method, &json!({})).unwrap();
    let back = decode_results(s, class, method, &bytes)
        .unwrap()
        .into_json();
    assert_eq!(back["responseData"]["isProfileValid"], false);
    assert!(
        back["responseData"]["allCarDiscount"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|v| v.as_str())
            .all(fi_xtsw::valid_datetime)
    );
}

/// The extractor found no registration for these two (Thunderhead replies, not served): their
/// fields stay in the schema as kinds the codec refuses, never as an invented struct.
#[test]
fn the_two_unresolved_elements_are_refused() {
    let s = Schema::fm5();
    for (ty, field) in [
        ("ForzaLiveThunderheadGSDSRequest_Results", "gsiSets"),
        ("ForzaLiveThunderheadGetQosServers_Results", "qosServers"),
    ] {
        let elem = s
            .type_def(ty)
            .unwrap()
            .fields
            .iter()
            .find(|f| f.name == field)
            .and_then(|f| f.elem.as_ref())
            .unwrap();
        assert!(matches!(elem.kind, Kind::Unsupported(_)), "{ty}.{field}");
    }
}
