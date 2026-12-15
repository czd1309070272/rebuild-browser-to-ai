use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub fn digest(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub api_version: u32,
    pub entry: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub activation: Activation,
    pub requires: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activation {
    pub tasks: Vec<String>,
    pub components: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Package {
    pub manifest: Manifest,
    pub source: String,
}

fn read(path: &Path) -> Result<String> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 128 * 1024,
        "expected small regular file"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "reparse points forbidden"
        );
    }
    Ok(fs::read_to_string(path)?)
}

pub fn valid_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

impl Package {
    pub fn load(dir: &Path) -> Result<Self> {
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "expected plugin directory"
        );
        let pkg = Self {
            manifest: serde_json::from_str(
                read(&dir.join("plugin.json"))?.trim_start_matches('\u{feff}'),
            )?,
            source: read(&dir.join("main.js"))?,
        };
        pkg.validate()?;
        Ok(pkg)
    }

    pub fn validate(&self) -> Result<()> {
        let m = &self.manifest;
        ensure!(
            valid_id(&m.id)
                && m.version.split('.').count() == 3
                && m.version
                    .split('.')
                    .all(|v| v.parse::<u32>().is_ok_and(|n| n.to_string() == v)),
            "invalid id or version"
        );
        ensure!(
            m.api_version == 1 && m.entry == "main.js" && m.requires == ["selection.v1"],
            "unsupported_capability"
        );
        ensure!(
            m.permissions
                .iter()
                .all(|s| matches!(s.as_str(), "selection.read" | "selection.append"))
                && m.permissions.iter().any(|s| s == "selection.read"),
            "unsupported permission"
        );
        ensure!(
            self.source.len() <= 128 * 1024 && m.description.len() <= 512,
            "package too large"
        );
        Ok(())
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }
}
