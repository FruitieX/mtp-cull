use super::{BATCH, Changes, Decision, Event, Options, Policy, Rating};
use crate::{
    bursts,
    image_cache::{self, Key},
};
use color_eyre::eyre::{Result, ensure, eyre};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

#[derive(Debug, PartialEq, Deserialize)]
pub(super) struct Assessment {
    #[serde(flatten)]
    pub rating: Rating,
}

type Photo = (usize, PathBuf);

fn groups(
    photos: &[Photo],
    one_burst: bool,
    (window, distance): (i64, u32),
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Result<Vec<(bool, Vec<usize>)>> {
    if one_burst || photos.len() < 2 {
        return Ok(vec![(photos.len() > 1, (0..photos.len()).collect())]);
    }
    // The reel cache may contain only the current viewport. Compute small
    // features independently so offscreen members participate too.
    let mut features = Vec::with_capacity(photos.len());
    for (i, (_, path)) in photos.iter().enumerate() {
        ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        let picture = image_cache::decode(&Key::fit(path.clone(), bursts::PREVIEW_EDGE))
            .map_err(|_| eyre!("Could not decode JPEG for burst detection."))?;
        features.push(picture.feature);
        if i % 5 == 0 {
            progress(i + 1);
        }
    }
    let ids = bursts::group_features(
        photos
            .iter()
            .enumerate()
            .map(|(i, (_, p))| (i, p.as_path(), &features[i])),
        window,
        distance,
    );
    let mut bursts = BTreeMap::<u32, Vec<usize>>::new();
    let mut singles = Vec::new();
    for i in 0..photos.len() {
        if let Some(id) = ids.get(&i) {
            bursts.entry(*id).or_default().push(i);
        } else {
            singles.push(i);
        }
    }
    let mut groups: Vec<_> = bursts.into_values().map(|group| (true, group)).collect();
    if !singles.is_empty() {
        groups.push((false, singles));
    }
    Ok(groups)
}

// Positions refer to the immutable selection, never the transient order of
// the finalists. Only explicit Reject ratings survive elimination.
fn compare(
    mut candidates: Vec<usize>,
    policy: Policy,
    mut ask: impl FnMut(&[usize], usize) -> Result<Vec<Assessment>>,
) -> Result<Changes> {
    let mut result = Vec::new();
    let limit = if policy == Policy::Best { 1 } else { 3 };
    loop {
        let final_round = candidates.len() <= BATCH;
        let mut next = Vec::new();
        for batch in candidates.chunks(BATCH) {
            if !final_round && batch.len() <= limit {
                next.extend_from_slice(batch);
                continue;
            }
            let ratings = ask(batch, result.len())?;
            ensure!(
                ratings.len() == batch.len()
                    && ratings
                        .iter()
                        .all(|r| r.rating.quality.is_some_and(|q| q <= 100)),
                "Expected a quality score from 0 to 100 for every burst frame."
            );
            let mut ranked: Vec<_> = batch.iter().copied().zip(ratings).collect();
            // Prefer the model's actual picks, then use photographic quality
            // to break ties and fill the shortlist, never confidence.
            ranked.sort_by_key(|(_, r)| {
                std::cmp::Reverse((
                    r.rating.decision == Decision::Keep,
                    r.rating.decision != Decision::Reject,
                    r.rating.quality,
                ))
            });
            for (rank, (position, assessment)) in ranked.into_iter().enumerate() {
                if !final_round && rank < limit {
                    next.push(position);
                } else {
                    let mut rating = assessment.rating;
                    // Never promote an eliminated finalist when the slider moves.
                    if rating.decision == Decision::Keep
                        && (!final_round || rank >= limit || policy == Policy::RejectOnly)
                    {
                        rating.decision = Decision::Unreviewed;
                        rating.reason = Some(
                            format!(
                                "Outside the burst pick limit. {}",
                                rating.reason.as_deref().unwrap_or_default()
                            )
                            .trim_end()
                            .into(),
                        );
                    }
                    result.push((position, rating));
                }
            }
        }
        if final_round {
            return Ok(result);
        }
        next.sort_unstable();
        candidates = next;
    }
}

pub(super) fn cull(
    photos: &[Photo],
    options: Options,
    grouping: super::Grouping,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<Event>,
    mut ask: impl FnMut(&[usize], bool) -> Result<Vec<Assessment>>,
) -> Result<Changes> {
    let mut changes = Vec::new();
    let mut done = 0;
    let mut requests = 0;
    let groups = groups(photos, options.one_burst, grouping.limits, cancel, |n| {
        let _ = tx.send(Event::Phase(format!(
            "Finding bursts · {n} of {} previews",
            photos.len()
        )));
    })?;
    for (burst, mut group) in groups {
        // Do not crown a winner while the camera could still deliver more
        // frames from the trailing burst. Carry its members into the next job.
        if grouping.more_coming && group.last() == Some(&(photos.len() - 1)) {
            if burst {
                continue;
            }
            group.pop();
        }
        let size = group.len();
        let checkpoint = |slice: &[(usize, Rating)]| {
            tx.send(Event::Scored(
                slice
                    .iter()
                    .map(|(i, r)| (photos[*i].0, r.clone()))
                    .collect(),
            ))
        };

        if burst {
            let results = compare(group, options.policy, |batch, completed| {
                tx.send(Event::Progress(done + completed))?;
                requests += 1;
                tx.send(Event::Phase(format!(
                    "Comparing {size}-shot burst · request {requests}"
                )))?;
                ask(batch, true)
            })?;
            checkpoint(&results)?;
            changes.extend(results);
            done += size;
            tx.send(Event::Progress(done))?;
        } else {
            for batch in group.chunks(BATCH) {
                requests += 1;
                tx.send(Event::Phase(format!(
                    "Reviewing individual photos · request {requests}"
                )))?;
                for (&position, assessment) in batch.iter().zip(ask(batch, false)?) {
                    changes.push((position, assessment.rating));
                }
                checkpoint(&changes[done..])?;
                done += batch.len();
                tx.send(Event::Progress(done))?;
            }
        }
    }
    changes.sort_by_key(|(position, _)| *position);
    for (position, _) in &mut changes {
        *position = photos[*position].0;
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scored(decision: Decision, quality: u8) -> Assessment {
        Assessment {
            rating: Rating {
                decision,
                confidence: 100 - quality,
                reason: None,
                quality: Some(quality),
                indicators: None,
            },
        }
    }

    #[test]
    fn untimed_near_duplicates_group_but_color_changes_split_them() {
        let dir = tempfile::tempdir().unwrap();
        let photos: Vec<_> = [0, 1, 2, 200, 201, 60]
            .into_iter()
            .enumerate()
            .map(|(i, value)| {
                let path = dir.path().join(format!("{i}.jpg"));
                image::RgbImage::from_pixel(32, 32, image::Rgb([value, 0, 0]))
                    .save(&path)
                    .unwrap();
                (i, path)
            })
            .collect();
        let groups = groups(&photos, false, (2000, 8), &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(
            groups,
            [(true, vec![0, 1, 2]), (true, vec![3, 4]), (false, vec![5])]
        );
        let (tx, _rx) = mpsc::channel();
        let results = cull(
            &photos[..5],
            Options::default(),
            super::super::Grouping {
                limits: (2000, 8),
                more_coming: true,
            },
            &AtomicBool::new(false),
            &tx,
            |batch, _| Ok(batch.iter().map(|_| scored(Decision::Reject, 20)).collect()),
        )
        .unwrap();
        let mut indices: Vec<_> = results.iter().map(|r| r.0).collect();
        indices.sort();
        assert_eq!(
            indices,
            [0, 1, 2],
            "the trailing burst still needs its remaining frames"
        );
    }

    #[test]
    fn best_of_thirty_compares_winners_and_discards_provisional_picks() {
        let mut rounds = vec![];
        let changes = compare((0..30).collect(), Policy::Best, |batch, _| {
            rounds.push(batch.to_vec());
            Ok(batch
                .iter()
                .map(|&i| {
                    scored(
                        if i == *batch.last().unwrap() {
                            Decision::Keep
                        } else {
                            Decision::Reject
                        },
                        i as u8,
                    )
                })
                .collect())
        })
        .unwrap();
        assert_eq!(rounds.last().unwrap(), &[5, 11, 17, 23, 29]);
        assert_eq!(changes.len(), 30);
        assert_eq!(
            changes
                .iter()
                .filter(|(_, r)| r.decision == Decision::Keep)
                .map(|(i, _)| *i)
                .collect::<Vec<_>>(),
            [29]
        );
    }

    #[test]
    fn repeated_rounds_cap_overpicks_and_preserve_selection_indices() {
        for policy in [Policy::Adaptive, Policy::Best, Policy::Few] {
            let photos: Vec<_> = (0..41).map(|i| (10 + 2 * i, PathBuf::new())).collect();
            let (tx, _rx) = mpsc::channel();
            let result = cull(
                &photos,
                Options {
                    one_burst: true,
                    policy,
                    ..Default::default()
                },
                super::super::Grouping {
                    limits: (2000, 8),
                    more_coming: false,
                },
                &AtomicBool::new(false),
                &tx,
                |batch, burst| {
                    assert!(burst && batch.len() <= BATCH);
                    Ok(batch
                        .iter()
                        .map(|i| scored(Decision::Keep, *i as u8))
                        .collect())
                },
            )
            .unwrap();
            assert_eq!(result.len(), 41);
            assert!(
                result
                    .iter()
                    .filter(|(_, r)| r.decision == Decision::Unreviewed)
                    .all(|(_, r)| r.reason.as_deref() == Some("Outside the burst pick limit."))
            );
            let indices: Vec<_> = result
                .iter()
                .filter(|(_, r)| r.decision == Decision::Keep)
                .map(|(i, _)| *i)
                .collect();
            if policy == Policy::Best {
                assert_eq!(indices, [90]);
            } else {
                assert_eq!(indices, [86, 88, 90]);
            }
        }
    }

    #[test]
    fn reject_only_leaves_finalists_and_close_alternatives_unreviewed() {
        let result = compare((0..13).collect(), Policy::RejectOnly, |batch, _| {
            Ok(batch
                .iter()
                .map(|&i| {
                    scored(
                        if i == 0 {
                            Decision::Reject
                        } else {
                            Decision::Unreviewed
                        },
                        i as u8,
                    )
                })
                .collect())
        })
        .unwrap();
        assert_eq!(result.len(), 13);
        for (index, rating) in result {
            assert_eq!(
                rating.decision,
                if index == 0 {
                    Decision::Reject
                } else {
                    Decision::Unreviewed
                }
            );
        }
    }

    #[test]
    fn missing_quality_fails_the_pass() {
        assert!(
            compare(vec![0, 1], Policy::Best, |_, _| Ok(vec![
                scored(Decision::Reject, 5),
                {
                    let mut a = scored(Decision::Keep, 95);
                    a.rating.quality = None;
                    a
                }
            ]))
            .is_err()
        );
    }
}
