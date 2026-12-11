use super::{computer_name, token};
use anyhow::{Context, Result, ensure};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

const SERVICE: &str = "_aib._tcp.local.";

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

// Publish an already-written file so concurrent starts see the same complete ID.
fn device_id(dir: &Path) -> Result<String> {
    let path = dir.join("discovery-id");
    if !path.try_exists()? {
        std::fs::create_dir_all(dir)?;
        let candidate = token();
        let temp = dir.join(format!("discovery-{candidate}.tmp"));
        std::fs::write(&temp, &candidate)?;
        let result = std::fs::hard_link(&temp, &path);
        std::fs::remove_file(temp)?;
        if let Err(e) = result {
            if e.kind() != std::io::ErrorKind::AlreadyExists { return Err(e.into()); }
        }
    }
    let id = std::fs::read_to_string(path)?;
    ensure!(valid_id(&id), "invalid saved discovery ID");
    Ok(id)
}

pub(super) fn announce(bound: SocketAddr) -> Result<ServiceDaemon> {
    let id = device_id(&crate::home::root())?;
    let name = computer_name();
    let properties = [("id", id.as_str()), ("name", name.as_str())];
    let host = format!("aib-{id}.local.");
    let address = if bound.ip().is_unspecified() { String::new() } else { bound.ip().to_string() };
    let info = ServiceInfo::new(SERVICE, &id, &host, address.as_str(), bound.port(), &properties[..])?;
    let daemon = ServiceDaemon::new()?;
    daemon.register(if address.is_empty() { info.enable_addr_auto() } else { info })?;
    Ok(daemon)
}

#[derive(Default)]
struct Devices(BTreeMap<String, (String, BTreeSet<SocketAddr>)>);

impl Devices {
    fn observe(&mut self, id: &str, name: &str, port: u16, ips: impl IntoIterator<Item = Ipv4Addr>) {
        if !valid_id(id) || port == 0 { return; }
        for ip in ips {
            if ip.is_loopback() || ip.is_unspecified() { continue; }
            let entry = self.0.entry(id.to_ascii_lowercase()).or_insert_with(|| {
                (name.chars().filter(|c| !c.is_control()).take(64).collect(), BTreeSet::new())
            });
            entry.1.insert(SocketAddr::new(ip.into(), port));
        }
    }
}

pub(super) async fn browse(as_json: bool) -> Result<()> {
    let daemon = ServiceDaemon::new()?;
    let events = daemon.browse(SERVICE)?;
    let until = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut devices = Devices::default();
    while let Ok(event) = tokio::time::timeout_at(until, events.recv_async()).await {
        if let ServiceEvent::ServiceResolved(info) = event.context("discovery stopped")? {
            if let Some(id) = info.get_property_val_str("id") {
                devices.observe(id, info.get_property_val_str("name").unwrap_or("AIB"), info.get_port(), info.get_addresses_v4());
            }
        }
        if tokio::time::Instant::now() >= until { break; }
    }
    daemon.stop_browse(SERVICE)?;
    daemon.shutdown()?;
    if as_json {
        let rows: Vec<_> = devices.0.into_iter().map(|(id, (name, addresses))| {
            serde_json::json!({ "id": id, "name": name, "addresses": addresses })
        }).collect();
        println!("{}", serde_json::to_string(&rows)?);
        return Ok(());
    }
    if devices.0.is_empty() { println!("No AIB devices discovered."); }
    for (id, (name, addresses)) in devices.0 {
        let addresses: Vec<_> = addresses.iter().map(ToString::to_string).collect();
        println!("{name}  {id}  {}", addresses.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_announcements_and_interfaces_merge_but_names_can_repeat() {
        let mut devices = Devices::default();
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        let ip = Ipv4Addr::new(192, 168, 1, 1);
        let other = Ipv4Addr::new(192, 168, 2, 1);
        devices.observe(&a, "PC", 7799, [ip]);
        devices.observe(&a, "PC", 7799, [ip, other]);
        devices.observe(&b, "PC", 7799, [other]);
        assert_eq!(devices.0.len(), 2);
        assert_eq!(devices.0[&a].1.len(), 2);
    }
}
