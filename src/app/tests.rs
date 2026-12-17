use super::*;
#[test]
fn selecting_a_burst_respects_filters_and_never_changes_decisions() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.command(Command::Bursts);
    assert!(app.draft_settings.group_bursts);
    app.reel_selection.single(1);
    app.command(Command::Keep);
    app.command(Command::FilterUnreviewed);
    app.burst_groups = [(0, 1), (1, 1), (2, 2)].into_iter().collect();
    app.select_burst(0);
    assert_eq!(app.reel_selection.indices, [0].into_iter().collect());
    app.command(Command::FilterAll);
    app.select_burst(1);
    assert_eq!(app.reel_selection.indices, [0, 1].into_iter().collect());
    assert_eq!(app.selected, 1);
    app.command(Command::Bursts);
    assert!(app.burst_groups.is_empty());
    assert_eq!(app.reel_selection.indices.len(), 2);
    let shots = &app.session.as_ref().unwrap().shots;
    assert_eq!(shots[0].decision(Kind::Jpeg, true), Decision::Unreviewed);
    assert_eq!(shots[1].decision(Kind::Jpeg, true), Decision::Keep);
}

#[test]
fn grid_rows_follow_filtered_order_and_stop_at_boundaries() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.visible = vec![10, 12, 14, 16, 18, 20, 22];
    app.settings.reel_grid = true;
    app.reel_layout = Some((3, egui::vec2(100.0, 100.0)));
    app.selected = 12;
    app.command(Command::RowUp);
    assert_eq!(app.selected, 12, "top row must stay in its column");
    app.command(Command::RowDown);
    assert_eq!(app.selected, 18);
    assert_eq!(app.reel_selection.indices, [18].into_iter().collect());
    assert!(app.reel_follow);
    app.command(Command::RowDown);
    assert_eq!(app.selected, 22, "incomplete last row uses its last photo");
    app.command(Command::RowDown);
    assert_eq!(app.selected, 22);
    app.command(Command::RowUp);
    assert_eq!(app.selected, 16);
    app.settings.reel_grid = false;
    app.command(Command::RowUp);
    assert_eq!(app.selected, 14, "a single row moves by one photo");
    app.visible.clear();
    app.command(Command::RowDown);
    assert_eq!(app.selected, 14);
}
#[test]
fn review_presets_reuse_roots_without_changing_dates_sources_or_decisions() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.command(Command::Keep);
    let before = app.session.as_ref().unwrap().selected_ids(&app.settings);
    app.date = "2026-09-15".into();
    let preset = ImportPreset {
        pictures_path: "P:/Photographer".into(),
        raw_path: "Z:/Camera/RAW".into(),
        videos_path: "V:/Photographer".into(),
        album_name: "Holiday".into(),
        date: "2020-01-01".into(),
        device: "Different camera".into(),
        ..Default::default()
    };
    app.apply_review_destinations(&preset);
    assert_eq!(app.settings.picture_root, preset.pictures_path);
    assert_eq!(app.settings.raw_root, preset.raw_path);
    assert_eq!(app.settings.video_root, preset.videos_path);
    assert_eq!(app.date, "2026-09-15");
    assert_eq!(
        app.session.as_ref().unwrap().selected_ids(&app.settings),
        before
    );
    assert!(matches!(
        app.session.as_ref().unwrap().source,
        Source::Local { .. }
    ));
    let paths = app.destinations().unwrap();
    assert_eq!(paths.album_name.as_deref(), Some("Holiday"));
    app.session.as_mut().unwrap().source = Source::Mtp {
        device: "device-id".into(),
        folders: vec!["folder-id".into(), "raw-id".into()],
    };
    app.settings.recent_sources = vec![RecentSource::Camera {
        device_id: "device-id".into(),
        device_name: "X-T5".into(),
        folder_id: "folder-id".into(),
        folder_path: "SD Card/DCIM".into(),
        extra_folder_paths: vec!["SD Card/RAW".into()],
    }];
    let draft = app.review_import_preset();
    assert_eq!(draft.device, "X-T5");
    assert_eq!(draft.source_paths, ["SD Card/DCIM", "SD Card/RAW"]);
    assert_eq!(draft.raw_path, preset.raw_path);
    assert!(
        draft.date.is_empty(),
        "reusable presets must not retain a session date"
    );
    assert!(draft.name.is_empty(), "users choose their own preset names");
    // Returning from the preset editor resumes the destination dialog.
    app.preset_from_review = true;
    app.presets_dialog(&egui::Context::default());
    assert!(app.import_open);
    assert!(!app.preset_from_review);
}
#[test]
fn camera_locks_seed_keeps_only_until_the_review_is_saved() {
    use crate::mtp_worker::{MtpMediaKind, RemoteAsset, RemoteSession, RemoteShot};
    let remote = || RemoteSession {
        device_id: "camera".into(),
        source_folder_ids: vec!["folder".into()],
        shots: ["locked", "open"]
            .into_iter()
            .map(|stem| RemoteShot {
                id: stem.into(),
                stem: stem.into(),
                assets: [("JPG", MtpMediaKind::Jpeg), ("RAF", MtpMediaKind::Raw)]
                    .into_iter()
                    .map(|(ext, kind)| RemoteAsset {
                        object_id: format!("{stem}.{ext}"),
                        name: format!("{stem}.{ext}"),
                        kind,
                        size: 1,
                        preview_path: None,
                        source_path: format!("DCIM/{stem}.{ext}"),
                        modified: Some("stamp".into()),
                        cache_key: format!("{stem}-{ext}"),
                        protected: stem == "locked",
                    })
                    .collect(),
            })
            .collect(),
    };
    let root = tempfile::tempdir().unwrap();
    let mut app = App::with_store(
        Store::at(root.path().join("test.sqlite3")).unwrap(),
        root.path().join("presets.json"),
    )
    .unwrap();
    let decisions = |app: &App| {
        app.session
            .as_ref()
            .unwrap()
            .shots
            .iter()
            .map(|s| (s.decision(Kind::Jpeg, false), s.decision(Kind::Raw, false)))
            .collect::<Vec<_>>()
    };
    app.install(Session::from_remote(remote()));
    assert_eq!(
        decisions(&app),
        [
            (Decision::Keep, Decision::Keep),
            (Decision::Unreviewed, Decision::Unreviewed)
        ]
    );
    // Reloading before any review is saved still shows the camera locks.
    app.install(Session::from_remote(remote()));
    assert_eq!(decisions(&app)[0], (Decision::Keep, Decision::Keep));
    // A user override persists over the lock on later loads.
    let linked = |app: &App| app.session.as_ref().unwrap().shots[0].decision(Kind::Raw, true);
    app.selected = 0;
    app.settings.link_raw = true;
    app.command(Command::Clear);
    app.install(Session::from_remote(remote()));
    assert_eq!(decisions(&app)[0].0, Decision::Unreviewed);
    assert_eq!(linked(&app), Decision::Unreviewed);
    app.selected = 0;
    app.command(Command::Reject);
    app.install(Session::from_remote(remote()));
    assert_eq!(decisions(&app)[0].0, Decision::Reject);
    assert_eq!(linked(&app), Decision::Reject);
}
#[test]
fn ai_drag_changes_only_selected_scored_targets_and_undo_restores_the_whole_gesture() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    let session = app.session.as_mut().unwrap();
    let choices = [
        (Decision::Keep, 75),
        (Decision::Reject, 90),
        (Decision::Keep, 85),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (decision, confidence))| {
        let choice = review::AiChoice {
            manual: false,
            rating: crate::ai::Rating {
                decision,
                confidence,
                reason: None,
                quality: None,
                indicators: None,
            },
            minimum: 80,
        };
        (i, (choice.decision(), Some(choice)))
    });
    app.history.apply_batch(session, choices, None, true);
    let state = |session: &Session| {
        session.shots[..3]
            .iter()
            .map(|shot| {
                let asset = shot.review_asset(None, true).unwrap();
                (asset.decision, asset.ai.as_ref().map(|a| a.minimum))
            })
            .collect::<Vec<_>>()
    };
    let before = state(session);
    app.reel_selection.indices = [0, 1].into_iter().collect();
    for minimum in [60, 95, 70] {
        app.history.adjust(
            session,
            app.reel_selection.indices.iter().copied(),
            Some(Kind::Raw),
            true,
            minimum,
        );
        let current = state(session);
        assert_eq!(current[2], before[2]);
        assert_eq!(
            current[0].0,
            if minimum <= 75 {
                Decision::Keep
            } else {
                Decision::Unreviewed
            }
        );
        assert_eq!(
            current[1].0,
            if minimum <= 90 {
                Decision::Reject
            } else {
                Decision::Unreviewed
            }
        );
        assert_eq!(
            session.shots[0].decision(Kind::Raw, false),
            Decision::Unreviewed
        );
    }
    app.history.finish();
    let after = state(session);
    app.history.undo(session);
    assert_eq!(state(session), before);
    app.history.redo(session);
    assert_eq!(state(session), after);
    app.history.apply(session, &[1], None, true, Decision::Keep);
    app.history.adjust(session, 0..3, None, true, 100);
    app.history.finish();
    assert_eq!(state(session)[1], (Decision::Keep, Some(70)));
    app.history.undo(session);
    app.history.undo(session);
    assert_eq!(state(session), after);
}

