//! The Storefront's other uploads (OD-254 M2 S4, DESIGN.md §5.5): vinyl groups
//! (`OnlineProfile.UpdateLiveryGroup`) and tunes (`OnlineProfile.UpdateCarSetup`,
//! `ContentVersioning.CreateVersionedTuneFromStructs`), checked before they are kept and later
//! handed to other players' games (`RetrieveVersionedLayerGroupById`, `RetrieveVersionedTuneById`).
//!
//! - **Vinyl group:** 1 to [`MAX_LAYER_GROUP`] bytes (the schema's `max_len` of
//!   `VersionedLayerGroupData.data`), a name, and a declared layer count of 0 to
//!   [`LAYER_GROUP_LAYERS_MAX`]. The bytes' own structure is not walked: the group's format is not
//!   reverse-engineered yet (VALIDATORS.md §5 question 5); the bounds are the ones the game's
//!   reader is known to rely on.
//! - **Tune:** a car of the catalog (`Data_Car.Id`, inside i16, not the placeholder car 1215, as a
//!   livery's: T-S2.md §8.12), and the decoded `installedParts` / `tuning` structs as bounded
//!   trees ([`tune_tree`]): objects and arrays only as deep as [`TUNE_DEPTH_MAX`], at most
//!   [`TUNE_NODES_MAX`] values, every number finite and within [`TUNE_NUMBER_MAX`], no string
//!   longer than [`TUNE_STRING_MAX`], at most [`TUNE_JSON_MAX`] bytes as JSON. The schema already
//!   fixes the structs' fields and array lengths (`CInstalledParts`, `CCarTuneDef`); these bounds
//!   hold what a stored row may carry whatever decoded it.

use super::{Refusal, refuse, unhex};
use serde_json::Value as Json;

/// The largest vinyl group (`VersionedLayerGroupData.data` `max_len`).
pub const MAX_LAYER_GROUP: usize = 262_144;

/// The most layers a vinyl group may declare (the design walk's node cap).
pub const LAYER_GROUP_LAYERS_MAX: i64 = super::LIVERY_NODES_MAX as i64;

/// The longest name kept of a library entry or version (production's `MAX_NAME_CHARS`).
pub const NAME_CHARS_MAX: usize = 64;

/// The deepest nesting of a tune's struct (`CCarTuneDef.base` is depth 2).
pub const TUNE_DEPTH_MAX: usize = 4;

/// The most values (objects, arrays and leaves) one tune struct may hold (`CCarTuneDef` has about
/// 90, `CInstalledParts` 46).
pub const TUNE_NODES_MAX: usize = 1024;

/// The largest number magnitude a tune may carry (real ratios, pressures and ids are far below).
pub const TUNE_NUMBER_MAX: f64 = 1.0e9;

/// The longest string a tune struct may carry (the structs hold none).
pub const TUNE_STRING_MAX: usize = 256;

/// The largest tune struct as JSON text, bytes.
pub const TUNE_JSON_MAX: usize = 16 * 1024;

/// What an `UpdateLiveryGroup` keeps, from [`layer_group_upload`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupUpload<'a> {
    /// The group's name as sent (the caller cleans and cuts it).
    pub name: &'a str,
    /// Its declared layer count.
    pub number_of_layers: i16,
    /// Its bytes, 1 to [`MAX_LAYER_GROUP`].
    pub data: Vec<u8>,
}

/// The vinyl group of an `UpdateLiveryGroup` (`{name, numberOfLayers, data, …}`) or its refusal;
/// `Ok(None)`: no bytes (absent, empty or not hex), acknowledged and nothing kept.
pub fn layer_group_upload(params: &Json) -> Result<Option<GroupUpload<'_>>, Refusal> {
    let data = params["data"].as_str().and_then(unhex).unwrap_or_default();
    if data.is_empty() {
        return Ok(None);
    }
    layer_group(&data, params["numberOfLayers"].as_i64().unwrap_or(-1))?;
    let name = params["name"].as_str().unwrap_or("");
    if name.trim().is_empty() {
        return Err(refuse("vinyl group name"));
    }
    Ok(Some(GroupUpload {
        name,
        number_of_layers: i16::try_from(params["numberOfLayers"].as_i64().unwrap_or(0))
            .unwrap_or(0),
        data,
    }))
}

/// The bounds of a vinyl group's bytes and declared layer count.
pub fn layer_group(data: &[u8], number_of_layers: i64) -> Result<(), Refusal> {
    if data.is_empty() || data.len() > MAX_LAYER_GROUP {
        return Err(refuse("a vinyl group holds 1 to 262144 bytes"));
    }
    if !(0..=LAYER_GROUP_LAYERS_MAX).contains(&number_of_layers) {
        return Err(refuse("vinyl group layer count"));
    }
    Ok(())
}

/// A car a tune may name: in the catalog, inside i16 and not the placeholder car 1215.
pub fn tune_car(car: i64) -> Result<(), Refusal> {
    let catalog = fi_gamedb::Catalog::try_fh2().map_err(|_| refuse("tune game data"))?;
    if i16::try_from(car).is_err()
        || car == fi_gamedb::gates::PLACEHOLDER_CAR
        || catalog.car(car).is_none()
    {
        return Err(refuse("tune car"));
    }
    Ok(())
}

/// The bounds of one decoded tune struct ([`self`]'s list).
pub fn tune_tree(v: &Json) -> Result<(), Refusal> {
    if !v.is_object() {
        return Err(refuse("tune struct"));
    }
    let mut nodes = 0usize;
    walk(v, 1, &mut nodes)?;
    let text = serde_json::to_string(v).map_err(|_| refuse("tune struct"))?;
    if text.len() > TUNE_JSON_MAX {
        return Err(refuse("tune size"));
    }
    Ok(())
}

fn walk(v: &Json, depth: usize, nodes: &mut usize) -> Result<(), Refusal> {
    *nodes += 1;
    if *nodes > TUNE_NODES_MAX {
        return Err(refuse("tune values"));
    }
    match v {
        Json::Object(map) => {
            if depth > TUNE_DEPTH_MAX {
                return Err(refuse("tune depth"));
            }
            map.iter().try_for_each(|(k, v)| {
                if k.chars().count() > TUNE_STRING_MAX {
                    return Err(refuse("tune field name"));
                }
                walk(v, depth + 1, nodes)
            })
        }
        Json::Array(items) => {
            if depth > TUNE_DEPTH_MAX {
                return Err(refuse("tune depth"));
            }
            items.iter().try_for_each(|v| walk(v, depth + 1, nodes))
        }
        Json::Number(n) => match n.as_f64() {
            Some(x) if x.is_finite() && x.abs() <= TUNE_NUMBER_MAX => Ok(()),
            _ => Err(refuse("tune number")),
        },
        Json::String(s) if s.chars().count() <= TUNE_STRING_MAX => Ok(()),
        Json::String(_) => Err(refuse("tune string")),
        Json::Bool(_) => Ok(()),
        // A float the decoder could not represent (NaN, forzamp) arrives as null.
        Json::Null => Err(refuse("tune number")),
    }
}

/// A whole tune: its car ([`tune_car`]) and both structs ([`tune_tree`]).
pub fn tune(car: i64, installed_parts: &Json, tuning: &Json) -> Result<(), Refusal> {
    tune_car(car)?;
    tune_tree(installed_parts)?;
    tune_tree(tuning)
}
