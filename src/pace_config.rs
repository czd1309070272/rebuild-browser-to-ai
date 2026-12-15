//! Shared by the launcher and the execution host.
use std::{fs, io, path::Path};
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    #[serde(rename = "perSecond")]
    rate: u32,
}

pub fn read(dir: &Path) -> io::Result<u32> {
    let data = match fs::read(dir.join("speed.json")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(10),
        other => other?,
    };
    let Policy { rate } = serde_json::from_slice(&data)?;
    if rate > 100 {
        return Err(io::Error::other("invalid action rate"));
    }
    Ok(rate)
}

#[allow(dead_code)] // Only the launcher writes policy.
pub fn save(dir: &Path, rate: u32) -> io::Result<()> {
    if rate > 100 {
        return Err(io::Error::other("invalid action rate"));
    }
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("speed.{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(&Policy { rate })?)?;
    fs::rename(tmp, dir.join("speed.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_round_trip() {
        let dir = std::env::temp_dir().join(format!("aib-pace-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(read(&dir).unwrap(), 10);
        for rate in [5, 10, 20, 100, 1, 0] {
            save(&dir, rate).unwrap();
            assert_eq!(read(&dir).unwrap(), rate);
        }
        assert!(save(&dir, 101).is_err());
        fs::write(dir.join("speed.json"), b"{}").unwrap();
        assert!(read(&dir).is_err());
        fs::remove_file(dir.join("speed.json")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
