use super::*;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::{BTreeMap, BTreeSet};
const KIND: &str = "_aibnode._tcp.local.";
pub fn announce(id: &str, addr: SocketAddr) -> Result<ServiceDaemon> {
    ensure!(lan(addr) && valid_pin(id));
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Node".into());
    let short = &id[..32];
    let info = ServiceInfo::new(
        KIND,
        short,
        &format!("aib-{short}.local."),
        addr.ip().to_string().as_str(),
        addr.port(),
        &[("id", id), ("name", name.as_str())][..],
    )?;
    let daemon = ServiceDaemon::new()?;
    daemon.register(info)?;
    Ok(daemon)
}
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Device {
    pub name: String,
    pub addresses: BTreeSet<SocketAddr>,
}
pub type List = BTreeMap<String, Device>;
pub async fn scan() -> Result<List> {
    let daemon = ServiceDaemon::new()?;
    let events = daemon.browse(KIND)?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut devices = List::new();
    while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, events.recv_async()).await {
        if let ServiceEvent::ServiceResolved(info) = event {
            if let Some(id) = info.get_property_val_str("id").filter(|s| valid_pin(s)) {
                for ip in info.get_addresses_v4() {
                    let addr = SocketAddr::new(ip.into(), info.get_port());
                    if !lan(addr) || addr.ip().is_loopback() {
                        continue;
                    }
                    let row = devices.entry(id.into()).or_default();
                    row.name = info
                        .get_property_val_str("name")
                        .unwrap_or("Node")
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(48)
                        .collect();
                    row.addresses.insert(addr);
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    daemon.stop_browse(KIND)?;
    daemon.shutdown()?;
    Ok(devices)
}
