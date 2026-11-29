use anyhow::Error;
use proxmox_schema::property_string::PropertyString;
use proxmox_schema::ser::PropertyStringSerializer;
use proxmox_schema::ApiType;
use pve_api_types::QemuConfigAgent;
use serde::Serialize;

use pwt::prelude::*;
use pwt::widget::form::{Checkbox, Combobox};
use pwt::widget::{Container, FieldPosition, InputPanel};
use serde_json::Value;

use crate::form::{delete_empty_values, property_string_from_parts, property_string_load_hook};
use crate::utils::render_boolean;
use crate::{EditableProperty, PropertyEditorState, RenderPropertyInputPanelFn};

fn renderer(_name: &str, value: &Value, _record: &Value) -> Html {
    if value.is_null() {
        return format!("{} ({})", tr!("Default"), tr!("Disabled")).into();
    }

    let qga: Result<PropertyString<QemuConfigAgent>, _> = serde_json::from_value(value.clone());

    match qga {
        Ok(qga) => {
            if !qga.enabled {
                return tr!("Disabled").into();
            }
            let mut parts = Vec::new();
            parts.push(tr!("Enabled"));

            if let Some(ty) = qga.ty {
                parts.push(ty.to_string());
            }
            if let Some(enabled) = qga.fstrim_cloned_disks {
                parts.push(format!("fstrim-cloned-disks: {}", render_boolean(enabled)));
            }
            if let Some(false) = qga.freeze_fs {
                parts.push(format!("freeze-fs: {}", render_boolean(false)));
            }
            if let Some(true) = qga.sync_time_on_resume {
                parts.push(format!("sync-time-on-resume: {}", render_boolean(true)));
            }
            parts.join(", ").into()
        }
        Err(err) => {
            log::error!("failed to parse qemu agent property: {err}");
            match value {
                Value::String(s) => s.into(),
                _ => value.into(),
            }
        }
    }
}

fn input_panel(mobile: bool) -> RenderPropertyInputPanelFn {
    RenderPropertyInputPanelFn::new(move |state: PropertyEditorState| {
        let form_ctx = state.form_ctx;
        let advanced = form_ctx.get_show_advanced();
        let enabled = form_ctx.read().get_field_checked("_enabled");
        let freeze_fs_enabled = form_ctx.read().get_field_checked("_freeze-fs");

        let warning = |msg: String| -> Container {
            Container::new().class("pwt-color-warning").with_child(msg)
        };

        let hint1_enabled = freeze_fs_enabled;
        let hint1 = warning(tr!("Freeze/thaw for guest filesystems disabled. This can lead to inconsistent disk backups.")).key("hint1");

        let hint2_enabled = !enabled;
        let hint2 =
            warning(tr!("Make sure the QEMU Guest Agent is installed in the VM")).key("hint2");

        InputPanel::new()
            .mobile(mobile)
            .show_advanced(advanced)
            .label_width("300px")
            .padding_x(2)
            .padding_bottom(1) // avoid scroll
            .class(pwt::css::FlexFit)
            .with_single_line_field(
                false,
                false,
                tr!("Use QEMU Guest Agent"),
                Checkbox::new().switch(mobile).name("_enabled"),
            )
            .with_single_line_field(
                false,
                false,
                tr!("Run guest-trim after a disk move or VM migration"),
                Checkbox::new()
                    .switch(mobile)
                    .name("_fstrim_cloned_disks")
                    .disabled(!enabled),
            )
            .with_single_line_field(
                false,
                false,
                tr!("Freeze/thaw guest filesystems on backup for consistency"),
                Checkbox::new()
                    .switch(mobile)
                    .name("_freeze-fs")
                    .default(true)
                    .disabled(!enabled),
            )
            .with_single_line_field(
                false,
                false,
                tr!("Synchronize guest clock after resume, snapshot, rollback or migration"),
                Checkbox::new()
                    .switch(mobile)
                    .name("_sync-time-on-resume")
                    .disabled(!enabled),
            )
            .with_advanced_field(
                tr!("Type"),
                Combobox::from_key_value_pairs([("virtio", "VirtIO"), ("isa", "ISA")])
                    .name("_type")
                    .placeholder(tr!("Default") + " (VirtIO)"),
            )
            .with_custom_child_and_options(FieldPosition::Left, false, hint1_enabled, hint1)
            .with_custom_child_and_options(FieldPosition::Left, false, hint2_enabled, hint2)
            .into()
    })
}

/// Form fields of boolean options and their default. The editor leaves out an option at its default,
/// which the API applies anyway, so the result also stays valid for qemu-server versions that do not
/// know the option yet.
const OPTION_DEFAULTS: &[(&str, bool)] = &[
    ("_fstrim_cloned_disks", false),
    ("_freeze-fs", true),
    ("_sync-time-on-resume", false),
];

/// Print the property string with booleans as `1` and `0` like the Proxmox VE web interface,
/// instead of the generic printer's `true` and `false`.
fn print_agent(agent: &QemuConfigAgent) -> Result<String, Error> {
    let mut value = serde_json::to_value(agent)?;
    if let Value::Object(map) = &mut value {
        for item in map.values_mut() {
            if let Value::Bool(enabled) = item {
                *item = u8::from(*enabled).into();
            }
        }
    }
    let printer = PropertyStringSerializer::new(String::new(), &QemuConfigAgent::API_SCHEMA);
    Ok(value.serialize(printer)?)
}

pub fn qemu_agent_property(mobile: bool) -> EditableProperty {
    let name = String::from("agent");
    EditableProperty::new(name.clone(), tr!("QEMU Guest Agent"))
        .advanced_checkbox(true)
        .required(true)
        .renderer(renderer)
        .render_input_panel(input_panel(mobile))
        .load_hook(property_string_load_hook::<QemuConfigAgent>(&name))
        .submit_hook({
            let name = name.clone();
            move |state: PropertyEditorState| {
                let mut data = state.get_submit_data();
                if let Some(map) = data.as_object_mut() {
                    for (field, default) in OPTION_DEFAULTS {
                        if map.get(*field) == Some(&Value::Bool(*default)) {
                            map.remove(*field);
                        }
                    }
                }
                let agent = property_string_from_parts::<QemuConfigAgent>(&mut data, &name, true)?;
                if let Some(agent) = agent {
                    if !agent.enabled
                        && agent.ty.is_none()
                        && agent.fstrim_cloned_disks.is_none()
                        && agent.freeze_fs.is_none()
                        && agent.sync_time_on_resume.is_none()
                        && agent.additional_properties.is_empty()
                    {
                        data[&name] = Value::Null;
                    } else {
                        data[&name] = print_agent(&agent)?.into();
                    }
                }
                Ok(delete_empty_values(&data, &[&name], false))
            }
        })
}

#[cfg(test)]
mod tests {
    use pve_api_types::QemuConfigAgent;
    use serde_json::json;

    use super::print_agent;

    fn print(value: serde_json::Value) -> String {
        let agent: QemuConfigAgent = serde_json::from_value(value).unwrap();
        print_agent(&agent).unwrap()
    }

    #[test]
    fn agent_booleans_print_as_numbers() {
        assert_eq!(print(json!({ "enabled": true })), "1");
        assert_eq!(
            print(json!({ "enabled": true, "fstrim_cloned_disks": true, "freeze-fs": false })),
            "1,freeze-fs=0,fstrim_cloned_disks=1"
        );
        assert_eq!(
            print(json!({ "enabled": false, "type": "isa" })),
            "0,type=isa"
        );
    }
}
