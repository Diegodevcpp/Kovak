use super::*;

#[test]
fn a_frame_burst_shares_one_record_without_losing_any_credit() {
    let mut retired = Retirement::default();
    for _ in 0..100_000 {
        retired.push(17, 42, 4096)
    }
    assert_eq!(retired.batches.len(), 1);
    assert_eq!(retired.bytes(), 100_000 * 4096);
    retired.advance(16, 100, 3);
    assert_eq!(retired.bytes(), 100_000 * 4096);
    retired.advance(17, 44, 3);
    assert_eq!(retired.bytes(), 100_000 * 4096);
    retired.advance(17, 45, 3);
    assert_eq!(retired.bytes(), 0);
    assert!(retired.batches.is_empty());
}

#[test]
fn completion_and_frame_grace_are_both_required() {
    let mut retired = Retirement::default();
    retired.push(10, 20, 7);
    retired.push(11, 20, 9);
    retired.push(11, 21, 13);
    retired.advance(10, 22, 3);
    assert_eq!(retired.bytes(), 29);
    retired.advance(10, 23, 3);
    assert_eq!(retired.bytes(), 22);
    retired.advance(11, 23, 3);
    assert_eq!(retired.bytes(), 13);
    retired.advance(11, 24, 3);
    assert_eq!(retired.bytes(), 0);
}

#[test]
fn out_of_order_submissions_do_not_hide_expired_later_records() {
    let mut retired = Retirement::default();
    retired.push(100, 1, 7);
    retired.push(2, 2, 11);
    retired.push(3, 3, 13);
    assert!(!retired.ordered);
    retired.advance(3, 6, 3);
    assert_eq!(retired.bytes(), 7);
    assert_eq!(retired.batches.len(), 1);
    assert!(retired.ordered);
    retired.advance(100, 6, 3);
    assert_eq!(retired.bytes(), 0);
}

#[test]
fn out_of_order_frames_and_clock_resets_keep_the_exact_old_predicate() {
    let mut retired = Retirement::default();
    retired.push(1, 100, 19);
    retired.push(2, 1, 23);
    retired.advance(2, 4, 3);
    assert_eq!(retired.bytes(), 19);
    retired.advance(2, 99, 3);
    assert_eq!(retired.bytes(), 19);
    retired.advance(2, 103, 3);
    assert_eq!(retired.bytes(), 0);
}

#[test]
fn large_credits_do_not_wrap_and_frame_age_does_not_overflow() {
    let mut retired = Retirement::default();
    retired.push(1, u64::MAX - 1, u64::MAX);
    retired.push(1, u64::MAX - 1, u64::MAX);
    assert_eq!(retired.bytes(), 2 * u128::from(u64::MAX));
    retired.advance(1, u64::MAX, 3);
    assert_eq!(retired.bytes(), 2 * u128::from(u64::MAX));
    retired.advance(1, u64::MAX, 1);
    assert_eq!(retired.bytes(), 0);
    retired.push(2, 0, 0);
    assert!(retired.batches.is_empty());
}

#[test]
fn both_ordered_and_disordered_streams_match_an_independent_record_oracle() {
    for monotonic in [false, true] {
        let mut retired = Retirement::default();
        let mut records = Vec::new();
        let mut seed = 0x082e_fa98_ec4e_6c89u64;
        let (mut submission, mut frame) = (0u64, 0u64);
        for turn in 0..50_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            if monotonic {
                submission += seed % 2;
                frame += (seed >> 8) % 2;
            } else {
                submission = seed % 1024;
                frame = (seed >> 16) % 1024;
            }
            let bytes = (seed >> 32) % (64 << 20);
            retired.push(submission, frame, bytes);
            records.push((submission, frame, bytes));
            if turn % 7 == 0 {
                let finished = submission.saturating_sub((seed >> 4) % 20);
                let now = frame.saturating_sub((seed >> 12) % 5);
                let grace = seed % 6;
                retired.advance(finished, now, grace);
                records.retain(|&(at, in_frame, _)| {
                    finished < at || now.checked_sub(in_frame).is_none_or(|age| age < grace)
                });
            }
            assert_eq!(
                retired.bytes(),
                records.iter().map(|r| u128::from(r.2)).sum::<u128>()
            );
        }
        retired.advance(u64::MAX, u64::MAX, 0);
        assert_eq!(retired.bytes(), 0);
        assert!(retired.batches.is_empty());
        assert!(retired.ordered);
    }
}