#[test]
fn background_scan_keeps_original_targets_and_restores_scores_after_restart() {
    let root = tempfile::tempdir().unwrap();
    let rating = |decision, confidence| crate::ai::Rating {
        decision,
        confidence,
        reason: Some("Clear detail.".into()),
        quality: None,
        indicators: None,
    };
    let scores = vec![
        (0, rating(Decision::Keep, 62)),
        (1, rating(Decision::Reject, 95)),
        (2, rating(Decision::Unreviewed, 51)),
    ];
    {
        let mut app = fixture_app(root.path());
        app.reel_selection.single(1);
        app.command(Command::Keep);
        app.media_filter = Some(Kind::Raw);
        app.settings.link_raw = false;
        app.reel_selection.single(2);
        app.apply_scan(scores, Some(Kind::Jpeg), true, &Default::default());
        assert_eq!(
            app.reel_selection
                .indices
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            [2]
        );
        app.command(Command::Undo);
        assert!(
            app.session
                .as_ref()
                .unwrap()
                .shots
                .iter()
                .flat_map(|s| &s.assets)
                .all(|a| a.ai.is_none())
        );
        app.command(Command::Redo);
    }
    let mut app = App::with_store(
        Store::at(root.path().join("test.sqlite3")).unwrap(),
        root.path().join("presets.json"),
    )
    .unwrap();
    let scan =
        || review::scan_local(root.path().join("photos"), None, &PairingRule::default()).unwrap();
    app.install(scan());
    let session = app.session.as_mut().unwrap();
    assert_eq!(session.scores().len(), 3);
    assert!(
        session
            .scores()
            .values()
            .all(|choice| choice.rating.reason.as_deref() == Some("Clear detail."))
    );
    assert!(
        session.shots[0]
            .review_asset(Some(Kind::Raw), false)
            .unwrap()
            .ai
            .is_none()
    );
    assert_eq!(
        session.shots[0].decision(Kind::Jpeg, false),
        Decision::Unreviewed
    );
    app.history.adjust(session, 0..3, None, true, 60);
    app.history.finish();
    assert_eq!(session.shots[0].decision(Kind::Jpeg, false), Decision::Keep);
    assert_eq!(session.shots[1].decision(Kind::Jpeg, false), Decision::Keep);
    assert_eq!(
        session.shots[2].decision(Kind::Jpeg, false),
        Decision::Unreviewed
    );
    app.reel_selection.single(1);
    app.restore_ai();
    assert_eq!(
        app.session.as_ref().unwrap().shots[1].decision(Kind::Jpeg, false),
        Decision::Reject
    );
    std::fs::write(root.path().join("photos/A.JPG"), b"changed").unwrap();
    app.install(scan());
    assert!(
        app.session.as_ref().unwrap().shots[0]
            .review_asset(None, true)
            .unwrap()
            .ai
            .is_none()
    );
}

