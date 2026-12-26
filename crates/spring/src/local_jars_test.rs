use std::cmp::Ordering;

use super::*;

#[test]
fn versions_compare_by_their_numbers_and_a_release_beats_its_qualified_build() {
    assert_eq!(compare_versions("1.18.48", "1.18.9"), Ordering::Greater);
    assert_eq!(compare_versions("1.18.48", "1.18.48-edge"), Ordering::Greater);
    assert_eq!(compare_versions("edge-SNAPSHOT", "1.16.0"), Ordering::Less);
    assert_eq!(compare_versions("1.18.42", "1.18.42"), Ordering::Equal);
}
