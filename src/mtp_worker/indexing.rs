//! Backend-independent grouping of scanned camera media into review shots.
use super::{PairingRule, RemoteAsset, RemoteShot, folder_set_key};
use std::collections::{BTreeMap, HashMap, HashSet};

/// One supported media object found below a selected source folder.
pub(super) struct ScannedMedia<H> {
    /// The selected source folder this object was found under.
    pub folder_id: String,
    /// Directory path relative to that source folder ("" for its top level).
    pub parent_path: String,
    pub stem: String,
    pub asset: RemoteAsset,
    pub handle: H,
}

/// Groups media into shots and assigns cache keys.
///
/// Files pair when their directory relative to their own source folder and
/// their pairing key match. Repeated stems in different subfolders of one
/// source stay separate, while a JPEG folder and a separate RAW folder pair.
/// Objects reachable from more than one selected folder are indexed once.
pub(super) fn group_shots<H>(
    device_id: &str,
    folder_ids: &[String],
    media: Vec<ScannedMedia<H>>,
    pairing: &PairingRule,
    nonce: &str,
) -> (Vec<RemoteShot>, HashMap<String, H>) {
    let session_key = folder_set_key(folder_ids);
    let mut seen = HashSet::new();
    let mut grouped = BTreeMap::<String, (String, Vec<RemoteAsset>)>::new();
    let mut handles = HashMap::new();
    for item in media {
        if !seen.insert(item.asset.object_id.clone()) {
            continue;
        }
        let mut asset = item.asset;
        // Keyed by the asset's own folder so decisions made in a single-folder
        // session carry over when that folder is later combined with others.
        asset.cache_key = super::staging::asset_key(device_id, &item.folder_id, &asset, nonce);
        handles.insert(asset.object_id.clone(), item.handle);
        let key = pairing.key(&item.stem).to_owned();
        grouped
            .entry(format!("{}\0{key}", item.parent_path))
            .or_insert_with(|| (key, Vec::new()))
            .1
            .push(asset);
    }
    let shots = grouped
        .into_iter()
        .map(|(group, (stem, mut assets))| {
            assets.sort_by(|left, right| {
                left.name
                    .cmp(&right.name)
                    .then(left.object_id.cmp(&right.object_id))
            });
            RemoteShot {
                id: blake3::hash(format!("{device_id}\0{session_key}\0{group}").as_bytes())
                    .to_hex()
                    .to_string(),
                stem,
                assets,
            }
        })
        .collect();
    (shots, handles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mtp_worker::{DEFAULT_PAIRING_PATTERN, MtpMediaKind, classify_media_name};

    fn media(folder: &str, parent: &str, name: &str, id: &str) -> ScannedMedia<()> {
        let (stem, kind) = classify_media_name(name).unwrap();
        ScannedMedia {
            folder_id: folder.into(),
            parent_path: parent.into(),
            stem,
            asset: RemoteAsset {
                object_id: id.into(),
                name: name.into(),
                kind,
                size: 1,
                preview_path: None,
                source_path: format!("{parent}/{name}"),
                modified: Some("stamp".into()),
                cache_key: String::new(),
                protected: false,
            },
            handle: (),
        }
    }

    #[test]
    fn separate_raw_folders_pair_by_relative_path_and_pairing_key() {
        let rule = PairingRule::new(DEFAULT_PAIRING_PATTERN).unwrap();
        let folders = ["camera".to_owned(), "raw".to_owned()];
        let (shots, handles) = group_shots(
            "phone",
            &folders,
            vec![
                media("camera", "", "PXL_1.RAW-01.COVER.jpg", "1"),
                media("raw", "", "PXL_1.RAW-02.ORIGINAL.dng", "2"),
                media("camera", "", "PXL_2.mp4", "3"),
                // Overlapping selections must not index an object twice.
                media("raw", "", "PXL_1.RAW-02.ORIGINAL.dng", "2"),
                // Same stem in a subfolder of one source stays separate.
                media("camera", "sub", "PXL_1.jpg", "4"),
            ],
            &rule,
            "nonce",
        );
        assert_eq!(handles.len(), 4);
        assert_eq!(shots.len(), 3);
        let pair = shots
            .iter()
            .find(|shot| shot.assets.len() == 2)
            .expect("JPEG and RAW paired across folders");
        assert_eq!(pair.stem, "PXL_1");
        assert_eq!(
            pair.assets.iter().map(|a| a.kind).collect::<Vec<_>>(),
            [MtpMediaKind::Jpeg, MtpMediaKind::Raw]
        );
        assert!(pair.assets.iter().all(|a| !a.cache_key.is_empty()));
    }

    #[test]
    fn single_folder_cache_keys_and_shot_ids_survive_adding_folders() {
        let rule = PairingRule::new(DEFAULT_PAIRING_PATTERN).unwrap();
        let (alone, _) = group_shots(
            "phone",
            &["camera".to_owned()],
            vec![media("camera", "", "a.jpg", "1")],
            &rule,
            "nonce",
        );
        let (combined, _) = group_shots(
            "phone",
            &["camera".to_owned(), "raw".to_owned()],
            vec![
                media("camera", "", "a.jpg", "1"),
                media("raw", "", "a.dng", "2"),
            ],
            &rule,
            "nonce",
        );
        let jpeg = combined[0]
            .assets
            .iter()
            .find(|asset| asset.object_id == "1")
            .unwrap();
        assert_eq!(alone[0].assets[0].cache_key, jpeg.cache_key);
        assert_eq!(folder_set_key(&["camera".to_owned()]), "camera");
        assert_eq!(
            folder_set_key(&["a".to_owned(), "b".to_owned()]),
            folder_set_key(&["b".to_owned(), "a".to_owned()])
        );
    }
}
