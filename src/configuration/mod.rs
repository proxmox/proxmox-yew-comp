#[cfg(feature = "dns")]
mod dns;
#[cfg(feature = "dns")]
pub use dns::DnsPanel;

mod time;
pub use time::TimePanel;

pub mod pve;

#[cfg(feature = "network")]
mod network_view;
#[cfg(feature = "network")]
pub use network_view::{NetworkView, ProxmoxNetworkView};

#[cfg(feature = "network")]
mod network_edit;
#[cfg(feature = "network")]
pub use network_edit::{NetworkEdit, ProxmoxNetworkEdit};

#[cfg(feature = "network")]
use proxmox_network_api::NetworkInterfaceType;
#[cfg(feature = "network")]
use pwt::tr;

#[cfg(feature = "network")]
pub fn format_network_interface_type(interface_type: NetworkInterfaceType) -> String {
    match interface_type {
        NetworkInterfaceType::Loopback => tr!("Loopback"),
        NetworkInterfaceType::Eth => tr!("Network Device"),
        NetworkInterfaceType::Bridge => tr!("Linux Bridge"),
        NetworkInterfaceType::Bond => tr!("Linux Bond"),
        NetworkInterfaceType::Vlan => tr!("Linux VLAN"),
        NetworkInterfaceType::Alias => tr!("Alias"),
        NetworkInterfaceType::Unknown => tr!("Unknown"),
    }
}

use yew::AttrValue;

use crate::form::pve::PveGuestType;
use crate::percent_encoding::percent_encode_component;

fn guest_base_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let guest_type = match guest_type {
        PveGuestType::Lxc => "lxc",
        PveGuestType::Qemu => "qemu",
    };

    if let Some(remote) = remote {
        format!(
            "/pve/remotes/{}/{}/{}",
            percent_encode_component(remote),
            guest_type,
            vmid
        )
    } else {
        format!(
            "/nodes/{}/{}/{}",
            percent_encode_component(node),
            guest_type,
            vmid
        )
    }
}

fn with_node_hint(mut url: String, node: &str, remote: &Option<AttrValue>) -> String {
    if remote.is_some() && !node.is_empty() {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str("node=");
        url.push_str(&percent_encode_component(node));
    }
    url
}

/// URL for reading the guest configuration, including pending changes.
pub fn guest_config_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let mut url = guest_config_submit_url(vmid, node, remote, guest_type);
    if remote.is_some() {
        url.push_str("?state=pending");
    }
    with_node_hint(url, node, remote)
}

/// URL for updating the guest configuration. Only reads accept the `state` query parameter.
pub fn guest_config_submit_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let base_url = guest_base_url(vmid, node, remote, guest_type);
    format!("{base_url}/config")
}

pub fn guest_pending_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let base_url = guest_base_url(vmid, node, remote, guest_type);
    with_node_hint(format!("{base_url}/pending"), node, remote)
}

pub fn guest_resize_disk_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let base_url = guest_base_url(vmid, node, remote, guest_type);
    format!("{base_url}/resize")
}

pub fn guest_move_volume_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let name = if remote.is_some() {
        "move-volume"
    } else {
        "move_volume"
    };
    let base_url = guest_base_url(vmid, node, remote, guest_type);
    format!("{base_url}/{name}")
}

pub fn guest_move_disk_url(
    vmid: u32,
    node: &AttrValue,
    remote: &Option<AttrValue>,
    guest_type: PveGuestType,
) -> String {
    let name = if remote.is_some() {
        "move-disk"
    } else {
        "move_disk"
    };
    let base_url = guest_base_url(vmid, node, remote, guest_type);
    format!("{base_url}/{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_pending_reads_pass_the_node_if_known() {
        let node = "node-1".into();
        let remote = Some("remote1".into());
        assert_eq!(
            guest_pending_url(100, &node, &remote, PveGuestType::Lxc),
            "/pve/remotes/remote1/lxc/100/pending?node=node%2D1",
        );
        assert_eq!(
            guest_pending_url(100, &"".into(), &remote, PveGuestType::Qemu),
            "/pve/remotes/remote1/qemu/100/pending",
        );
        assert_eq!(
            guest_pending_url(100, &node, &None, PveGuestType::Lxc),
            "/nodes/node%2D1/lxc/100/pending",
        );
    }

    #[test]
    fn only_remote_config_reads_request_pending_state() {
        let node = "node-1".into();
        let remote = Some("remote1".into());
        assert_eq!(
            guest_config_url(100, &node, &remote, PveGuestType::Qemu),
            "/pve/remotes/remote1/qemu/100/config?state=pending&node=node%2D1",
        );
        assert_eq!(
            guest_config_url(100, &"".into(), &remote, PveGuestType::Lxc),
            "/pve/remotes/remote1/lxc/100/config?state=pending",
        );
        assert_eq!(
            guest_config_submit_url(100, &node, &remote, PveGuestType::Lxc),
            "/pve/remotes/remote1/lxc/100/config",
        );
        assert_eq!(
            guest_config_url(100, &node, &None, PveGuestType::Lxc),
            guest_config_submit_url(100, &node, &None, PveGuestType::Lxc),
        );
    }
}