#[test]
fn ai_scope_respects_selection_filters_staging_and_prior_choices() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.reel_selection.indices = [0, 2].into_iter().collect();
    let indices = |app: &App| {
        app.ai_photos()
            .into_iter()
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    assert_eq!(indices(&app), [0, 2]);
    app.command(Command::SelectAll);
    assert_eq!(indices(&app), [0, 1, 2]);
    let session = app.session.as_mut().unwrap();
    app.history.apply_batch(
        session,
        [(0, (Decision::Reject, None)), (1, (Decision::Keep, None))],
        None,
        true,
    );
    assert_eq!(indices(&app), [2]);
    app.media_filter = Some(Kind::Raw);
    assert_eq!(indices(&app), [2]);
    app.settings.link_raw = false;
    assert_eq!(indices(&app), [0, 1, 2]);
    let session = app.session.as_mut().unwrap();
    app.history.undo(session);
    session.shots[2]
        .assets
        .iter_mut()
        .find(|a| a.kind == Kind::Jpeg)
        .unwrap()
        .path = None;
    app.media_filter = None;
    app.refresh_visible();
    assert_eq!(indices(&app), [0, 1]);
    app.history.redo(app.session.as_mut().unwrap());
    assert!(indices(&app).is_empty());
}
fn fixture_app(root: &std::path::Path) -> App {
    let photos = root.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    for name in [
        "A.JPG", "A.RAF", "B.JPG", "B.RAF", "C.JPG", "C.RAF", "V.MP4",
    ] {
        std::fs::write(photos.join(name), b"metadata-only fixture").unwrap();
    }
    let mut app = App::with_store(
        Store::at(root.join("test.sqlite3")).unwrap(),
        root.join("presets.json"),
    )
    .unwrap();
    app.install(review::scan_local(photos, None, &PairingRule::default()).unwrap());
    app
}
#[test]
fn import_warning_shortcuts_target_only_effectively_unreviewed_files() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.command(Command::Keep);
    app.command(Command::SelectAll);
    app.import_open = true;
    app.review_unreviewed(Kind::Raw);
    assert!(!app.import_open);
    assert_eq!(app.visible, [1, 2]);
    assert_eq!(app.selected, 1);
    assert_eq!(app.reel_selection.indices.len(), 1);
    app.settings.link_raw = false;
    app.review_unreviewed(Kind::Raw);
    assert_eq!(app.visible, [0, 1, 2]);
    app.review_unreviewed(Kind::Video);
    assert!(app.visible.is_empty());
    app.session.as_mut().unwrap().shots[3].assets[0].decision = Decision::Unreviewed;
    app.review_unreviewed(Kind::Video);
    assert_eq!(app.visible, [3]);
    assert_eq!(app.selected, 3);
}

