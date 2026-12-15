//! One cross-process lease per logical input. Never queue future slots.
use crate::pace_config;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, TryLockError},
    io::{Read, Seek, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub struct Lease(File);

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .try_into()?)
}

fn stamp(file: &mut File) -> Result<()> {
    file.rewind()?;
    file.write_all(&now()?.to_le_bytes())?;
    Ok(())
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Completion spacing also covers a delayed dispatch. The admission stamp
        // remains if the process is killed while Chrome is handling the action.
        let _ = stamp(&mut self.0);
    }
}

/// None preserves the original unpaced batch path.
pub async fn acquire() -> Result<Option<Lease>> {
    let dir = crate::home::root();
    fs::create_dir_all(&dir)?;
    loop {
        let rate = pace_config::read(&dir).context("check speed.json in launcher options")?;
        if rate == 0 {
            return Ok(None);
        }
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("speed.clock"))?;
        let wait = match file.try_lock() {
            Ok(()) => {
                let mut bytes = [0; 8];
                if file.metadata()?.len() != 0 {
                    file.read_exact(&mut bytes)?;
                }
                let last = u64::from_le_bytes(bytes);
                let current = now()?;
                ensure!(
                    current >= last,
                    "system clock moved backwards, check device time"
                );
                let gap = 1_000_000_000u64.div_ceil(rate.into());
                let remaining = gap.saturating_sub(current - last);
                if remaining == 0 {
                    stamp(&mut file)?;
                    return Ok(Some(Lease(file)));
                }
                Duration::from_nanos(remaining).min(Duration::from_millis(50))
            }
            Err(TryLockError::WouldBlock) => Duration::from_millis(10),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        };
        drop(file);
        tokio::time::sleep(wait).await;
    }
}
