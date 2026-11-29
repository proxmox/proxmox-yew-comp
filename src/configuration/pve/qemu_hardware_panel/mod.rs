mod reassign_disk_dialog;
pub use reassign_disk_dialog::qemu_reassign_disk_dialog;

use serde_json::Value;

mod desktop;
mod mobile;

use std::rc::Rc;

use pve_api_types::QemuConfig;

use yew::html::{IntoEventCallback, IntoPropValue};
use yew::virtual_dom::{VComp, VNode};

use proxmox_deb_version::Version;
use pwt::prelude::*;
use pwt::props::SubmitCallback;
use pwt_macros::builder;

use crate::configuration::{guest_config_url, guest_move_disk_url, guest_resize_disk_url};
use crate::form::pve::PveGuestType;
use crate::form::typed_load;
use crate::pending_property_view::{PvePendingConfiguration, PvePendingPropertyView};
use crate::{http_post, http_put};
use crate::{ApiLoadCallback, PropertyEditDialog};

use super::{move_disk_dialog, resize_disk_dialog};

pub enum Msg {
    ResizeDisk(String),
    ReassignDisk(String),
    MoveDisk(String),
}

#[derive(Clone, PartialEq, Properties)]
#[builder]
pub struct QemuHardwarePanel {
    vmid: u32,
    node: AttrValue,

    #[prop_or_default]
    #[builder(IntoPropValue, into_prop_value)]
    /// The nodes pve-manager version, used to feature gate some entries.
    pve_manager_version: Option<Version>,

    /// Use Proxmox Datacenter Manager API endpoints
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub remote: Option<AttrValue>,

    /// This callback is called after starting a task on the backend.
    ///
    /// The UPID is passed as argument to the callback.
    #[builder_cb(IntoEventCallback, into_event_callback, String)]
    #[prop_or_default]
    on_start_command: Option<Callback<String>>,

    /// Layout for mobile devices.
    #[prop_or_default]
    #[builder]
    pub mobile: bool,

    /// Read-only view - hide toolbar and all buttons/menus to edit content.
    #[prop_or_default]
    #[builder]
    pub readonly: bool,

    /// Allow edits, removal, and reverts only on rows with these property names. A listed row's
    /// editor may change several related settings together. Adding devices and managing disks are
    /// only available without an allowlist. `readonly` takes precedence.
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

impl QemuHardwarePanel {
    pub fn new(node: impl Into<AttrValue>, vmid: u32) -> Self {
        yew::props!(Self {
            node: node.into(),
            vmid,
        })
    }

    fn can_edit_property(&self, name: Option<&str>) -> bool {
        !self.readonly
            && crate::pending_property_view::property_is_editable(
                self.editable_properties.as_deref().map(Vec::as_slice),
                name,
            )
    }

    fn can_manage_disks(&self) -> bool {
        !self.readonly && self.editable_properties.is_none()
    }

    pub(crate) fn resize_disk_dialog(&self, name: &str) -> PropertyEditDialog {
        let editor_url = guest_config_url(self.vmid, &self.node, &self.remote, PveGuestType::Qemu);
        let resize_disk_url =
            guest_resize_disk_url(self.vmid, &self.node, &self.remote, PveGuestType::Qemu);
        resize_disk_dialog(
            name,
            Some(self.node.clone()),
            self.remote.clone(),
            self.mobile,
        )
        .loader(typed_load::<QemuConfig>(editor_url))
        .on_submit(create_on_submit(
            resize_disk_url,
            self.on_start_command.clone(),
            false,
            0,
        ))
    }

    pub(crate) fn reassign_disk_dialog(&self, name: &str) -> PropertyEditDialog {
        let editor_url = guest_config_url(self.vmid, &self.node, &self.remote, PveGuestType::Qemu);
        let move_disk_url =
            guest_move_disk_url(self.vmid, &self.node, &self.remote, PveGuestType::Qemu);
        qemu_reassign_disk_dialog(
            name,
            Some(self.node.clone()),
            self.vmid,
            self.remote.clone(),
            self.mobile,
        )
        .loader(typed_load::<QemuConfig>(editor_url))
        .on_submit(create_on_submit(
            move_disk_url,
            self.on_start_command.clone(),
            true,
            0,
        ))
    }

    pub(crate) fn move_disk_dialog(&self, name: &str) -> PropertyEditDialog {
        let editor_url = guest_config_url(self.vmid, &self.node, &self.remote, PveGuestType::Qemu);
        let move_disk_url =
            guest_move_disk_url(self.vmid, &self.node, &self.remote, PveGuestType::Qemu);
        move_disk_dialog(
            name,
            Some(self.node.clone()),
            self.remote.clone(),
            PveGuestType::Qemu,
            self.mobile,
        )
        .loader(typed_load::<QemuConfig>(editor_url))
        .on_submit(create_on_submit(
            move_disk_url,
            self.on_start_command.clone(),
            true,
            0,
        ))
    }
}

#[derive(Copy, Clone, PartialEq)]
enum EditAction {
    None,
    Edit,
    Add,
}

fn create_on_submit(
    submit_url: String,
    on_start_command: Option<Callback<String>>,
    post: bool,              // PUT or POST
    background_delay: usize, // add background_delay parameter
) -> SubmitCallback<Value> {
    SubmitCallback::new(move |mut data: Value| {
        let submit_url = submit_url.clone();
        let on_start_command = on_start_command.clone();
        if background_delay > 0 {
            data["background_delay"] = background_delay.into();
        }
        async move {
            let result: Option<String> = if post {
                http_post(&submit_url, Some(data)).await?
            } else {
                http_put(&submit_url, Some(data)).await?
            };
            if let Some(upid) = result {
                if let Some(on_start_command) = &on_start_command {
                    on_start_command.emit(upid.clone());
                }
            }
            Ok(())
        }
    })
}

impl From<QemuHardwarePanel> for VNode {
    fn from(props: QemuHardwarePanel) -> Self {
        let comp = if props.mobile {
            VComp::new::<PvePendingPropertyView<mobile::PveQemuHardwarePanel>>(Rc::new(props), None)
        } else {
            VComp::new::<PvePendingPropertyView<desktop::PveQemuHardwarePanel>>(
                Rc::new(props),
                None,
            )
        };
        VNode::from(comp)
    }
}
