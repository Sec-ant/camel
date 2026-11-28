//! Restores reviewed regions omitted from a translation request.

use std::collections::BTreeSet;

use camel::{
    Page,
    analysis::{AnalysisMetadata, RegionGeometry},
};

pub(super) fn restore_preserved(page: &mut Page, preserved: Vec<(usize, camel::Region)>) {
    for (position, region) in preserved {
        page.regions.insert(position, region);
    }
}

pub(super) fn take_preserved_geometry(
    analysis: &mut Option<AnalysisMetadata>,
    ids: &BTreeSet<u32>,
) -> Vec<(usize, RegionGeometry)> {
    let mut preserved = Vec::new();
    if ids.is_empty() {
        return preserved;
    }
    if let Some(analysis) = analysis {
        for (position, region) in std::mem::take(&mut analysis.regions)
            .into_iter()
            .enumerate()
        {
            if ids.contains(&region.region_id) {
                preserved.push((position, region));
            } else {
                analysis.regions.push(region);
            }
        }
    }
    preserved
}

pub(super) fn restore_preserved_geometry(
    analysis: &mut Option<AnalysisMetadata>,
    preserved: Vec<(usize, RegionGeometry)>,
) {
    if let Some(analysis) = analysis {
        for (position, region) in preserved {
            analysis.regions.insert(position, region);
        }
    }
}
