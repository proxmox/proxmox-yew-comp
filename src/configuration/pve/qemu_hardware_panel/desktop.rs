use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use proxmox_schema::property_string::PropertyString;
use serde_json::Value;

use yew::prelude::*;
use yew::virtual_dom::Key;

use pwt::prelude::*;
use pwt::props::{ExtractPrimaryKey, SubmitCallback};
use pwt::state::{Selection, Store};
use pwt::widget::data_table::{
    DataTable, DataTableColumn, DataTableHeader, DataTableKeyboardEvent, DataTableMouseEvent,
};
use pwt::widget::menu::{Menu, MenuButton, MenuItem};
use pwt::widget::{Button, Column, Container, Fa, Row, Toolbar};

use pve_api_types::{
    PveQmIde, PveQmIdeMedia, QemuConfig, QemuConfigIdeArray, QemuConfigNetArray, QemuConfigSata,
    QemuConfigSataArray, QemuConfigScsi, QemuConfigScsiArray, QemuConfigUnusedArray,
    QemuConfigVirtioArray,
};

use crate::configuration::pve::guest::{
    confirm_delete_volume, confirm_detach_entry, confirm_remove_entry,
};
use crate::configuration::{guest_config_submit_url, guest_config_url, guest_pending_url};
use crate::form::pve::{
    qemu_bios_property, qemu_cdrom_property, qemu_disk_property, qemu_display_property,
    qemu_efidisk_property, qemu_machine_property, qemu_memory_property, qemu_network_property,
    qemu_scsihw_property, qemu_sockets_cores_property, qemu_tpmstate_property,
    qemu_vmstate_property, PveGuestType,
};
use crate::form::typed_load;
use crate::pending_property_view::{
    pending_typed_load, render_pending_property_value, PendingPropertyView,
    PendingPropertyViewScopeExt, PendingPropertyViewState, PvePendingConfiguration,
    PvePendingPropertyView,
};
use crate::EditableProperty;

use super::{EditAction, Msg, QemuHardwarePanel};

#[derive(Copy, Clone, PartialEq)]
enum EntryType {
    Other,
    Disk,
    Unused,
}

#[derive(Clone, PartialEq)]
struct HardwareEntry {
    pub key: Key,
    pub property: EditableProperty,
    pub icon: Fa,
    pub header: Html,
    pub content: Html,
    pub has_changes: bool,
    pub entry_type: EntryType,
    pub edit_action: EditAction,
}

impl ExtractPrimaryKey for HardwareEntry {
    fn extract_key(&self) -> Key {
        self.key.clone()
    }
}

pub struct PveQemuHardwarePanel {
    view_state: PendingPropertyViewState,

    store: Store<HardwareEntry>,
    columns: Rc<Vec<DataTableHeader<HardwareEntry>>>,
    selection: Selection,
    async_submit: SubmitCallback<Value>,
}

impl Deref for PveQemuHardwarePanel {
    type Target = PendingPropertyViewState;

    fn deref(&self) -> &Self::Target {
        &self.view_state
    }
}

impl DerefMut for PveQemuHardwarePanel {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.view_state
    }
}

impl PveQemuHardwarePanel {
    fn lookup_property_value(&self, name: &str) -> Option<Value> {
        let PvePendingConfiguration {
            current: _,
            pending,
            keys: _,
        } = match &self.data {
            Some(data) => data,
            _ => &PvePendingConfiguration::new(),
        };
        pending.get(name).cloned()
    }

