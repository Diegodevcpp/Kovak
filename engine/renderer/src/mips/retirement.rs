//! Free-space credits for textures whose GPU retirement is still pending.
//! Normal publication order allows prefix expiration. Out-of-order stamps
//! use an exact filtering fallback rather than expiring credits too early.

use std::collections::VecDeque;

struct Batch {
    submission: u64,
    frame: u64,
    bytes: u128,
}

impl Batch {
    fn finished(&self, submission: u64, frame: u64, grace: u64) -> bool {
        submission >= self.submission
            && frame
                .checked_sub(self.frame)
                .is_some_and(|age| age >= grace)
    }
}

pub(super) struct Retirement {
    batches: VecDeque<Batch>,
    bytes: u128,
    ordered: bool,
}

impl Default for Retirement {
    fn default() -> Self {
        Self {
            batches: VecDeque::new(),
            bytes: 0,
            ordered: true,
        }
    }
}

impl Retirement {
    pub(super) fn push(&mut self, submission: u64, frame: u64, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let bytes = u128::from(bytes);
        self.bytes += bytes;
        if let Some(last) = self.batches.back_mut() {
            if last.submission == submission && last.frame == frame {
                last.bytes += bytes;
                return;
            }
            self.ordered &= last.submission <= submission && last.frame <= frame;
        }
        self.batches.push_back(Batch {
            submission,
            frame,
            bytes,
        });
    }

    pub(super) fn bytes(&self) -> u128 {
        self.bytes
    }

    pub(super) fn advance(&mut self, submission: u64, frame: u64, grace: u64) {
        if self.ordered {
            while self
                .batches
                .front()
                .is_some_and(|batch| batch.finished(submission, frame, grace))
            {
                self.bytes -= self.batches.pop_front().unwrap().bytes;
            }
        } else {
            let mut removed = 0;
            let mut prior = None;
            let mut ordered = true;
            self.batches.retain(|batch| {
                if batch.finished(submission, frame, grace) {
                    removed += batch.bytes;
                    false
                } else {
                    if let Some((last_submission, last_frame)) = prior {
                        ordered &= last_submission <= batch.submission && last_frame <= batch.frame;
                    }
                    prior = Some((batch.submission, batch.frame));
                    true
                }
            });
            self.bytes -= removed;
            self.ordered = ordered;
        }
        if self.batches.is_empty() {
            self.ordered = true
        }
    }
}

#[cfg(test)]
#[path = "retirement_tests.rs"]
mod tests;
