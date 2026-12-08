//! Run the single-feeder latency budget independently of the multi-seed property suite.
#![allow(clippy::unwrap_used)]

use fms_core::sim;

#[test]
#[cfg_attr(debug_assertions, ignore = "timing is only meaningful in release")]
fn a_day_runs_in_well_under_two_seconds() {
    let start = std::time::Instant::now();
    sim::run(&sim::day("cold-snap").unwrap(), 1).unwrap();
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
}