    fn toolbar(&self, ctx: &Context<PvePendingPropertyView<Self>>) -> Html {
        let props = ctx.props();
        let link = ctx.link();

        let selected_key = self.selection.selected_key();
        let selected_record = selected_key
            .as_ref()
            .and_then(|key| self.store.read().lookup_record(key).cloned());
        let has_changes = selected_record
            .as_ref()
            .map(|record| record.has_changes)
            .unwrap_or(false);

        let property = selected_record.as_ref().map(|r| r.property.clone());

        let selected_readonly = !props.can_edit_property(selected_key.as_deref());
        let disable_revert = selected_readonly || !(has_changes && selected_key.is_some());

        let can_manage_disks = props.can_manage_disks();
        let disable_edit = selected_readonly
            || selected_record.as_ref().is_none_or(|record| {
                record.property.render_input_panel.is_none()
                    || (record.edit_action == EditAction::Add && !can_manage_disks)
            });
        let (disable_remove, remove_label) = {
            match &selected_record {
                Some(record) => {
                    let is_disk = record.entry_type != EntryType::Other
                        || matches!(&*record.key, "efidisk0" | "tpmstate0");
                    let disable = record.property.required || (is_disk && !can_manage_disks);
                    let label = match record.entry_type {
                        EntryType::Disk => tr!("Detach"),
                        _ => tr!("Remove"),
                    };
                    (disable, label)
                }
                None::<_> => (true, tr!("Remove")),
            }
        };

        let entry_type = match &selected_record {
            Some(record) => record.entry_type,
            _ => EntryType::Other,
        };

        let disable_disk_actions = match entry_type {
            EntryType::Other => true,
            EntryType::Disk => false,
            EntryType::Unused => false,
        };

        let on_done = {
            let link = ctx.link().clone();
            move |_| link.send_show_dialog(None)
        };

        let toolbar = Toolbar::new()
            .class("pwt-overflow-hidden")
            .class("pwt-border-bottom")
            .with_optional_child(can_manage_disks.then(|| self.add_hardware_menu(ctx)))
            .with_child(
                Button::new(remove_label.clone())
                    .disabled(selected_readonly || disable_remove)
                    .on_activate({
                        let dialog: Option<Html> = selected_key.clone().map(move |name| {
                            let on_confirm = {
                                let link = ctx.link().clone();
                                let name = name.to_string();
                                Callback::from(move |_| link.send_delete(&name, None))
                            };
                            match entry_type {
                                EntryType::Unused => {
                                    let volume = match self.lookup_property_value(&name) {
                                        Some(Value::String(volume)) => volume.clone(),
                                        _ => name.to_string(),
                                    };
                                    let on_confirm = on_confirm.clone();
                                    confirm_delete_volume(&name, &volume, false)
                                        .on_close(on_done)
                                        .on_confirm(move |_| on_confirm.emit(()))
                                        .on_confirm({
                                            let link = ctx.link().clone();
                                            let name = name.to_string();
                                            move |_| link.send_delete(&name, None)
                                        })
                                        .into()
                                }
                                EntryType::Disk => confirm_detach_entry(&name, false)
                                    .on_close(on_done)
                                    .on_confirm(on_confirm)
                                    .into(),
                                EntryType::Other => confirm_remove_entry(&name, false)
                                    .on_close(on_done)
                                    .on_confirm(on_confirm)
                                    .into(),
                            }
                        });
                        let link = ctx.link().clone();
                        move |_| link.send_show_dialog(dialog.clone())
                    }),
            )
            .with_child(Button::new(tr!("Edit")).disabled(disable_edit).onclick({
                let link = link.clone();
                let property = property.clone();
                move |_| {
                    if let Some(property) = &property {
                        link.send_edit_property(property.clone(), None);
                    }
                }
            }))
            .with_child(
                self.disk_actions_menu(ctx, selected_key.clone(), entry_type)
                    .disabled(!can_manage_disks || selected_readonly || disable_disk_actions),
            )
            .with_child(
                Button::new(tr!("Revert"))
                    .disabled(disable_revert)
                    .onclick({
                        let link = link.clone();
                        let property = property.clone();
                        move |_| {
                            if let Some(property) = &property {
                                link.send_revert_property(property.clone());
                            }
                        }
                    }),
            );

        toolbar.into()
    }

