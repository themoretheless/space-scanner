//! Lifecycle of the largest-file & insights query, independent of rendering and thread delivery.

use space_core::{NodeId, SizeMode};

pub const SIZE_STARTS: [u64; 6] = [0, 1 << 20, 10 << 20, 100 << 20, 1 << 30, 10 << 30];
pub fn size_bucket(bytes: u64) -> usize {
    SIZE_STARTS.partition_point(|&n| n <= bytes) - 1
}

#[derive(Default)]
pub struct Histogram {
    pub counts: [usize; SIZE_STARTS.len()],
    pub bytes: [u128; SIZE_STARTS.len()],
    pub indexed: usize,
}
impl Histogram {
    pub fn csv(&self) -> String {
        use std::fmt::Write;
        let mut csv =
            String::from("min_bytes_inclusive,max_bytes_exclusive,file_count,total_bytes\n");
        for (i, min) in SIZE_STARTS.iter().enumerate() {
            let max = SIZE_STARTS
                .get(i + 1)
                .map(u64::to_string)
                .unwrap_or_default();
            let _ = writeln!(csv, "{min},{max},{},{}", self.counts[i], self.bytes[i]);
        }
        csv
    }
}

pub type LargestRow = (NodeId, String, u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InsightTab {
    #[default]
    Files,
    Folders,
    Oldest,
    Duplicates,
    Types,
    Sizes,
    Consumers,
}

impl InsightTab {
    pub const ALL: [Self; 7] = [
        Self::Files,
        Self::Folders,
        Self::Oldest,
        Self::Duplicates,
        Self::Types,
        Self::Sizes,
        Self::Consumers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Folders => "Folders",
            Self::Oldest => "Oldest",
            Self::Duplicates => "Duplicates",
            Self::Types => "Types",
            Self::Sizes => "Sizes",
            Self::Consumers => "Consumers",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InsightData {
    pub extensions: space_core::ExtensionIndex,
    pub consumers: Vec<NodeId>,
    pub files: Vec<LargestRow>,
    pub folders: Vec<LargestRow>,
    pub oldest: Vec<(NodeId, String, u64, u64)>,
    pub duplicates: Vec<(String, u64, Vec<NodeId>)>,
    pub types: Vec<(String, u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LargestRequest {
    siblings: bool,
    limit: usize,
    minimum: u64,
    generation: u64,
    focus: NodeId,
    mode: SizeMode,
}

#[derive(Default)]
pub struct LargestFiles {
    pub siblings: bool,
    pub minimum: u64,
    pub bucket: Option<usize>,
    pub checked: Option<space_core::ContentMatches>,
    generation: u64,
    request: Option<LargestRequest>,
    ready: bool,
    data: InsightData,
}

impl LargestFiles {
    pub fn invalidate(&mut self) {
        self.bucket = None;
        self.checked = None;
        self.request = None;
        self.ready = false;
        self.data = InsightData::default();
    }

    pub fn choose_bucket(&mut self, bucket: Option<usize>) {
        self.bucket = bucket.filter(|&b| b < SIZE_STARTS.len());
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn set_checked(&mut self, result: Option<space_core::ContentMatches>) {
        self.generation = self.generation.wrapping_add(1);
        self.checked = result;
    }
    pub fn state_token(&self) -> (u64, bool) {
        (self.generation, self.ready)
    }

    #[cfg(test)]
    pub fn begin(&mut self, focus: NodeId, mode: SizeMode) -> Option<LargestRequest> {
        self.begin_with_limit(
            focus,
            mode,
            crate::settings::AppSettings::default().largest_limit,
        )
    }

    /// Only the first frame for a given query starts work, including while it is running.
    pub fn begin_with_limit(
        &mut self,
        focus: NodeId,
        mode: SizeMode,
        limit: usize,
    ) -> Option<LargestRequest> {
        if self.request.is_some_and(|r| {
            r.focus == focus
                && r.mode == mode
                && r.limit == limit
                && r.minimum == self.minimum
                && r.siblings == self.siblings
        }) {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.checked = None;
        self.bucket = None;
        let request = LargestRequest {
            siblings: self.siblings,
            minimum: self.minimum,
            limit,
            generation: self.generation,
            focus,
            mode,
        };
        self.request = Some(request);
        self.ready = false;
        self.data = InsightData::default();
        Some(request)
    }

    #[cfg(test)]
    pub fn complete(&mut self, request: LargestRequest, rows: Vec<LargestRow>) {
        self.complete_data(
            request,
            InsightData {
                files: rows,
                ..InsightData::default()
            },
        );
    }

    pub fn complete_data(&mut self, request: LargestRequest, data: InsightData) {
        // A rescan can reuse node IDs. Comparing focus/mode alone accepts stale results.
        if self.request == Some(request) {
            self.data = data;
            self.ready = true;
        }
    }

    pub fn failed(&mut self, request: LargestRequest) {
        if self.request == Some(request) {
            self.invalidate();
        }
    }

    pub fn is_loading(&self) -> bool {
        self.request.is_some() && !self.ready
    }

    #[cfg(test)]
    pub fn rows(&self) -> &[LargestRow] {
        &self.data.files
    }

    pub fn data(&self) -> &InsightData {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_groups_are_disjoint_exhaustive_and_export_exact_boundaries() {
        for (index, &boundary) in SIZE_STARTS.iter().enumerate() {
            assert_eq!(size_bucket(boundary), index);
            if index > 0 {
                assert_eq!(size_bucket(boundary - 1), index - 1);
            }
        }
        assert_eq!(size_bucket(u64::MAX), 5);
        let mut h = Histogram::default();
        h.counts[5] = 2;
        h.bytes[5] = 2 * u64::MAX as u128;
        let out = h.csv();
        assert_eq!(out.lines().count(), 7);
        assert!(out.contains("0,1048576,0,0\n"));
        assert!(out.ends_with("10737418240,,2,36893488147419103230\n"));
    }

    #[test]
    fn repeated_frames_start_one_query_even_for_an_empty_result() {
        let mut files = LargestFiles::default();
        let request = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        for _ in 0..120 {
            assert_eq!(files.begin(NodeId(0), SizeMode::OnDisk), None);
        }
        assert!(files.is_loading());
        files.complete(request, vec![]);
        assert!(!files.is_loading());
        assert_eq!(files.begin(NodeId(0), SizeMode::OnDisk), None);
    }

    #[test]
    fn old_tree_results_do_not_replace_a_rescan_with_the_same_node_ids() {
        let mut files = LargestFiles::default();
        let old = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        files.invalidate();
        let new = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        files.complete(old, vec![(NodeId(999), "old".into(), 100)]);
        assert!(files.is_loading());
        assert!(files.rows().is_empty());
        files.complete(new, vec![(NodeId(1), "new".into(), 10)]);
        files.complete(old, vec![]);
        assert_eq!(files.rows(), &[(NodeId(1), "new".into(), 10)]);
    }

    #[test]
    fn out_of_order_navigation_and_mode_changes_keep_the_latest_query() {
        let mut files = LargestFiles::default();
        let a = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        let b = files.begin(NodeId(1), SizeMode::OnDisk).unwrap();
        let c = files.begin(NodeId(0), SizeMode::Apparent).unwrap();
        files.complete(b, vec![]);
        files.failed(a);
        assert!(files.is_loading());
        files.complete(c, vec![]);
        assert!(!files.is_loading());
        assert_eq!(files.begin(NodeId(0), SizeMode::Apparent), None);
    }

    #[test]
    fn failed_spawn_can_be_retried_and_invalidated_results_are_ignored() {
        let mut files = LargestFiles::default();
        let old = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        files.failed(old);
        assert!(!files.is_loading());
        let retry = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        assert_ne!(old, retry);
        files.invalidate();
        files.complete(retry, vec![(NodeId(1), "late".into(), 1)]);
        assert!(files.rows().is_empty());
        assert!(!files.is_loading());
    }

    #[test]
    fn insight_data_tracks_all_tabs_for_active_generation() {
        let mut files = LargestFiles::default();
        let r1 = files.begin(NodeId(0), SizeMode::OnDisk).unwrap();
        let data = InsightData {
            extensions: Default::default(),
            consumers: vec![NodeId(2)],
            files: vec![(NodeId(1), "big.bin".into(), 500)],
            folders: vec![(NodeId(2), "build".into(), 1000)],
            oldest: vec![(NodeId(3), "old.zip".into(), 200, 1_600_000_000)],
            duplicates: vec![("dup.dmg".into(), 300, vec![NodeId(4), NodeId(5)])],
            types: vec![("dmg".into(), 300, 2)],
        };
        files.complete_data(r1, data.clone());
        assert_eq!(files.data(), &data);
    }
}
