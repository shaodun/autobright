use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub version: u32,
    pub apply_on_start: bool,
    pub merge_displays: bool,
    pub monitors: BTreeMap<String, MonitorPreference>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            apply_on_start: true,
            merge_displays: false,
            monitors: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorPreference {
    pub name: String,
    pub brightness: u32,
}

impl AppConfig {
    pub fn remember(&mut self, id: impl Into<String>, name: impl Into<String>, value: u32) {
        self.monitors.insert(
            id.into(),
            MonitorPreference {
                name: name.into(),
                brightness: value.min(100),
            },
        );
    }
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn discover() -> io::Result<Self> {
        let dirs = ProjectDirs::from("xyz", "xyz", "AutoBright")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法确定用户配置目录"))?;
        Ok(Self::at(dirs.config_dir().join("config.toml")))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> io::Result<AppConfig> {
        match fs::read_to_string(&self.path) {
            Ok(content) => toml::from_str(&content).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("配置文件格式错误（{}）: {error}", self.path.display()),
                )
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(AppConfig::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, config: &AppConfig) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }

        let content = toml::to_string_pretty(config).map_err(io::Error::other)?;
        fs::write(&self.path, content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_path(name: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "autobright-{name}-{}-{unique}.toml",
            std::process::id(),
        ))
    }

    #[test]
    fn missing_file_uses_defaults() {
        let path = temp_config_path("missing");
        let _ = fs::remove_file(&path);
        let config = ConfigStore::at(path).load().unwrap();

        assert_eq!(config, AppConfig::default());
        assert!(config.apply_on_start);
    }

    #[test]
    fn round_trip_preserves_monitor_preferences() {
        let path = temp_config_path("roundtrip");
        let store = ConfigStore::at(&path);
        let mut config = AppConfig {
            merge_displays: true,
            ..AppConfig::default()
        };
        config.remember("DISPLAY\\ABC", "Office monitor", 63);
        store.save(&config).unwrap();

        assert_eq!(store.load().unwrap(), config);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn brightness_is_clamped_before_persisting() {
        let mut config = AppConfig::default();
        config.remember("display", "Display", 150);

        assert_eq!(config.monitors["display"].brightness, 100);
    }
}