    fn disk_actions_menu(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        name: Option<Key>,
        entry_type: EntryType,
    ) -> MenuButton {
        let mut menu = Menu::new();

        let mut enable_move = false;
        let mut enable_reassign = false;
        let mut enable_resize = false;

        match entry_type {
            EntryType::Disk => {
                enable_move = true;
                enable_reassign = true;
                enable_resize = true;
            }
            EntryType::Unused => {
                enable_move = true;
                enable_reassign = true;
            }
            EntryType::Other => { /* do nothing  */ }
        }

        if let Some(name) = name {
            menu.add_item({
                let name = name.to_string();
                MenuItem::new(tr!("Move Storage"))
                    .disabled(!enable_move)
                    .icon_class("fa fa-database")
                    .on_select(
                        ctx.link()
                            .custom_callback(move |_| Msg::MoveDisk(name.clone())),
                    )
            });
            menu.add_item({
                let name = name.to_string();
                MenuItem::new(tr!("Reassign Owner"))
                    .disabled(!enable_reassign)
                    .icon_class("fa fa-desktop")
                    .on_select(
                        ctx.link()
                            .custom_callback(move |_| Msg::ReassignDisk(name.clone())),
                    )
            });
            menu.add_item({
                let name = name.to_string();
                MenuItem::new(tr!("Resize"))
                    .disabled(!enable_resize)
                    .icon_class("fa fa-plus")
                    .on_select(
                        ctx.link()
                            .custom_callback(move |_| Msg::ResizeDisk(name.clone())),
                    )
            });
        }

        MenuButton::new(tr!("Disk Action"))
            .show_arrow(true)
            .menu(menu)
    }

    fn add_hardware_menu(&self, ctx: &PveQemuHardwarePanelContext) -> Html {
        let props = ctx.props();

        let PvePendingConfiguration {
            current: _,
            pending,
            keys: _,
        } = match &self.data {
            Some(data) => data,
            _ => &PvePendingConfiguration::new(),
        };

        let has_efidisk = pending.get("efidisk0").is_some();
        let has_tpmstate = pending.get("tpmstate0").is_some();

        let menu = Menu::new()
            .with_item({
                MenuItem::new(tr!("Hard Disk"))
                    .icon_class("fa fa-hdd-o")
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_disk_property(
                            None,
                            Some(props.node.clone()),
                            props.remote.clone(),
                            false,
                        );
                        let async_submit = self.async_submit.clone();
                        move |_| {
                            link.send_add_property(property.clone(), Some(async_submit.clone()))
                        }
                    })
            })
            .with_item({
                MenuItem::new(tr!("CD/DVD drive"))
                    .icon_class("fa fa-cdrom")
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_cdrom_property(
                            None,
                            Some(props.node.clone()),
                            props.remote.clone(),
                            false,
                        );
                        move |_| link.send_add_property(property.clone(), None)
                    })
            })
            .with_item({
                MenuItem::new(tr!("Network card"))
                    .icon_class("fa fa-exchange")
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_network_property(None, Some(props.node.clone()), false);
                        move |_| link.send_add_property(property.clone(), None)
                    })
            })
            .with_item({
                MenuItem::new(tr!("EFI Disk"))
                    .icon_class("fa fa-hdd-o")
                    .disabled(has_efidisk)
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_efidisk_property(
                            None,
                            Some(props.node.clone()),
                            props.remote.clone(),
                            false,
                        );
                        move |_| link.send_add_property(property.clone(), None)
                    })
            })
            .with_item({
                MenuItem::new(tr!("TPM State"))
                    .icon_class("fa fa-hdd-o")
                    .disabled(has_tpmstate)
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_tpmstate_property(
                            None,
                            Some(props.node.clone()),
                            props.remote.clone(),
                            false,
                        );
                        move |_| link.send_add_property(property.clone(), None)
                    })
            });

        MenuButton::new(tr!("Add"))
            .show_arrow(true)
            .menu(menu)
            .into()
    }
}

type PveQemuHardwarePanelContext = Context<PvePendingPropertyView<PveQemuHardwarePanel>>;

impl PendingPropertyView for PveQemuHardwarePanel {
    type Message = Msg;
    type Properties = QemuHardwarePanel;
    const MOBILE: bool = false;

    fn create(ctx: &PveQemuHardwarePanelContext) -> Self {
        let props = ctx.props();
        let selection = Selection::new().on_select({
            let link = ctx.link().clone();
            move |_| link.send_redraw()
        });

        let submit_url =
            guest_config_submit_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);