#[test]
fn filtered_decisions_follow_the_next_survivor_then_the_previous_at_the_end() {
    for advance in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut app = fixture_app(root.path());
        app.settings.auto_advance = advance;
        app.media_filter = Some(Kind::Jpeg);
        app.refresh_visible();
        app.command(Command::SelectAll);
        app.command(Command::Reject);
        app.command(Command::FilterReject);
        assert_eq!(app.visible, [0, 1, 2]);
        app.navigate(1);
        app.command(Command::Keep);
        assert_eq!(app.visible, [0, 2]);
        assert_eq!(app.selected, 2);
        assert!(app.reel_selection.indices.contains(&2));
        app.command(Command::Keep);
        assert_eq!(app.visible, [0]);
        assert_eq!(app.selected, 0);
    }
}

#[test]
fn empty_filters_never_leave_hidden_edit_targets_or_change_their_decisions() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.command(Command::SelectAll);
    app.command(Command::FilterKeep);
    assert!(app.visible.is_empty());
    assert!(app.reel_selection.indices.is_empty());
    app.command(Command::Keep);
    app.command(Command::SelectAll);
    app.command(Command::Reject);
    assert!(app.reel_selection.indices.is_empty());
    let session = app.session.as_ref().unwrap();
    assert!(
        session.shots[..3]
            .iter()
            .all(|s| s.decision(Kind::Jpeg, true) == Decision::Unreviewed)
    );
    assert_eq!(session.selected_ids(&app.settings).len(), 1);
}
#[test]
fn ctrl_a_selects_without_deciding_and_batch_decisions_link_raw_and_undo_together() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.settings.auto_advance = true;
    let selected = app.selected;
    app.command(Command::SelectAll);
    assert_eq!(app.reel_selection.indices.len(), 3);
    assert_eq!(
        app.session
            .as_ref()
            .unwrap()
            .selected_ids(&app.settings)
            .len(),
        1
    );
    app.command(Command::Keep);
    assert_eq!(
        app.session
            .as_ref()
            .unwrap()
            .selected_ids(&app.settings)
            .len(),
        7
    );
    assert_eq!(app.selected, selected, "batch decisions must not advance");
    app.command(Command::Undo);
    assert_eq!(
        app.session
            .as_ref()
            .unwrap()
            .selected_ids(&app.settings)
            .len(),
        1
    );
    app.command(Command::Redo);
    app.command(Command::Reject);
    assert_eq!(
        app.session
            .as_ref()
            .unwrap()
            .selected_ids(&app.settings)
            .len(),
        1
    );
    app.command(Command::Clear);
    assert!(app.visible.iter().all(|i| {
        app.session.as_ref().unwrap().shots[*i].decision(Kind::Jpeg, true) == Decision::Unreviewed
    }));
    app.command(Command::Next);
    assert_eq!(app.reel_selection.indices.len(), 1);
    app.command(Command::Keep);
    assert_eq!(app.selected, 2, "single decisions may advance");
    app.media_filter = Some(Kind::Video);
    app.refresh_visible();
    assert!(
        !app.reel_selection.indices.iter().any(|i| *i < 3),
        "hidden photos cannot remain batch targets"
    );
}
#[test]
fn active_a_decisions_do_not_modify_a_batch_and_ctrl_click_removes_members() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.reel_selection.click(1, &app.visible, true, false);
    app.selected = 1;
    app.command(Command::Keep);
    assert_eq!(
        app.session
            .as_ref()
            .unwrap()
            .selected_ids(&app.settings)
            .len(),
        5
    );
    app.reel_selection.click(0, &app.visible, true, false);
    assert_eq!(
        app.reel_selection
            .indices
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [1]
    );
    app.pinned = Some(2);
    app.canvas.active_a = true;
    app.command(Command::Reject);
    let session = app.session.as_ref().unwrap();
    assert_eq!(session.shots[1].decision(Kind::Jpeg, true), Decision::Keep);
    assert_eq!(
        session.shots[2].decision(Kind::Jpeg, true),
        Decision::Reject
    );
    app.command(Command::FilterReject);
    assert_eq!(app.visible, [2]);
    assert_eq!(
        app.reel_selection
            .indices
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [2]
    );
}

