use super::*;

/// Drive run `id` over `length` m at `speed` m/s, polled at 30 Hz.
fn drive(t: &mut DeltaTracker, id: u64, speed: f64, length: f64) -> Vec<DeltaValues> {
    let mut views = Vec::new();
    let mut time = 0.0;
    loop {
        let dist = (speed * time).min(length);
        views.push(*t.update(&RunProgress {
            id,
            time: Some(time),
            dist,
        }));
        if dist >= length {
            break;
        }
        time += 1.0 / 30.0;
    }
    views.push(*t.complete(&Completed {
        id,
        time: length / speed,
    }));
    views
}

fn saved(stage: &str, speed: f64, length: f64, source: RefSource) -> SavedRef {
    let lap = RefLap::from_samples(
        (0..=length as u32).map(|d| (f64::from(d), f64::from(d) / speed)),
        length / speed,
    )
    .unwrap();
    SavedRef {
        stage: stage.into(),
        lap,
        source,
    }
}

#[test]
fn first_run_becomes_the_reference_and_is_beaten() {
    let mut t = DeltaTracker::new();
    t.session(1, Some("acr: A".into()));
    let first = drive(&mut t, 1, 10.0, 1000.0);
    assert!(first[..first.len() - 1].iter().all(|v| v.delta.is_none()));
    let done = first.last().unwrap();
    assert!(done.new_best && done.final_delta.is_none());
    assert_eq!(done.reference, Some((100.0, "session")));

    // Slower: loses 0.025 s per metre, the reference stays.
    let second = drive(&mut t, 2, 8.0, 1000.0);
    let mid = second[second.len() / 2];
    let expected = mid.delta.unwrap();
    assert!(expected > 0.0);
    assert!((mid.predicted.unwrap() - (100.0 + expected)).abs() < 1e-9);
    let done = second.last().unwrap();
    assert!((done.final_delta.unwrap() - 25.0).abs() < 1e-9);
    assert!(!done.new_best);
    assert_eq!(done.reference, Some((100.0, "session")));

    // Faster: becomes the reference.
    let third = drive(&mut t, 3, 12.5, 1000.0);
    assert!(third[third.len() / 2].delta.unwrap() < 0.0);
    let done = third.last().unwrap();
    assert!((done.final_delta.unwrap() + 20.0).abs() < 1e-9);
    assert!(done.new_best);
    assert_eq!(done.reference, Some((80.0, "session")));
}

#[test]
fn saved_reference_applies_to_its_stage_and_can_be_beaten() {
    let mut t = DeltaTracker::new();
    t.set_saved(Some(saved("acr: A", 10.0, 1000.0, RefSource::File)));
    t.session(1, Some("acr: B".into()));
    assert!(t.reference().is_none(), "other stage");
    t.session(2, Some("acr: A".into()));
    assert_eq!(t.view().reference, Some((100.0, "file")));

    // Slower than the file: the file stays the reference.
    let v = drive(&mut t, 1, 9.0, 1000.0);
    assert!(v[v.len() / 2].delta.unwrap() > 0.0);
    assert_eq!(t.view().reference, Some((100.0, "file")));
    // Faster than the file: the session's run takes over.
    let v = drive(&mut t, 2, 11.0, 1000.0);
    assert!(v.last().unwrap().new_best);
    assert_eq!(t.reference().unwrap().1, RefSource::Session);
    // A faster saved reference wins again.
    t.set_saved(Some(saved("acr: A", 20.0, 1000.0, RefSource::Folder)));
    assert_eq!(t.view().reference, Some((50.0, "folder")));
}

#[test]
fn a_new_session_forgets_the_best_run() {
    let mut t = DeltaTracker::new();
    t.session(1, Some("lmu: Spa".into()));
    drive(&mut t, 1, 10.0, 500.0);
    assert!(t.reference().is_some());
    t.session(1, Some("lmu: Spa".into()));
    assert!(t.reference().is_some(), "same session");
    t.session(2, Some("lmu: Spa".into()));
    assert!(t.reference().is_none());
}

#[test]
fn a_run_traced_from_the_middle_is_no_reference() {
    let mut t = DeltaTracker::new();
    t.session(1, None);
    for i in 0..100 {
        let time = 50.0 + f64::from(i) * 0.1;
        t.update(&RunProgress {
            id: 7,
            time: Some(time),
            dist: time * 10.0,
        });
    }
    let v = *t.complete(&Completed { id: 7, time: 60.0 });
    assert!(!v.new_best);
    assert!(t.reference().is_none());
}

#[test]
fn final_result_is_held_into_the_next_run() {
    let mut t = DeltaTracker::new();
    t.session(1, None);
    drive(&mut t, 1, 10.0, 100.0);
    drive(&mut t, 2, 5.0, 100.0);
    let p = |time: f64| RunProgress {
        id: 3,
        time: Some(time),
        dist: time * 10.0,
    };
    // The next lap starts right after the completed one.
    assert!(t.update(&p(1.0)).final_delta.is_some());
    assert!(t.update(&p(6.0)).final_delta.is_none());
}

#[test]
fn a_restart_clears_the_result() {
    let mut t = DeltaTracker::new();
    t.session(1, None);
    drive(&mut t, 1, 10.0, 100.0);
    drive(&mut t, 2, 5.0, 100.0);
    assert!(t.view().final_delta.is_some());
    // Rolling on after the finish, then a restart with a countdown.
    t.update(&RunProgress {
        id: 2,
        time: Some(20.5),
        dist: 101.0,
    });
    let v = *t.update(&RunProgress {
        id: 3,
        time: None,
        dist: 0.0,
    });
    assert_eq!(v.final_delta, None);
    assert_eq!(v.delta, None);
    assert!(v.reference.is_some(), "the reference stays");
}

#[test]
fn clearing_the_view_keeps_the_reference() {
    let mut t = DeltaTracker::new();
    t.session(1, None);
    drive(&mut t, 1, 10.0, 100.0);
    let v = drive(&mut t, 2, 8.0, 100.0);
    assert!(v.last().unwrap().final_delta.is_some());
    t.clear_view();
    let v = *t.view();
    assert_eq!((v.delta, v.final_delta, v.new_best), (None, None, false));
    assert_eq!(v.reference.map(|r| r.0), Some(10.0));
}
