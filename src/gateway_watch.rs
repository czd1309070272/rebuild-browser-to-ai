use super::*;
fn watch_file() -> Result<fs::File> {
    Ok(fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(root().join("watch.lock"))?)
}
pub(super) fn running() -> Result<bool> {
    let f = watch_file()?;
    match f.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(e) => Err(e.into()),
    }
}
pub(super) async fn supervisor(cmd: &str, me: &Identity) -> Result<()> {
    let enabled = root().join("watch.enabled");
    if cmd == "stop" {
        if enabled.try_exists()? {
            fs::remove_file(enabled)?;
        }
        return Ok(());
    }
    if cmd == "start" {
        fs::write(&enabled, b"local")?;
        if running()? {
            return Ok(());
        }
        use std::process::{Command, Stdio};
        let mut child = Command::new(std::env::current_exe()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            crate::cli::keep_std_handles_here();
            child.creation_flags(0x08000000);
        }
        let mut p = child
            .args(["gateway", "watch"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        for _ in 0..40 {
            if running()? {
                return Ok(());
            }
            if p.try_wait()?.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        bail!("gateway watcher not ready")
    }
    let lockfile = watch_file()?;
    lockfile.try_lock()?;
    let connection = tokio::spawn(hub::maintain());
    while enabled.try_exists()? {
        // Resolve only paired device IDs. No unsolicited browser commands.
        if let Ok(found) = discovery::scan().await {
            for (id, details) in found {
                if !enabled.try_exists()? {
                    break;
                }
                let Ok(mut row) = get(&id) else { continue };
                if row.paused || details.addresses.contains(&row.address) {
                    continue;
                }
                let old = row.address;
                for addr in details.addresses {
                    row.address = addr;
                    if request(me, &row, Action::Health).await.is_ok() {
                        if let Ok(_guard) = lock() {
                            if let Ok(current) = get(&id) {
                                if !current.paused
                                    && current.address == old
                                    && enabled.try_exists()?
                                {
                                    save(&row)?
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }
        for _ in 0..30 {
            if !enabled.try_exists()? {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    }
    connection.abort();
    Ok(())
}