#[test]
fn separate_thresholds_drive_review_queues_and_resume_scope() {
    use workspace::Queue;
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.command(Command::Jpeg);
    app.settings.ai_options.minimum = 70;
    app.settings.ai_options.reject_minimum = Some(95);
    let rating = |decision, confidence| crate::ai::Rating {
        decision,
        confidence,
        quality: Some(75),
        reason: None,
        indicators: None,
    };
    app.apply_scan(
        vec![
            (0, rating(Decision::Keep, 73)),
            (1, rating(Decision::Reject, 85)),
        ],
        None,
        true,
        &Default::default(),
    );
    app.command(Command::SelectAll);
    assert_eq!(app.ai_photos().iter().map(|p| p.0).collect::<Vec<_>>(), [2]);
    app.workspace.queue = Queue::Uncertain;
    app.refresh_visible();
    assert_eq!(app.visible, [1]);
    app.workspace.queue = Queue::Close;
    app.refresh_visible();
    assert_eq!(app.visible, [0]);
    app.reel_selection.single(0);
    app.command(Command::Reject);
    app.workspace.queue = Queue::Disagree;
    app.refresh_visible();
    assert_eq!(app.visible, [0]);
    app.command(Command::Undo);
    assert!(app.visible.is_empty());
}

#[test]
fn collapsed_burst_prefers_keeps_and_compare_opens_at_native_scale() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture_app(root.path());
    app.command(Command::Jpeg);
    app.reel_selection.single(2);
    app.command(Command::Keep);
    app.settings.group_bursts = true;
    app.burst_groups = [(0, 1), (1, 1), (2, 1)].into_iter().collect();
    app.workspace.collapse = true;
    app.refresh_visible();
    assert_eq!(app.visible, [2]);
    app.show_burst(2, false);
    assert_eq!(app.visible, [2, 0, 1]);
    app.show_burst(2, true);
    assert_eq!(app.pinned, Some(2));
    assert_eq!(app.canvas.viewport.zoom, Some(1.0));
    assert!(app.canvas.peaking);
    app.command(Command::Bursts);
    assert!(app.pinned.is_none());
}
