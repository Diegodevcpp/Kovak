//! Exact sample statistics with a configured retention bound.
use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct Distribution {
    pub count: usize,
    pub total_us: u128,
    pub minimum_us: u64,
    pub maximum_us: u64,
    pub mean_us: f64,
    pub standard_deviation_us: f64,
    pub p50_us: u64,
    pub p90_us: u64,
    pub p95_us: u64,
    pub p99_us: u64,
    pub p999_us: u64,
    /// Inverse of the arithmetic mean of the slowest ceil(N * .01) intervals.
    pub low_1_percent_fps: f64,
    pub low_01_percent_fps: f64,
    /// Count / sum(interval), never the mean of instantaneous FPS values.
    pub average_fps: f64,
}

pub struct Samples {
    values: Vec<u64>,
    limit: usize,
    sum: u128,
    mean: f64,
    squared: f64,
}

impl Samples {
    pub fn new(limit: usize) -> Result<Self, Error> {
        if limit == 0 || limit > 10_000_000 {
            return Err(Error::Invalid(
                "sample limit must be between 1 and 10000000",
            ));
        }
        Ok(Self {
            values: Vec::new(),
            limit,
            sum: 0,
            mean: 0.0,
            squared: 0.0,
        })
    }

    pub fn push(&mut self, value: u64) -> Result<(), Error> {
        if value == 0 {
            return Err(Error::Invalid("sample duration must be positive"));
        }
        if self.values.len() == self.limit {
            return Err(Error::Invalid(
                "sample retention limit reached; select a shorter time window",
            ));
        }
        self.values
            .try_reserve(1)
            .map_err(|_| Error::Invalid("cannot reserve sample storage"))?;
        self.values.push(value);
        self.sum += u128::from(value);
        let count = self.values.len() as f64;
        let delta = value as f64 - self.mean;
        self.mean += delta / count;
        self.squared += delta * (value as f64 - self.mean);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn finish(mut self) -> Option<Distribution> {
        if self.values.is_empty() {
            return None;
        }
        self.values.sort_unstable();
        let n = self.values.len();
        let percentile = |numerator: usize, denominator: usize| {
            // Nearest rank: ceil(p*N), clamped into [1,N].
            self.values[(n * numerator).div_ceil(denominator).max(1) - 1]
        };
        let tail_fps = |denominator: usize| {
            let count = n.div_ceil(denominator).max(1);
            let sum: u128 = self.values[n - count..]
                .iter()
                .map(|&v| u128::from(v))
                .sum();
            count as f64 * 1_000_000.0 / sum as f64
        };
        Some(Distribution {
            count: n,
            total_us: self.sum,
            minimum_us: self.values[0],
            maximum_us: self.values[n - 1],
            mean_us: self.mean,
            standard_deviation_us: (self.squared / n as f64).max(0.0).sqrt(),
            p50_us: percentile(50, 100),
            p90_us: percentile(90, 100),
            p95_us: percentile(95, 100),
            p99_us: percentile(99, 100),
            p999_us: percentile(999, 1000),
            low_1_percent_fps: tail_fps(100),
            low_01_percent_fps: tail_fps(1000),
            average_fps: n as f64 * 1_000_000.0 / self.sum as f64,
        })
    }
}

/// A running aggregate for counters which are not frame intervals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counter {
    pub sum: u128,
    pub maximum: u64,
    pub nonzero: u64,
}

impl Counter {
    pub fn add(&mut self, value: u64) {
        self.sum += u128::from(value);
        self.maximum = self.maximum.max(value);
        self.nonzero += u64::from(value != 0);
    }
    pub fn mean(&self, count: usize) -> f64 {
        if count == 0 {
            0.0
        } else {
            self.sum as f64 / count as f64
        }
    }
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
mod tests;
