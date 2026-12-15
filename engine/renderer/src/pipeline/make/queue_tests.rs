use super::*;

fn pending() -> Arc<Pending> {
    Arc::new(Pending::new(Vec::new(), None))
}

fn put(queue: &mut Queue, lane: usize) -> Arc<Pending> {
    let p = pending();
    let state = if lane == LANE_REQUESTED {
        REQUESTED
    } else {
        QUEUED
    };
    p.queue_state.store(state, Ordering::Relaxed);
    queue.work.push_back(lane, pending_key(&p), p.clone());
    p.queue_hint.store(
        queue.work.hint_for(&pending_key(&p)).unwrap(),
        Ordering::Relaxed,
    );
    p
}

#[test]
fn promotion_moves_one_reference_instead_of_retaining_a_preload_duplicate() {
    let mut queue = Queue::new();
    let p = pending();
    assert_eq!(Arc::strong_count(&p), 1);
    assert_eq!(queue.push(&p, QUEUED), Some(true));
    assert_eq!(Arc::strong_count(&p), 2);
    assert_eq!(queue.push(&p, REQUESTED), Some(false));
    assert_eq!(Arc::strong_count(&p), 2);
    assert_eq!(queue.work.len(), 1);
    assert_eq!(queue.work.lane_len(LANE_OTHER), 0);
    assert_eq!(queue.work.lane_len(LANE_REQUESTED), 1);
    for _ in 0..10_000 {
        assert!(queue.bump(&p));
    }
    assert_eq!(queue.work.len(), 1);
    assert_eq!(queue.work.slot_capacity(), 1);
    assert!(Arc::ptr_eq(&queue.pop_requested(0).unwrap(), &p));
    assert!(queue.work.is_empty());
    assert_eq!(Arc::strong_count(&p), 1);
}

#[test]
fn scheduling_keeps_requested_compute_and_graphics_tier_order() {
    let mut queue = Queue::new();
    let geometry = put(&mut queue, LANE_GEOMETRY);
    let other = put(&mut queue, LANE_OTHER);
    let shadow = put(&mut queue, LANE_SHADOW);
    let drawn = put(&mut queue, LANE_DRAWN);
    let compute = put(&mut queue, LANE_COMPUTE);
    let requested = put(&mut queue, LANE_REQUESTED);
    for expected in [&requested, &compute, &drawn, &shadow, &other, &geometry] {
        let actual = queue.pop(0).unwrap();
        assert!(Arc::ptr_eq(&actual, expected));
        assert_eq!(actual.queue_state.load(Ordering::Relaxed), MAKING);
    }
    assert!(queue.pop(0).is_none());
}

#[test]
fn requested_only_workers_cannot_consume_bulk_lanes() {
    let mut queue = Queue::new();
    let bulk = put(&mut queue, LANE_COMPUTE);
    assert!(queue.pop_requested(1).is_none());
    let requested = put(&mut queue, LANE_REQUESTED);
    assert!(Arc::ptr_eq(&queue.pop_requested(1).unwrap(), &requested));
    assert!(queue.pop_requested(1).is_none());
    assert!(Arc::ptr_eq(&queue.pop(0).unwrap(), &bulk));
}

#[test]
fn bumps_reorder_requested_work_without_growing_the_queue() {
    let mut queue = Queue::new();
    let first = put(&mut queue, LANE_REQUESTED);
    let second = put(&mut queue, LANE_REQUESTED);
    let third = put(&mut queue, LANE_REQUESTED);
    for _ in 0..1000 {
        assert!(queue.bump(&third));
    }
    assert_eq!(queue.work.len(), 3);
    for expected in [&third, &first, &second] {
        assert!(Arc::ptr_eq(&queue.pop_requested(0).unwrap(), expected));
    }
    assert_eq!(queue.work.slot_capacity(), 3);
}

#[test]
fn title_thread_claim_removes_bulk_and_requested_entries_immediately() {
    for priority in [QUEUED, REQUESTED] {
        let mut queue = Queue::new();
        let p = pending();
        queue.push(&p, priority);
        let (claimed, retired) = queue.claim_here(&p);
        assert!(claimed);
        assert!(Arc::ptr_eq(&retired.unwrap(), &p));
        assert_eq!(p.queue_state.load(Ordering::Relaxed), MAKING);
        assert!(queue.work.is_empty());
        assert!(!queue.claim_here(&p).0);
        assert!(queue.pop(0).is_none());
    }
}

#[test]
fn stale_front_entries_do_not_hide_later_live_work() {
    for lane in 0..6 {
        let mut queue = Queue::new();
        let stale = put(&mut queue, lane);
        stale.queue_state.store(MAKING, Ordering::Relaxed);
        let live = put(&mut queue, lane);
        assert!(Arc::ptr_eq(&queue.pop(0).unwrap(), &live));
        assert!(queue.work.is_empty());
    }
}

#[test]
fn an_inline_claim_of_one_pipeline_does_not_remove_another_with_the_same_name() {
    let mut queue = Queue::new();
    let first = pending();
    let second = pending();
    assert_eq!(first.key(), second.key());
    queue.push(&first, QUEUED);
    queue.push(&second, QUEUED);
    assert!(queue.claim_here(&first).0);
    assert_eq!(queue.work.len(), 1);
    assert!(Arc::ptr_eq(&queue.pop(0).unwrap(), &second));
}

#[test]
fn warm_release_can_requeue_a_draw_without_reviving_its_preload_entry() {
    let mut queue = Queue::new();
    let p = pending();
    queue.push(&p, QUEUED);
    queue.pop(0).unwrap();
    assert!(p.release_if_unasked());
    assert_eq!(queue.push(&p, QUEUED), None);
    assert_eq!(queue.push(&p, REQUESTED), Some(true));
    assert_eq!(queue.work.len(), 1);
    assert!(Arc::ptr_eq(&queue.pop_requested(0).unwrap(), &p));
    assert!(queue.pop(0).is_none());
}

#[test]
fn requeued_pipeline_refreshes_a_hint_after_its_old_slot_is_reused() {
    let mut queue = Queue::new();
    let first = pending();
    let second = pending();
    queue.push(&first, REQUESTED);
    let old = first.queue_hint.load(Ordering::Relaxed);
    queue.pop_requested(0).unwrap();
    queue.push(&second, REQUESTED);
    assert_eq!(second.queue_hint.load(Ordering::Relaxed), old);
    first.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
    queue.push(&first, REQUESTED);
    assert_ne!(first.queue_hint.load(Ordering::Relaxed), old);
    assert!(queue.bump(&first));
    assert_eq!(queue.work.len(), 2);
    assert!(Arc::ptr_eq(&queue.pop_requested(0).unwrap(), &first));
    assert!(Arc::ptr_eq(&queue.pop_requested(0).unwrap(), &second));
    assert!(queue.work.is_empty());
}

#[test]
fn queue_storage_stabilizes_under_repeated_pipeline_reload() {
    let mut queue = Queue::new();
    let pipelines: Vec<_> = (0..64).map(|_| pending()).collect();
    for _ in 0..100 {
        for p in &pipelines {
            p.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
            p.warmed.store(false, Ordering::Relaxed);
            queue.push(p, QUEUED);
            queue.push(p, REQUESTED);
        }
        assert_eq!(queue.work.len(), 64);
        for p in &pipelines {
            assert!(Arc::ptr_eq(&queue.pop(0).unwrap(), p))
        }
        assert!(queue.work.is_empty());
        assert_eq!(queue.work.slot_capacity(), 64);
    }
}
