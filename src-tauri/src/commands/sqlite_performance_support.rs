//! Disposable fixtures only: never load Storage, keychain, or saved connections.
use crate::models::ConnConfig;
use std::{path::PathBuf, time::Instant};

pub(crate) struct Fixture {
    pub config: ConnConfig,
    pub dir: PathBuf,
}
impl Fixture {
    pub fn new() -> Self {
        let id = format!("dbterm-perf-recheck-{}", uuid::Uuid::new_v4().simple());
        let dir = std::env::temp_dir().join(&id);
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("fixture.sqlite");
        std::fs::File::create(&path).unwrap();
        let config = serde_json::from_value(serde_json::json!({
            "id":id,"name":"仅临时性能测试","type":"sqlite","filePath":path,
            "useSsl":false,"createdAt":0,"updatedAt":0
        }))
        .unwrap();
        Self { config, dir }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Only the freshly created UUID tree belongs to this fixture.
        if self
            .dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("dbterm-perf-recheck-")
        {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}
pub(crate) fn rss_kib() -> Option<u64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    String::from_utf8(output.stdout).ok()?.trim().parse().ok()
}
pub(crate) fn fd_count() -> Option<usize> {
    std::fs::read_dir("/dev/fd")
        .ok()
        .map(|entries| entries.count())
}
pub(crate) fn report(operation: &str, round: usize, rows: usize, start: Instant) {
    println!(
        "PERF_RECHECK {}",
        serde_json::json!({"operation":operation,"round":round,"rows":rows,
        "elapsed_ms":start.elapsed().as_millis(),"rss_kib":rss_kib(),"fd_count":fd_count()})
    );
}
