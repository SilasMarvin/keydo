use super::region_summary;
use crate::diff::DEFAULT_CONTEXT;
use crate::diff::unified_regions;

#[test]
fn nearby_changes_collapse_to_one_hunk_entry() {
    // Changes at new lines 1 and 5 are within 2*context ⇒ one region ⇒ one entry, so
    // the picker no longer lists redundant sub-hunks that share a preview.
    let old = "a\nb\nc\nd\ne\nf\n";
    let new = "A\nb\nc\nd\nE\nf\n";
    let regions = unified_regions(Some(old), new, DEFAULT_CONTEXT);
    assert_eq!(regions.len(), 1, "close changes must merge into a single hunk");
    let (line, code) = region_summary(&regions[0]);
    assert_eq!(line, 0, "jump target is the first added line");
    assert_eq!(code, 'M');
}

#[test]
fn distant_changes_are_separate_entries_with_distinct_targets() {
    let old: String = (0..20).map(|i| format!("l{i}\n")).collect();
    let mut lines: Vec<String> = (0..20).map(|i| format!("l{i}")).collect();
    lines[1] = "X".into();
    lines[18] = "Y".into();
    let new: String = lines.iter().map(|l| format!("{l}\n")).collect();

    let regions = unified_regions(Some(&old), &new, DEFAULT_CONTEXT);
    let targets: Vec<_> = regions.iter().map(region_summary).collect();
    assert_eq!(targets.len(), 2, "distant changes stay separate");
    assert_ne!(targets[0].0, targets[1].0, "each entry targets a distinct line");
    assert_eq!(targets, vec![(1, 'M'), (18, 'M')]);
}

#[test]
fn full_deletion_targets_line_zero_as_delete() {
    let regions = unified_regions(Some("a\nb\nc\n"), "", DEFAULT_CONTEXT);
    assert_eq!(regions.len(), 1);
    assert_eq!(region_summary(&regions[0]), (0, 'D'));
}
