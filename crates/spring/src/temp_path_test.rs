use super::*;

#[test]
fn two_calls_with_the_same_label_get_different_paths() {
    let first = unique_temp_path("maven-classpath", "txt");
    let second = unique_temp_path("maven-classpath", "txt");

    assert_ne!(first, second);
    assert_eq!(first.parent(), Some(crate::java_settings::cache_dir().as_path()));
    assert_eq!(first.extension().and_then(|e| e.to_str()), Some("txt"));
}

#[test]
fn concurrent_calls_never_share_a_path() {
    let handles: Vec<_> = (0..8)
        .map(|_| std::thread::spawn(|| (0..100).map(|_| unique_temp_path("gradle-dump", "gradle")).collect::<Vec<_>>()))
        .collect();
    let mut paths: Vec<PathBuf> = handles.into_iter().flat_map(|h| h.join().unwrap()).collect();
    let total = paths.len();
    paths.sort();
    paths.dedup();

    assert_eq!(paths.len(), total);
}