        Self {
            view_state: PendingPropertyViewState::default(),
            store: Store::new(),
            columns: columns(props.clone()),
            selection,
            async_submit: super::create_on_submit(
                submit_url,
                props.on_start_command.clone(),
                true,
                5,
            ),
        }
    }

    fn update_data(&mut self, ctx: &Context<PvePendingPropertyView<Self>>)
    where
        Self: 'static + Sized,
    {
        let props = ctx.props();
        let mut list: Vec<HardwareEntry> = Vec::new();

        let username = crate::http_get_auth()
            .map(|info| info.userid.clone())
            .unwrap_or_default();
        let user_is_root = props.remote.is_none() && username == "root@pam";

        let PvePendingConfiguration {
            current,
            pending,
            keys,
        } = match &self.data {
            Some(data) => data,
            _ => &PvePendingConfiguration::new(),
        };

        let create_entry = |name: &str, property: EditableProperty, icon, edit_action| {
            let header = property.title.clone().into();
            let (value, new_value) = render_pending_property_value(current, pending, &property);

            let mut content = Column::new().with_child(Container::new().with_child(value.clone()));

            let mut has_changes = false;

            if let Some(new_value) = new_value {
                has_changes = true;
                content.add_child(
                    Container::new()
                        .class("pwt-color-warning")
                        .with_child(new_value),
                );
            }

            HardwareEntry {
                key: name.into(),
                header,
                content: content.into(),
                icon,
                has_changes,
                entry_type: EntryType::Other,
                property,
                edit_action,
            }
        };

        let push_property = |list: &mut Vec<_>, property: EditableProperty, icon, edit_action| {
            let name = match property.get_name() {
                Some(name) => name.to_string(),
                None::<_> => return,
            };

            if property.required || keys.contains(&name) {
                list.push(create_entry(&name, property, icon, edit_action));
            }
        };

        let push_disk_property = |list: &mut Vec<_>, name: &str, media| {
            let (property, icon, entry_type) = if media == PveQmIdeMedia::Cdrom {
                (
                    qemu_cdrom_property(
                        Some(name.to_string()),
                        Some(props.node.clone()),
                        props.remote.clone(),
                        false,
                    ),
                    Fa::new("cdrom"),
                    EntryType::Other,
                )
            } else {
                (
                    qemu_disk_property(
                        Some(name.to_string()),
                        Some(props.node.clone()),
                        props.remote.clone(),
                        false,
                    ),
                    Fa::new("hdd-o"),
                    EntryType::Disk,
                )
            };
            let mut entry = create_entry(name, property, icon, EditAction::Edit);
            entry.entry_type = entry_type;
            list.push(entry);
        };

        let push_network_property = |list: &mut Vec<_>, name: &str| {
            let icon = Fa::new("exchange");
            // fixme: add remote
            let property =
                qemu_network_property(Some(name.to_string()), Some(props.node.clone()), false);
            let entry = create_entry(name, property, icon, EditAction::Edit);
            list.push(entry);
        };

        let push_unused_disk_property = |list: &mut Vec<_>, name: &str| {
            let icon = Fa::new("hdd-o");
            let property = qemu_disk_property(
                Some(name.to_string()),
                Some(props.node.clone()),
                props.remote.clone(),
                false,
            );
            let mut entry = create_entry(name, property, icon, EditAction::Add);
            entry.entry_type = EntryType::Unused;
            list.push(entry);
        };

        push_property(
            &mut list,
            qemu_memory_property(false),
            Fa::new("memory"),
            EditAction::Edit,
        );
        push_property(
            &mut list,
            qemu_sockets_cores_property(
                props.node.clone(),
                props.remote.clone(),
                user_is_root,
                false,
            ),
            Fa::new("cpu"),
            EditAction::Edit,
        );
        push_property(
            &mut list,
            qemu_bios_property(false),
            Fa::new("microchip"),
            EditAction::Edit,
        );
        push_property(
            &mut list,
            qemu_display_property(false),
            Fa::new("desktop"),
            EditAction::Edit,
        );
        push_property(
            &mut list,
            qemu_machine_property(false),
            Fa::new("cogs"),
            EditAction::Edit,
        );
        push_property(
            &mut list,
            qemu_scsihw_property(false),
            Fa::new("database"),
            EditAction::Edit,
        );

        // fixme: this should be removable - add menu with delete
        push_property(
            &mut list,
            qemu_vmstate_property(),
            Fa::new("download"),
            EditAction::Edit,
        );

        for n in 0..QemuConfigIdeArray::MAX {
            let name = format!("ide{n}");
            if !keys.contains(&name) {
                continue;
            }
            let media = match serde_json::from_value::<Option<PropertyString<PveQmIde>>>(
                pending[&name].clone(),
            ) {
                Ok(Some(ide)) => ide.media.unwrap_or(PveQmIdeMedia::Disk),
                Ok(None::<_>) => PveQmIdeMedia::Disk,
                Err(err) => {
                    log::error!("unable to parse drive '{name}' media: {err}");
                    continue;
                }
            };
            push_disk_property(&mut list, &name, media);
        }

        for n in 0..QemuConfigSataArray::MAX {
            let name = format!("sata{n}");
            if !keys.contains(&name) {
                continue;
            }
            let media = match serde_json::from_value::<Option<PropertyString<QemuConfigSata>>>(
                pending[&name].clone(),
            ) {
                Ok(Some(ide)) => ide.media.unwrap_or(PveQmIdeMedia::Disk),
                Ok(None::<_>) => PveQmIdeMedia::Disk,
                Err(err) => {
                    log::error!("unable to parse drive '{name}' media: {err}");
                    continue;
                }
            };
            push_disk_property(&mut list, &name, media);
        }

        for n in 0..QemuConfigScsiArray::MAX {
            let name = format!("scsi{n}");
            if !keys.contains(&name) {
                continue;
            }
            let media = match serde_json::from_value::<Option<PropertyString<QemuConfigScsi>>>(
                pending[&name].clone(),
            ) {
                Ok(Some(scsi)) => scsi.media.unwrap_or(PveQmIdeMedia::Disk),
                Ok(None::<_>) => PveQmIdeMedia::Disk,
                Err(err) => {
                    log::error!("unable to parse drive '{name}' media: {err}");
                    continue;
                }
            };
            push_disk_property(&mut list, &name, media);
        }

        for n in 0..QemuConfigVirtioArray::MAX {
            let name = format!("virtio{n}");
            if !keys.contains(&name) {
                continue;
            }
            push_disk_property(&mut list, &name, PveQmIdeMedia::Disk);
        }

        for n in 0..QemuConfigNetArray::MAX {
            let name = format!("net{n}");
            if !keys.contains(&name) {
                continue;
            }
            push_network_property(&mut list, &name);
        }

        for n in 0..QemuConfigUnusedArray::MAX {
            let name = format!("unused{n}");
            if !keys.contains(&name) {
                continue;
            }
            push_unused_disk_property(&mut list, &name);
        }

        let property = qemu_efidisk_property(
            Some("efidisk0".into()),
            Some(props.node.clone()),
            props.remote.clone(),
            true,
        );
        push_property(&mut list, property, Fa::new("hdd-o"), EditAction::None);

        let property = qemu_tpmstate_property(
            Some("tpmstate0".into()),
            Some(props.node.clone()),
            props.remote.clone(),
            true,
        );
        push_property(&mut list, property, Fa::new("hdd-o"), EditAction::None);

        self.store.set_data(list);
    }

    fn changed(&mut self, ctx: &PveQemuHardwarePanelContext, old_props: &Self::Properties) -> bool {
        let props = ctx.props();

        if props.editable_properties != old_props.editable_properties
            || props.readonly != old_props.readonly
        {
            self.columns = columns(props.clone());
            self.dialog = None;
        }

        if props.node != old_props.node
            || props.vmid != old_props.vmid
            || props.remote != old_props.remote
        {
            ctx.link().send_reload();
        }
        true
    }

    fn update(&mut self, ctx: &PveQemuHardwarePanelContext, msg: Self::Message) -> bool {
        let props = ctx.props();
        if !props.can_manage_disks() {
            return false;
        }

        let on_done = {
            let link = ctx.link().clone();
            move |_| link.send_show_dialog(None)
        };

        match msg {
            Msg::ResizeDisk(name) => {
                let dialog = props.resize_disk_dialog(&name).on_done(on_done.clone());
                self.dialog = Some(dialog.into());
            }
            Msg::ReassignDisk(name) => {
                let dialog = props.reassign_disk_dialog(&name).on_done(on_done.clone());
                self.dialog = Some(dialog.into());
            }
            Msg::MoveDisk(name) => {
                let dialog = props.move_disk_dialog(&name).on_done(on_done.clone());
                self.dialog = Some(dialog.into());
            }
        }
        true
    }

    fn view(&self, ctx: &PveQemuHardwarePanelContext) -> Html {
        let props = ctx.props();

        let mut table = DataTable::new(self.columns.clone(), self.store.clone())
            .class(pwt::css::FlexFit)
            .show_header(false)
            .virtual_scroll(false)
            .selection(self.selection.clone());

        if !props.readonly {
            table = table
                .on_row_dblclick({
                    let link = ctx.link().clone();
                    let store = self.store.clone();
                    let props = props.clone();
                    move |event: &mut DataTableMouseEvent| {
                        if !props.can_edit_property(Some(&event.record_key)) {
                            return;
                        }
                        let record = store.read().lookup_record(&event.record_key).cloned();
                        if let Some(record) = record {
                            match record.edit_action {
                                EditAction::None => {}
                                EditAction::Add if props.can_manage_disks() => {
                                    link.send_add_property(record.property, None)
                                }
                                EditAction::Add => {}
                                EditAction::Edit => link.send_edit_property(record.property, None),
                            }
                        }
                    }
                })
                .on_row_keydown({
                    let link = ctx.link().clone();
                    let store = self.store.clone();
                    let props = props.clone();
                    move |event: &mut DataTableKeyboardEvent| {
                        if !props.can_edit_property(Some(&event.record_key)) {
                            return;
                        }
                        if event.key() == " " {
                            let record = store.read().lookup_record(&event.record_key).cloned();
                            if let Some(record) = record {
                                match record.edit_action {
                                    EditAction::None => {}
                                    EditAction::Add if props.can_manage_disks() => {
                                        link.send_add_property(record.property, None)
                                    }
                                    EditAction::Add => {}
                                    EditAction::Edit => {
                                        link.send_edit_property(record.property, None)
                                    }
                                }
                            }
                        }
                    }
                });
        }

        let table = table.into();
        let loading = self.loading();
        let toolbar = (!props.readonly).then(|| self.toolbar(ctx));
        let class = classes!(pwt::css::FlexFit);
        let dialog = self.dialog.clone();
        let error = self.error.clone();

        crate::property_view::render_loadable_panel(class, table, toolbar, dialog, loading, error)
    }

    fn editor_loader(props: &Self::Properties) -> Option<crate::ApiLoadCallback<Value>> {
        if props.loader.is_some() {
            return None;
        }
        let url = guest_config_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);
        Some(typed_load::<QemuConfig>(url))
    }

    fn pending_loader(
        props: &Self::Properties,
    ) -> Option<crate::ApiLoadCallback<PvePendingConfiguration>> {
        if let Some(loader) = &props.loader {
            return Some(loader.clone());
        }
        let url = guest_pending_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);
        Some(pending_typed_load::<QemuConfig>(url))
    }

    fn on_submit(props: &Self::Properties) -> Option<SubmitCallback<Value>> {
        let url =
            guest_config_submit_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);
        Some(super::create_on_submit(
            url,
            props.on_start_command.clone(),
            false,
            0,
        ))
    }
}

fn columns(props: QemuHardwarePanel) -> Rc<Vec<DataTableHeader<HardwareEntry>>> {
    Rc::new(vec![
        DataTableColumn::new(tr!("Key"))
            .width("15em")
            .show_menu(false)
            .render(|record: &HardwareEntry| {
                Row::new()
                    .gap(2)
                    .class(pwt::css::AlignItems::Center)
                    .with_child(record.icon.clone().class("fa-fw"))
                    .with_child(record.header.clone())
                    .into()
            })
            .into(),
        DataTableColumn::new(tr!("Value"))
            .show_menu(false)
            .render(move |record: &HardwareEntry| {
                if props.can_edit_property(Some(&record.key)) {
                    return record.content.clone();
                }
                // without an editor to open, a long value must be readable in place
                Container::new()
                    .style("white-space", "normal")
                    .style("overflow-wrap", "anywhere")
                    .style("line-height", "normal")
                    .with_child(record.content.clone())
                    .into()
            })
            .into(),
    ])
}
