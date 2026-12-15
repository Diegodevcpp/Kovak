use super::*;

fn stats(values: &[u64]) -> Distribution {
    let mut samples = Samples::new(values.len().max(1)).unwrap();
    for &value in values {
        samples.push(value).unwrap();
    }
    samples.finish().unwrap()
}

#[test]
fn weighted_fps_is_not_an_average_of_instantaneous_rates() {
    let value = stats(&[10_000, 30_000]);
    assert_eq!(value.average_fps, 50.0);
    assert_eq!(value.mean_us, 20_000.0);
    assert_eq!(value.standard_deviation_us, 10_000.0);
    assert_ne!(value.average_fps, (100.0 + 1_000_000.0 / 30_000.0) / 2.0);
}

#[test]
fn percentiles_use_nearest_rank_and_slow_tail_lows_use_a_mean() {
    let values: Vec<_> = (1..=1000).map(|v| v * 100).collect();
    let value = stats(&values);
    assert_eq!(value.p50_us, 50_000);
    assert_eq!(value.p90_us, 90_000);
    assert_eq!(value.p95_us, 95_000);
    assert_eq!(value.p99_us, 99_000);
    assert_eq!(value.p999_us, 99_900);
    let tail: u64 = values[990..].iter().sum();
    assert!((value.low_1_percent_fps - 10.0 * 1_000_000.0 / tail as f64).abs() < 1e-12);
    assert_eq!(value.low_01_percent_fps, 10.0);
}

#[test]
fn short_captures_use_at_least_one_sample_for_each_tail() {
    let value = stats(&[10_000, 20_000, 50_000]);
    assert_eq!(value.low_1_percent_fps, 20.0);
    assert_eq!(value.low_01_percent_fps, 20.0);
    assert_eq!(value.p50_us, 20_000);
    assert_eq!(value.p99_us, 50_000);
}

#[test]
fn exact_totals_survive_more_than_u64_microseconds() {
    let value = stats(&[u64::MAX, u64::MAX]);
    assert_eq!(value.total_us, u128::from(u64::MAX) * 2);
    assert!(value.mean_us.is_finite());
    assert!(value.standard_deviation_us.is_finite());
}

#[test]
fn empty_zero_and_sample_limits_are_explicit() {
    assert!(Samples::new(0).is_err());
    assert!(Samples::new(10_000_001).is_err());
    assert!(Samples::new(1).unwrap().finish().is_none());
    let mut samples = Samples::new(1).unwrap();
    assert!(samples.push(0).is_err());
    assert_eq!(samples.len(), 0);
    samples.push(10).unwrap();
    assert!(samples.push(20).is_err());
    assert_eq!(samples.finish().unwrap().count, 1);
}

#[test]
fn randomized_online_moments_match_a_two_pass_reference() {
    let mut state = 0x9911_af31_9876_cde1u64;
    for count in [1, 2, 11, 100, 1000] {
        for _ in 0..20 {
            let mut values = Vec::new();
            for _ in 0..count {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                values.push(state % 1_000_000 + 1);
            }
            let result = stats(&values);
            let mean = values.iter().map(|&v| v as f64).sum::<f64>() / count as f64;
            let deviation = (values
                .iter()
                .map(|&v| (v as f64 - mean).powi(2))
                .sum::<f64>()
                / count as f64)
                .sqrt();
            assert!((result.mean_us - mean).abs() < 1e-7);
            assert!((result.standard_deviation_us - deviation).abs() < 1e-7);
            values.sort_unstable();
            assert_eq!(result.minimum_us, values[0]);
            assert_eq!(result.maximum_us, values[count - 1]);
        }
    }
}

#[test]
fn counter_accumulation_preserves_peak_and_nonzero_count() {
    let mut counter = Counter::default();
    for value in [0, 10, 20, 0, 30] {
        counter.add(value);
    }
    assert_eq!(counter.sum, 60);
    assert_eq!(counter.maximum, 30);
    assert_eq!(counter.nonzero, 3);
    assert_eq!(counter.mean(5), 12.0);
    assert_eq!(counter.mean(0), 0.0);
}
