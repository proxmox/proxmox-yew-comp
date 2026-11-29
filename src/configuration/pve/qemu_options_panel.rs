use std::rc::Rc;

use pwt::props::SubmitCallback;
use serde_json::Value;

use yew::html::IntoPropValue;
use yew::virtual_dom::{VComp, VNode};

use pwt::prelude::*;

use crate::configuration::{guest_config_submit_url, guest_config_url, guest_pending_url};
use crate::form::{pve::PveGuestType, typed_load};
use crate::http_put;
use crate::pending_property_view::{
    pending_typed_load, PendingPropertyGrid, PendingPropertyList, PvePendingConfiguration,
};
use crate::{ApiLoadCallback, EditableProperty};

use proxmox_deb_version::Version;
use pve_api_types::QemuConfig;

use pwt_macros::builder;

// newest known pve-manager version we care for
const NEWEST_KNOWN_VERSION: &str = "9.1.2";

#[derive(Clone, PartialEq, Properties)]
#[builder]
pub struct QemuOptionsPanel {
    vmid: u32,
    node: AttrValue,

    #[prop_or_default]
    #[builder(IntoPropValue, into_prop_value)]
    /// The nodes pve-manager version, used to feature gate some entries
    pve_manager_version: Option<Version>,

    /// Use Proxmox Datacenter Manager API endpoints
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub remote: Option<AttrValue>,

    /// Layout for mobile devices.
    #[prop_or_default]
    #[builder]
    pub mobile: bool,

    /// Read-only view - hide toolbar and all buttons/menus to edit content.
    #[prop_or_default]
    #[builder]
    pub readonly: bool,

    /// Allow edits and reverts only on rows with these property names. A listed row's editor may
    /// change several related settings together. `None` leaves all normally editable rows enabled.
    /// `readonly` takes precedence.
    #[prop_or_default]
    #[builder(IntoPropValue, into_prop_value)]
    pub editable_properties: Option<Rc<Vec<AttrValue>>>,

    /// Load the configuration from this callback instead of the guest's API, for example one
    /// parsed from a stored copy of the guest's configuration file. Changes would still go to the
    /// API, so combine it with `readonly`.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub loader: Option<ApiLoadCallback<PvePendingConfiguration>>,
}

impl QemuOptionsPanel {
    pub fn new(node: impl Into<AttrValue>, vmid: u32) -> Self {
        yew::props!(Self {
            node: node.into(),
            vmid,
        })
    }
}

pub struct PveQemuOptionsPanel {
    properties: Rc<Vec<EditableProperty>>,
}

fn properties(
    node: &str,
    vmid: u32,
    pve_manager_version: Option<Version>,
    mobile: bool,
) -> Vec<EditableProperty> {
    let mut properties = vec![
        crate::form::pve::qemu_name_property(vmid, mobile),
        crate::form::pve::qemu_onboot_property(mobile),
        crate::form::pve::qemu_startup_property(mobile),
        crate::form::pve::qemu_ostype_property(mobile),
        crate::form::pve::qemu_boot_property(mobile),
        crate::form::pve::qemu_tablet_property(mobile),
        crate::form::pve::qemu_hotplug_property(mobile),
        crate::form::pve::qemu_acpi_property(mobile),
        crate::form::pve::qemu_kvm_property(mobile),
        crate::form::pve::qemu_freeze_property(mobile),
        crate::form::pve::qemu_localtime_property(mobile),
        crate::form::pve::qemu_startdate_property(mobile),
        crate::form::pve::qemu_smbios_property(mobile),
        crate::form::pve::qemu_agent_property(mobile),
        crate::form::pve::qemu_protection_property(mobile),
        crate::form::pve::qemu_spice_enhancement_property(mobile),
        crate::form::pve::qemu_vmstatestorage_property(node, mobile),
        crate::form::pve::qemu_amd_sev_property(mobile),
    ];

    let version = pve_manager_version.unwrap_or(Version::new(NEWEST_KNOWN_VERSION, None));

    if version >= Version::new("9.1", None) {
        properties.push(crate::form::pve::qemu_intel_tdx_property(mobile));
    }

    properties
}

impl Component for PveQemuOptionsPanel {
    type Message = ();
    type Properties = QemuOptionsPanel;

    fn create(ctx: &Context<Self>) -> Self {
        let props = ctx.props();
        let version = props.pve_manager_version.clone();
        Self {
            properties: Rc::new(properties(&props.node, props.vmid, version, props.mobile)),
        }
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let props = ctx.props();

        let (pending_loader, editor_loader) = match &props.loader {
            Some(loader) => (loader.clone(), None),
            None => {
                let config_url =
                    guest_config_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);
                let pending_url =
                    guest_pending_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);
                (
                    pending_typed_load::<QemuConfig>(pending_url),
                    Some(typed_load::<QemuConfig>(config_url)),
                )
            }
        };

        let on_submit = (!props.readonly).then(|| {
            let url =
                guest_config_submit_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);
            SubmitCallback::new(move |value: Value| {
                let url = url.clone();
                async move { http_put(url, Some(value)).await }
            })
        });

        if props.mobile {
            PendingPropertyList::new(Rc::clone(&self.properties))
                .class(pwt::css::FlexFit)
                .pending_loader(pending_loader)
                .editor_loader(editor_loader)
                .editable_properties(props.editable_properties.clone())
                .on_submit(on_submit)
                .into()
        } else {
            PendingPropertyGrid::new(Rc::clone(&self.properties))
                .class(pwt::css::FlexFit)
                .pending_loader(pending_loader)
                .editor_loader(editor_loader)
                .editable_properties(props.editable_properties.clone())
                .on_submit(on_submit)
                .into()
        }
    }
}

impl From<QemuOptionsPanel> for VNode {
    fn from(props: QemuOptionsPanel) -> Self {
        let comp = VComp::new::<PveQemuOptionsPanel>(Rc::new(props), None);
        VNode::from(comp)
    }
}
