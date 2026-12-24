//! `Model Plugin Package` 目录规范、发现与配置合并。

use crate::config::{ModelEntryConfig, ProfileConfig, ProvidersConfigFile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// 受支持的 `package.yaml` 格式版本。
pub const MODEL_PACKAGE_SCHEMA_VERSION: u32 = 1;

/// 模型插件包清单与加载错误（全部携带可读文件路径）。
#[derive(Debug, Error)]
pub enum PackageError {
    #[error("failed to read model plugin package `{path}`: {message}")]
    Io { path: PathBuf, message: String },
    #[error("invalid model plugin package `{path}`: {message}")]
    InvalidPackage { path: PathBuf, message: String },
}

/// `package.yaml` 的原始结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PackageManifestFile {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileConfig>,
    #[serde(default)]
    models: BTreeMap<String, ModelEntryConfig>,
}

/// 已解析的模型插件包（`tools/` 可选，`events/` 静默忽略）。
#[derive(Debug, Clone)]
pub struct ModelPluginPackage {
    pub name: String,
    pub version: String,
    pub description: String,
    pub root: PathBuf,
    pub profiles: BTreeMap<String, ProfileConfig>,
    pub models: BTreeMap<String, ModelEntryConfig>,
    pub tools_dir: Option<PathBuf>,
}

impl ModelPluginPackage {
    /// 转成仅含 profiles/models 的配置层（不覆盖默认 Provider/模型）。
    pub fn to_config_layer(&self) -> ProvidersConfigFile {
        ProvidersConfigFile {
            schema_version: 1,
            default_provider: String::new(),
            default_model: None,
            providers: BTreeMap::new(),
            profiles: self.profiles.clone(),
            models: self.models.clone(),
            hooks: Vec::new(),
            extensions: BTreeMap::new(),
        }
    }
}

/// 按内置 < 用户包 < 项目包顺序发现模型插件包；同名包后者覆盖前者。
pub fn discover_model_packages(
    home: Option<&Path>,
    project_root: Option<&Path>,
) -> Result<Vec<ModelPluginPackage>, PackageError> {
    let mut packages: Vec<ModelPluginPackage> = Vec::new();
    if let Some(home) = home {
        let root = home.join(".xylitol").join("packages");
        scan_packages_root(&root, &mut packages)?;
    }
    if let Some(project_root) = project_root {
        let root = project_root.join(".xylitol").join("packages");
        scan_packages_root(&root, &mut packages)?;
    }
    Ok(packages)
}

/// 返回已发现包的 `tools/` 目录列表（按包名稳定排序）。
pub fn package_tools_dirs(packages: &[ModelPluginPackage]) -> Vec<PathBuf> {
    packages
        .iter()
        .filter_map(|package| package.tools_dir.clone())
        .collect()
}

/// 将包内 profiles/models 依次合并进配置单（后加载包覆盖先加载包）。
pub fn apply_packages(config: &mut ProvidersConfigFile, packages: &[ModelPluginPackage]) {
    for package in packages {
        config.merge_layer(&package.to_config_layer());
    }
}

fn scan_packages_root(root: &Path, out: &mut Vec<ModelPluginPackage>) -> Result<(), PackageError> {
    if !root.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(root).map_err(|err| PackageError::Io {
        path: root.to_path_buf(),
        message: err.to_string(),
    })?;
    let mut package_dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| PackageError::Io {
            path: root.to_path_buf(),
            message: err.to_string(),
        })?;
        let path = entry.path();
        if path.is_dir() {
            package_dirs.push(path);
        }
    }
    package_dirs.sort();
    for dir in package_dirs {
        let package = read_package_dir(&dir)?;
        out.retain(|existing| existing.name != package.name);
        out.push(package);
    }
    Ok(())
}

fn read_package_dir(dir: &Path) -> Result<ModelPluginPackage, PackageError> {
    let manifest_path = dir.join("package.yaml");
    let raw = fs::read_to_string(&manifest_path).map_err(|err| PackageError::Io {
        path: manifest_path.clone(),
        message: err.to_string(),
    })?;
    let manifest: PackageManifestFile =
        serde_yaml_ng::from_str(&raw).map_err(|err| PackageError::InvalidPackage {
            path: manifest_path.clone(),
            message: err.to_string(),
        })?;
    if manifest.schema_version != MODEL_PACKAGE_SCHEMA_VERSION {
        return Err(PackageError::InvalidPackage {
            path: manifest_path,
            message: format!(
                "unsupported schema_version {} (expected {MODEL_PACKAGE_SCHEMA_VERSION})",
                manifest.schema_version
            ),
        });
    }
    if manifest.name.trim().is_empty() {
        return Err(PackageError::InvalidPackage {
            path: manifest_path,
            message: "name must not be empty".into(),
        });
    }
    if manifest.version.trim().is_empty() {
        return Err(PackageError::InvalidPackage {
            path: manifest_path,
            message: "version must not be empty".into(),
        });
    }
    let tools_dir = dir.join("tools");
    Ok(ModelPluginPackage {
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        root: dir.to_path_buf(),
        profiles: manifest.profiles,
        models: manifest.models,
        tools_dir: tools_dir.is_dir().then_some(tools_dir),
    })
}
