use chrono::NaiveDateTime;
use image::DynamicImage;
use std::collections::HashMap;
use std::path::PathBuf;

pub const PREVIEW_EDGE: u32 = 512;

#[derive(Clone, Default)]
pub struct Feature {
    pub time: Option<NaiveDateTime>,
    pub hash: u64,
    pub colors: Option<std::sync::Arc<ColorSample>>,
}

// Untimed shots need a second check. A blank frame and a blue sky can
// have identical difference hashes. Keep only a small sample per preview.
pub struct ColorSample {
    size: [usize; 2],
    rgb: [[u8; 3]; 256],
}
impl ColorSample {
    pub fn new(image: &eframe::egui::ColorImage) -> Self {
        let rgb = std::array::from_fn(|i| {
            let x = (2 * (i % 16) + 1) * image.width() / 32;
            let y = (2 * (i / 16) + 1) * image.height() / 32;
            let pixel = image.pixels()[y * image.width() + x];
            [pixel.r(), pixel.g(), pixel.b()]
        });
        Self {
            size: image.resolution(),
            rgb,
        }
    }
    fn close(&self, other: &Self) -> bool {
        self.size == other.size
            && self
                .rgb
                .iter()
                .flatten()
                .zip(other.rgb.iter().flatten())
                .map(|(a, b)| u32::from(a.abs_diff(*b)))
                .sum::<u32>()
                <= 16 * 16 * 3 * 12
    }
}
pub fn similarity(image: &DynamicImage) -> u64 {
    let tiny = image
        .resize_exact(9, 8, image::imageops::FilterType::Triangle)
        .to_luma8();
    let mut hash = 0;
    for y in 0..8 {
        for x in 0..8 {
            hash = (hash << 1) | u64::from(tiny.get_pixel(x, y)[0] > tiny.get_pixel(x + 1, y)[0]);
        }
    }
    hash
}
/// Group in capture order, with a stricter visual fallback for untimed neighbors.
pub fn group(
    shots: &[crate::review::Shot],
    features: &HashMap<PathBuf, Feature>,
    window_ms: i64,
    distance: u32,
) -> HashMap<usize, u32> {
    group_features(
        shots.iter().enumerate().filter_map(|(i, s)| {
            let path = s.preview()?;
            Some((i, path, features.get(path)?))
        }),
        window_ms,
        distance,
    )
}

pub fn group_features<'a>(
    photos: impl Iterator<Item = (usize, &'a std::path::Path, &'a Feature)>,
    window_ms: i64,
    distance: u32,
) -> HashMap<usize, u32> {
    let photos: Vec<_> = photos.collect();
    let mut ordered: Vec<_> = photos
        .iter()
        .filter_map(|&(i, p, f)| Some((i, p, f, f.time?)))
        .collect();
    ordered.sort_by_key(|s| s.3);
    let mut groups = HashMap::new();
    let mut id = 0;
    let mut join = |a, b| {
        let group = *groups.entry(a).or_insert_with(|| {
            id += 1;
            id
        });
        groups.insert(b, group);
    };
    for pair in ordered.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.1.parent() == b.1.parent()
            && (b.3 - a.3).num_milliseconds() <= window_ms
            && (a.2.hash ^ b.2.hash).count_ones() <= distance
        {
            join(a.0, b.0);
        }
    }
    for pair in photos.windows(2) {
        let [(i, p, a), (j, q, b)] = [pair[0], pair[1]];
        if j == i + 1
            && p.parent() == q.parent()
            && a.time.is_none()
            && b.time.is_none()
            && (a.hash ^ b.hash).count_ones() <= distance
            && let (Some(left), Some(right)) = (&a.colors, &b.colors)
            && left.close(right)
        {
            join(i, j);
        }
    }
    groups
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouping_requires_time_similarity_and_same_folder() {
        use crate::review::{Asset, Decision, Kind, Shot};
        let time =
            NaiveDateTime::parse_from_str("2026:09:30 12:00:00", "%Y:%m:%d %H:%M:%S").unwrap();
        let mut features = HashMap::new();
        let shots = (0..4)
            .map(|i| {
                let path = PathBuf::from(format!("camera/{i}.jpg"));
                features.insert(
                    path.clone(),
                    Feature {
                        time: Some(time + chrono::Duration::seconds(if i < 3 { i } else { 10 })),
                        hash: if i == 2 { u64::MAX } else { 0 },
                        colors: None,
                    },
                );
                Shot {
                    duration_ms: None,
                    protected: false,
                    video_thumbnail: None,
                    id: i.to_string(),
                    name: i.to_string(),
                    assets: vec![Asset {
                        id: i.to_string(),
                        key: i.to_string(),
                        name: i.to_string(),
                        kind: Kind::Jpeg,
                        size: 1,
                        path: Some(path),
                        ai: None,
                        decision: Decision::Unreviewed,
                    }],
                }
            })
            .collect::<Vec<_>>();
        let groups = group(&shots, &features, 2000, 8);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[&0], groups[&1]);
        assert!(!groups.contains_key(&2));
        assert!(!groups.contains_key(&3));
    }
}
