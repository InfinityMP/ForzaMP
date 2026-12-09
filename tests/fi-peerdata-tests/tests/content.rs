//! `fi_peerdata::content` (OD-254 M2 S4): the vinyl group and tune bounds, synthetic inputs only.

use fi_peerdata::content::{
    LAYER_GROUP_LAYERS_MAX, MAX_LAYER_GROUP, TUNE_DEPTH_MAX, TUNE_JSON_MAX, TUNE_NODES_MAX,
    layer_group, layer_group_upload, tune, tune_tree,
};
use serde_json::{Value as Json, json};

/// A catalog car (the node suites' Supra) and a second one.
const CAR: i64 = 461;
const OTHER_CAR: i64 = 247;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn a_vinyl_group_is_bounded_by_size_layers_and_name() {
    assert!(layer_group(&[1], 0).is_ok());
    assert!(layer_group(&vec![0; MAX_LAYER_GROUP], LAYER_GROUP_LAYERS_MAX).is_ok());
    assert!(layer_group(&[], 1).is_err());
    assert!(layer_group(&vec![0; MAX_LAYER_GROUP + 1], 1).is_err());
    assert!(layer_group(&[1], -1).is_err());
    assert!(layer_group(&[1], LAYER_GROUP_LAYERS_MAX + 1).is_err());
    let up = |name: &str, layers: i64, data: &[u8]| json!({"name": name, "numberOfLayers": layers, "data": hex(data)});
    let flames = up("Flames", 4, &[1, 2, 3]);
    let g = layer_group_upload(&flames).unwrap().unwrap();
    assert_eq!(
        (g.name, g.number_of_layers, g.data),
        ("Flames", 4, vec![1, 2, 3])
    );
    assert_eq!(layer_group_upload(&up("Flames", 4, &[])), Ok(None));
    assert_eq!(
        layer_group_upload(&json!({"name": "x", "data": "zz"})),
        Ok(None)
    );
    assert!(layer_group_upload(&up("  ", 4, &[1])).is_err());
    assert!(layer_group_upload(&up("Big", 4, &vec![0; MAX_LAYER_GROUP + 1])).is_err());
    assert!(layer_group_upload(&up("Many", 40_000, &[1])).is_err());
}

fn parts() -> Json {
    json!({"base": {"m_TireBrand": 3, "m_WheelStyle": 7}, "m_CarParts": [11, 12, 13]})
}

fn tuning() -> Json {
    json!({"base": {"m_FrontDownforce": 1.5, "m_BrakeBias": 0.5}, "m_GearRatios": [3.25, 2.5]})
}

#[test]
fn a_tune_needs_a_catalog_car_and_bounded_structs() {
    assert!(tune(CAR, &parts(), &tuning()).is_ok());
    assert!(tune(OTHER_CAR, &parts(), &tuning()).is_ok());
    for car in [-1, 0, 1215, 40_000, 9_999_999] {
        assert!(tune(car, &parts(), &tuning()).is_err(), "car {car}");
    }
    // Not a struct, a null (an unrepresentable float), a huge number, a long string.
    for bad in [
        json!(1),
        json!([1, 2]),
        json!({"base": {"m_FrontDownforce": null}}),
        json!({"m": 1.0e12}),
        json!({"m": "x".repeat(300)}),
    ] {
        assert!(tune_tree(&bad).is_err(), "{bad}");
    }
    // Depth, value count and size.
    let mut deep = json!(1);
    for _ in 0..=TUNE_DEPTH_MAX {
        deep = json!({ "a": deep });
    }
    assert!(tune_tree(&deep).is_err());
    let wide = json!({ "a": vec![1; TUNE_NODES_MAX] });
    assert!(tune_tree(&wide).is_err());
    let long: serde_json::Map<String, Json> =
        (0..400).map(|i| (format!("{i:0>60}"), json!(1))).collect();
    assert!(serde_json::to_string(&long).unwrap().len() > TUNE_JSON_MAX);
    assert!(tune_tree(&Json::Object(long)).is_err());
}
