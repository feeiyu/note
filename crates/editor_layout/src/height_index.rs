use super::LINE_HEIGHT;
use std::collections::{BTreeMap, HashMap};

/// Estimated display-height index. Ordinary, unmeasured source rows cost one
/// display line; only measured exceptions occupy space. Prefix sums and inverse
/// lookup do not walk the document on mouse movement.
pub struct HeightIndex {
    lines: usize,
    unit_height: f64,
    last_line_height: f64,
    heights: BTreeMap<usize, f64>,
    // Long source lines use the same index over their bounded layout chunks.
    chunks: BTreeMap<usize, HeightIndex>,
    // Sparse, one-based Fenwick tree of deviations from unit_height.
    sums: HashMap<usize, f64>,
    hidden: Vec<std::ops::Range<usize>>,
}

impl Default for HeightIndex {
    fn default() -> Self {
        Self {
            lines: 0,
            unit_height: LINE_HEIGHT as f64,
            last_line_height: LINE_HEIGHT as f64,
            heights: BTreeMap::new(),
            chunks: BTreeMap::new(),
            sums: HashMap::new(),
            hidden: Vec::new(),
        }
    }
}

impl HeightIndex {
    /// Changing typography invalidates estimates and every measured exception,
    /// including long-line chunk indexes.
    pub fn set_unit_height(&mut self, height: f64) {
        if self.unit_height != height {
            self.unit_height = height;
            self.reset(self.lines);
        }
    }

    pub fn reset(&mut self, lines: usize) {
        self.lines = lines;
        self.last_line_height = self.unit_height;
        self.heights.clear();
        self.chunks.clear();
        self.sums.clear();
        self.hidden.clear();
    }

    pub fn set_last_line_height(&mut self, height: f64) {
        self.last_line_height = height;
    }

    #[cfg(feature = "test-support")]
    pub fn last_line_height(&self) -> f64 {
        self.last_line_height
    }

