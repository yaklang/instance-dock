use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{IoContext, Result};
use crate::models::PersistedState;
use crate::paths;

pub struct StateStore {
    path: PathBuf,
}

impl StateStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_path() -> Self {
        Self::new(paths::state_file())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<PersistedState> {
        if !self.path.exists() {
            return Ok(PersistedState::default());
        }
        let data = fs::read(&self.path).ctx(self.path.clone())?;
        if data.is_empty() {
            return Ok(PersistedState::default());
        }
        let mut state: PersistedState = serde_json::from_slice(&data)
            .map_err(|error| crate::YTrayError::State(format!("state.json 解析失败：{error}")))?;
        if state.settings.debug_port < 1024 {
            state.settings.debug_port = 9222;
        }
        Ok(state)
    }

    /// Atomic replace: write a sibling temporary file, fsync, rename, then
    /// restrict permissions to the current user.
    pub fn save(&self, state: &PersistedState) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).ctx(parent.to_path_buf())?;
        }
        let temporary = self.path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(state)
            .map_err(|error| crate::YTrayError::State(format!("state.json 序列化失败：{error}")))?;
        {
            let mut file = fs::File::create(&temporary).ctx(temporary.clone())?;
            file.write_all(&json).ctx(temporary.clone())?;
            file.sync_all().ctx(temporary.clone())?;
        }
        fs::rename(&temporary, &self.path).ctx(self.path.clone())?;
        let _ = paths::restrict_file(&self.path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{BrowserRuntime, RuntimeSource};
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ytray-state-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip_preserves_runtimes_and_restricts_permissions() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("state.json");
        let store = StateStore::new(path.clone());
        let mut state = PersistedState::default();
        state.runtimes.push(BrowserRuntime::new(
            "Google Chrome",
            "145.0.1",
            PathBuf::from("/usr/bin/google-chrome"),
            RuntimeSource::System,
            Some(crate::models::BrowserKind::Chrome),
        ));
        state.settings.debug_port = 9300;
        store.save(&state).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.runtimes.len(), 1);
        assert_eq!(loaded.settings.debug_port, 9300);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_and_empty_files_yield_defaults() {
        let dir = temp_dir("missing");
        let store = StateStore::new(dir.join("state.json"));
        assert_eq!(store.load().unwrap().version, 1);
        std::fs::write(dir.join("state.json"), b"").unwrap();
        assert_eq!(store.load().unwrap().instances.len(), 0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn corrupt_file_reports_state_error() {
        let dir = temp_dir("corrupt");
        let store = StateStore::new(dir.join("state.json"));
        std::fs::write(dir.join("state.json"), b"{not json").unwrap();
        assert!(matches!(store.load(), Err(crate::YTrayError::State(_))));
        std::fs::remove_dir_all(dir).ok();
    }
}
