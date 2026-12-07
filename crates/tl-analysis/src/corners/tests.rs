use super::*;

/// One piece of a synthetic drive. Angles are in degrees, positive = left.
enum Part {
    Straight(f64),
    Arc { radius: f64, angle_deg: f64 },
}

/// Drive from the origin with heading `heading0` (rad, 0 = east), sampled
/// about every 1 m. Returns the distance (cumulative path length) and the
/// positions.
fn drive(heading0: f64, parts: &[Part]) -> (Vec<f64>, Vec<[f32; 2]>) {
    let (mut heading, mut e, mut n, mut d) = (heading0, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut dist = vec![0.0];
    let mut pos = vec![[0.0_f32, 0.0]];
    for part in parts {
        let (len, turn_per_m) = match *part {
            Part::Straight(len) => (len, 0.0),
            Part::Arc { radius, angle_deg } => (
                radius * angle_deg.abs().to_radians(),
                angle_deg.signum() / radius,
            ),
        };
        let steps = len.round() as usize;
        if steps == 0 {
            continue;
        }
        let step = len / steps as f64;
        for _ in 0..steps {
            // Move along the middle of the step's heading.
            let mid = heading + turn_per_m * step / 2.0;
            e += step * mid.cos();
            n += step * mid.sin();
            heading += turn_per_m * step;
            d += step;
            dist.push(d);
            pos.push([e as f32, n as f32]);
        }
    }
    (dist, pos)
}

/// Deterministic noise in [-0.3, 0.3) for sample `i` and `salt`.
fn noise(i: usize, salt: u64) -> f32 {
    let mut x = (i as u64 ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    let u = (x >> 11) as f32 / (1u64 << 53) as f32;
    (2.0 * u - 1.0) * 0.3
}

fn corners_of(parts: &[Part]) -> Vec<Corner> {
    let (dist, pos) = drive(0.0, parts);
    find_corners(&dist, &pos)
}

#[test]
fn straight_gives_no_corner() {
    assert!(corners_of(&[Part::Straight(400.0)]).is_empty());
}

#[test]
fn left_90_arc_gives_one_corner() {
    let c = corners_of(&[
        Part::Straight(200.0),
        Part::Arc {
            radius: 50.0,
            angle_deg: 90.0,
        },
        Part::Straight(200.0),
    ]);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].number, 1);
    assert_eq!(c[0].turn, Turn::Left);
    assert!((c[0].angle_deg - 90.0).abs() <= 10.0, "{c:?}");
    assert!((c[0].entry - 200.0).abs() <= 15.0, "{c:?}");
    assert!((c[0].exit - 278.0).abs() <= 15.0, "{c:?}");
    assert!(c[0].start < c[0].entry && c[0].end > c[0].exit);
}

#[test]
fn right_hairpin_is_about_180_degrees() {
    let c = corners_of(&[
        Part::Straight(100.0),
        Part::Arc {
            radius: 20.0,
            angle_deg: -180.0,
        },
        Part::Straight(100.0),
    ]);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].turn, Turn::Right);
    assert!((c[0].angle_deg - 180.0).abs() <= 10.0, "{c:?}");
}

#[test]
fn s_bend_gives_two_corners_in_order() {
    let c = corners_of(&[
        Part::Straight(100.0),
        Part::Arc {
            radius: 50.0,
            angle_deg: 90.0,
        },
        Part::Arc {
            radius: 50.0,
            angle_deg: -90.0,
        },
        Part::Straight(100.0),
    ]);
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!((c[0].number, c[1].number), (1, 2));
    assert_eq!(c[0].turn, Turn::Left);
    assert_eq!(c[1].turn, Turn::Right);
    assert!(c[0].end <= c[1].start, "{c:?}");
}

#[test]
fn gentle_bend_gives_no_corner() {
    let c = corners_of(&[
        Part::Straight(100.0),
        Part::Arc {
            radius: 1000.0,
            angle_deg: 15.0,
        },
        Part::Straight(100.0),
    ]);
    assert!(c.is_empty(), "{c:?}");
}

#[test]
fn noisy_90_arc_still_gives_one_corner() {
    let (dist, mut pos) = drive(
        0.0,
        &[
            Part::Straight(200.0),
            Part::Arc {
                radius: 50.0,
                angle_deg: 90.0,
            },
            Part::Straight(200.0),
        ],
    );
    for (i, p) in pos.iter_mut().enumerate() {
        p[0] += noise(i, 0x1);
        p[1] += noise(i, 0x2);
    }
    let c = find_corners(&dist, &pos);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].turn, Turn::Left);
}

#[test]
fn stadium_loop_gives_two_corners() {
    let c = corners_of(&[
        Part::Straight(100.0),
        Part::Arc {
            radius: 50.0,
            angle_deg: 180.0,
        },
        Part::Straight(100.0),
        Part::Arc {
            radius: 50.0,
            angle_deg: 180.0,
        },
        Part::Straight(100.0),
    ]);
    assert_eq!(c.len(), 2, "{c:?}");
    assert!(c.iter().all(|x| x.turn == Turn::Left));
}

#[test]
fn heading_across_pi_is_unwrapped() {
    // Heading goes from 170 degrees to 260 degrees, across ±π.
    let (dist, pos) = drive(
        170.0_f64.to_radians(),
        &[
            Part::Straight(100.0),
            Part::Arc {
                radius: 50.0,
                angle_deg: 90.0,
            },
            Part::Straight(100.0),
        ],
    );
    let c = find_corners(&dist, &pos);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(c[0].turn, Turn::Left);
    assert!((c[0].angle_deg - 90.0).abs() <= 10.0, "{c:?}");
}

#[test]
fn degenerate_input_gives_no_corner() {
    assert!(find_corners(&[], &[]).is_empty());
    assert!(find_corners(&[0.0], &[[1.0, 2.0]]).is_empty());
    // The path does not move.
    assert!(find_corners(&[0.0; 10], &[[1.0, 2.0]; 10]).is_empty());
    // Positions move but the distance never grows.
    let moving: Vec<[f32; 2]> = (0..10).map(|i| [i as f32, 0.0]).collect();
    assert!(find_corners(&[5.0; 10], &moving).is_empty());
}

#[test]
fn huge_distance_sample_is_rejected() {
    let dist = [0.0, 1.0, 1.0e18];
    let pos = [[0.0_f32, 0.0], [1.0, 0.0], [2.0, 0.0]];
    assert!(find_corners(&dist, &pos).is_empty());
    assert!(resample(&dist, &pos).is_none());
    assert!(resample(&[0.0, f64::MAX], &pos[..2]).is_none());
}

#[test]
fn segment_time_is_inside_the_distance_driven() {
    // 10 m/s over 100 m.
    let x_dist: Vec<f64> = (0..=100).map(f64::from).collect();
    let x_time: Vec<f64> = x_dist.iter().map(|d| d / 10.0).collect();
    let t = segment_time(&x_dist, &x_time, 10.0, 30.0).unwrap();
    assert!((t - 2.0).abs() < 1e-9, "{t}");
    assert_eq!(segment_time(&x_dist, &x_time, -5.0, 30.0), None);
    assert_eq!(segment_time(&x_dist, &x_time, 50.0, 150.0), None);
    assert_eq!(segment_time(&[], &[], 0.0, 1.0), None);
}