    pub fn set_hidden(&mut self, mut ranges: Vec<std::ops::Range<usize>>) {
        ranges.sort_by_key(|range| range.start);
        self.hidden.clear();
        for range in ranges {
            if let Some(last) = self.hidden.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
            } else {
                self.hidden.push(range);
            }
        }
    }

    pub fn invalidate_from(&mut self, row: usize, lines: usize) {
        self.last_line_height = self.unit_height;
        self.heights.split_off(&row);
        self.chunks.split_off(&row);
        self.lines = lines;
        self.sums.clear();
        for (row, height) in self.heights.clone() {
            self.add(row, height - self.unit_height);
        }
    }

    /// Reflow a block without shifting source rows. Only visit measured
    /// exceptions in the block, preserving estimates and sums elsewhere.
    pub fn invalidate_range(&mut self, rows: std::ops::Range<usize>) {
        while let Some((&row, _)) = self.chunks.range(rows.clone()).next() {
            self.chunks.remove(&row);
        }
        while let Some((&row, _)) = self.heights.range(rows.clone()).next() {
            self.set(row, self.unit_height);
        }
    }

    fn add(&mut self, row: usize, delta: f64) {
        if delta == 0. {
            return;
        }
        let mut index = row + 1;
        while index <= self.lines {
            let sum = self.sums.entry(index).or_default();
            *sum += delta;
            if sum.abs() < 1e-9 {
                self.sums.remove(&index);
            }
            index += index.isolate_lowest_one();
        }
    }

    fn set(&mut self, row: usize, height: f64) {
        if row >= self.lines {
            return;
        }
        let old = self.height(row);
        if height == self.unit_height {
            self.heights.remove(&row);
        } else {
            self.heights.insert(row, height);
        }
        self.add(row, height - old);
    }

    pub fn height(&self, row: usize) -> f64 {
        self.heights.get(&row).copied().unwrap_or(self.unit_height)
    }

    pub fn record(&mut self, row: usize, chunk: usize, height: f64, chunks: usize) {
        let unit_height = self.unit_height;
        let total = if chunks > 1 {
            let index = self.chunks.entry(row).or_insert_with(|| Self {
                lines: chunks,
                unit_height: height.max(unit_height),
                ..Self::default()
            });
            index.set(chunk, height);
            index.prefix(chunks)
        } else {
            self.chunks.remove(&row);
            height
        };
        self.set(row, total);
    }

    pub fn chunk_prefix(&self, row: usize, chunk: usize) -> f64 {
        self.chunks
            .get(&row)
            .map_or(0., |index| index.prefix(chunk))
    }

    pub fn chunk_height(&self, row: usize, chunk: usize) -> f64 {
        self.chunks
            .get(&row)
            .map_or_else(|| self.height(row), |index| index.height(chunk))
    }

    pub fn locate_chunk(&self, row: usize, offset: f64) -> (usize, f64) {
        self.chunks
            .get(&row)
            .map_or((0, offset), |index| index.locate_content(offset))
    }

    pub fn prefix(&self, row: usize) -> f64 {
        let mut sum = self.raw_prefix(row);
        for range in &self.hidden {
            if range.start >= row {
                break;
            }
            sum -= self.raw_prefix(range.end.min(row)) - self.raw_prefix(range.start);
        }
        sum
    }

    fn raw_prefix(&self, row: usize) -> f64 {
        let mut index = row.min(self.lines);
        let mut sum = index as f64 * self.unit_height;
        while index > 0 {
            sum += self.sums.get(&index).copied().unwrap_or_default();
            index &= index - 1;
        }
        sum
    }

    /// Zed's one-page overscroll: the final display line may reach the top.
    pub fn max_offset(&self) -> f64 {
        (self.prefix(self.lines) - self.last_line_height).max(0.)
    }

    pub fn locate(&self, offset: f64) -> (usize, f64) {
        let offset = offset.clamp(0., self.max_offset());
        self.locate_content(offset)
    }

    fn locate_content(&self, offset: f64) -> (usize, f64) {
        let mut low = 0;
        let mut high = self.lines;
        while low + 1 < high {
            let middle = low + (high - low) / 2;
            if self.prefix(middle) <= offset {
                low = middle;
            } else {
                high = middle;
            }
        }
        (low, (offset - self.prefix(low)).max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_include_wrapping_and_skip_hidden_source_rows() {
        let mut index = HeightIndex::default();
        index.reset(6);
        index.set(1, 72.);
        index.set(2, 0.);
        index.set(3, 0.);
        assert_eq!(index.prefix(4), 96.);
        assert_eq!(index.max_offset(), 120.);
        assert_eq!(index.locate(96.), (4, 0.));
        assert_eq!(index.locate(60.), (1, 36.));
        index.invalidate_from(1, 10);
        assert_eq!(index.max_offset(), 216.);
        assert!(index.sums.is_empty());
    }

    #[test]
    fn local_reflow_invalidates_only_measured_rows_in_the_block() {
        let mut index = HeightIndex::default();
        index.reset(10_000_000);
        index.record(1, 0, 48., 1);
        index.record(2, 0, 72., 2);
        index.record(100, 0, 0., 1);
        index.record(9_999_999, 0, 96., 1);
        index.invalidate_range(2..9_999_999);
        assert_eq!(index.chunk_prefix(2, 1), 0.);
        assert_eq!(index.height(2), 24.);
        assert_eq!(index.height(100), 24.);
        assert_eq!(index.prefix(10_000_000), 10_000_000. * 24. + 24. + 72.);
    }

    #[test]
    fn ordinary_large_documents_need_no_per_line_allocation() {
        let mut index = HeightIndex::default();
        index.reset(10_000_000);
        index.set(100, 24.);
        assert!(index.heights.is_empty());
        assert!(index.sums.is_empty());
        index.set(9_999_999, 240.);
        assert_eq!(index.locate(index.max_offset()), (9_999_999, 216.));
        assert!(index.sums.len() < 32);
    }

    #[test]
    fn folded_ranges_are_compact_and_include_measured_heights() {
        let mut index = HeightIndex::default();
        index.reset(10_000_000);
        index.record(100, 0, 240., 2);
        index.set_hidden(vec![1..9_999_999, 10..200]);
        assert_eq!(index.prefix(9_999_999), 24.);
        assert_eq!(index.locate(24.), (9_999_999, 0.));
        assert_eq!(index.max_offset(), 24.);
        assert_eq!(index.hidden.len(), 1);
        assert_eq!(index.heights.len(), 1);
        index.set_hidden(Vec::new());
        assert_eq!(index.prefix(101), 100. * 24. + 480.);
    }

    #[test]
    fn long_line_chunks_keep_measured_offsets_and_final_line_endpoint() {
        let mut index = HeightIndex::default();
        index.reset(1);
        index.record(0, 0, 340., 3);
        index.record(0, 1, 408., 3);
        index.record(0, 2, 68., 3);
        index.set_last_line_height(34.);
        assert_eq!(index.max_offset(), 782.);
        assert_eq!(index.chunk_prefix(0, 2), 748.);
        assert_eq!(index.locate_chunk(0, 782.), (2, 34.));
        index.invalidate_from(0, 1);
        assert_eq!(index.max_offset(), 0.);
        assert_eq!(index.locate_chunk(0, 0.), (0, 0.));
    }
}
