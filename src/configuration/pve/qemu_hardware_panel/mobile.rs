use std::ops::{Deref, DerefMut};

use proxmox_schema::property_string::PropertyString;
use serde_json::Value;

use yew::prelude::*;

use pwt::prelude::*;
use pwt::widget::menu::{Menu, MenuButton, MenuItem};
use pwt::widget::{Container, Fa, List, ListTile};

use pwt::props::{IntoOptionalInlineHtml, SubmitCallback};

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
    qemu_bios_property, qemu_cdrom_property, qemu_cpu_flags_property, qemu_disk_property,
    qemu_display_property, qemu_efidisk_property, qemu_kernel_scheduler_property,
    qemu_machine_property, qemu_memory_property, qemu_network_mtu_property, qemu_network_property,
    qemu_scsihw_property, qemu_sockets_cores_property, qemu_tpmstate_property,
    qemu_vmstate_property, PveGuestType,
};
use crate::form::typed_load;
use crate::pending_property_view::{
    pending_typed_load, PendingPropertyList, PendingPropertyView, PendingPropertyViewScopeExt,
    PendingPropertyViewState, PvePendingConfiguration, PvePendingPropertyView,
};
use crate::EditableProperty;
use crate::SafeConfirmDialog;

use super::{EditAction, Msg, QemuHardwarePanel};
use crate::layout::card::standard_card;

pub struct PveQemuHardwarePanel {
    view_state: PendingPropertyViewState,

    async_submit: SubmitCallback<Value>,

    memory_property: EditableProperty,
    bios_property: EditableProperty,
    sockets_cores_property: EditableProperty,
    cpu_flags_property: EditableProperty,
    kernel_scheduler_property: EditableProperty,
    display_property: EditableProperty,
    machine_property: EditableProperty,
    scsihw_property: EditableProperty,
    vmstate_property: EditableProperty,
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
    fn property_tile(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        current: &Value,
        pending: &Value,
        property: EditableProperty,
        icon: Fa,
        trailing: impl IntoOptionalInlineHtml,
        edit_action: EditAction,
    ) -> ListTile {
        let props = ctx.props();

        let editable = props.can_edit_property(property.get_name().map(|name| name.as_str()));
        let on_revert = editable.then(|| {
            Callback::from({
                let link = ctx.link().clone();
                let property = property.clone();
                move |_: Event| link.send_revert_property(property.clone())
            })
        });

        let mut list_tile = PendingPropertyList::render_icon_list_tile(
            current, pending, &property, icon, trailing, on_revert,
        );

        if editable && (edit_action != EditAction::Add || props.can_manage_disks()) {
            match edit_action {
                EditAction::None => { /* do nothing  */ }
                EditAction::Add | EditAction::Edit => {
                    list_tile.set_interactive(true);
                    list_tile.set_on_activate({
                        let link = ctx.link().clone();
                        let property = property.clone();
                        move |_| {
                            if edit_action == EditAction::Edit {
                                link.send_edit_property(property.clone(), None);
                            } else {
                                link.send_add_property(property.clone(), None);
                            }
                        }
                    });
                }
            }
        }

        list_tile
    }

    fn property_tile_with_menu(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        current: &Value,
        pending: &Value,
        property: EditableProperty,
        icon: Fa,
        menu: impl Into<Option<Menu>>,
        edit_action: EditAction,
    ) -> ListTile {
        let props = ctx.props();

        let menu_button: Option<Html> = menu
            .into()
            .filter(|_| props.can_edit_property(property.get_name().map(|name| name.as_str())))
            .map(|menu| {
                MenuButton::new("")
                    .class(pwt::css::ColorScheme::Neutral)
                    .class("circle")
                    .icon_class("fa fa-ellipsis-v fa-lg")
                    .menu(menu)
                    .into()
            });
        self.property_tile(
            ctx,
            current,
            pending,
            property,
            icon,
            menu_button,
            edit_action,
        )
    }

    fn processor_list_tile(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        record: &Value,
        pending: &Value,
    ) -> ListTile {
        let menu = Menu::new()
            .with_item(
                MenuItem::new(&self.sockets_cores_property.title).on_select({
                    let link = ctx.link().clone();
                    let property = self.sockets_cores_property.clone();
                    move |_| link.send_edit_property(property.clone(), None)
                }),
            )
            .with_item(
                MenuItem::new(&self.kernel_scheduler_property.title).on_select({
                    let link = ctx.link().clone();
                    let property = self.kernel_scheduler_property.clone();
                    move |_| link.send_edit_property(property.clone(), None)
                }),
            )
            .with_item(MenuItem::new(&self.cpu_flags_property.title).on_select({
                let link = ctx.link().clone();
                let property = self.cpu_flags_property.clone();
                move |_| link.send_edit_property(property.clone(), None)
            }));

        self.property_tile_with_menu(
            ctx,
            record,
            pending,
            self.sockets_cores_property.clone(),
            Fa::new("cpu"),
            menu,
            EditAction::Edit,
        )
    }

    fn network_list_tile(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        name: &str,
        record: &Value,
        pending: &Value,
    ) -> ListTile {
        let props = ctx.props();
        let network_property =
            qemu_network_property(Some(name.to_string()), Some(props.node.clone()), true);
        let mtu_property =
            qemu_network_mtu_property(Some(name.to_string()), Some(props.node.clone()), true);

        let menu = Menu::new()
            .with_item(MenuItem::new(&network_property.title).on_select({
                let link = ctx.link().clone();
                let property = network_property.clone();
                move |_| link.send_edit_property(property.clone(), None)
            }))
            .with_item(MenuItem::new(&mtu_property.title).on_select({
                let link = ctx.link().clone();
                let property = mtu_property.clone();
                move |_| link.send_edit_property(property.clone(), None)
            }))
            .with_item({
                let dialog: Html = SafeConfirmDialog::new(name.to_string())
                    .mobile(true)
                    .on_done({
                        let link = ctx.link().clone();
                        move |_| link.send_show_dialog(None)
                    })
                    .on_confirm({
                        let link = ctx.link().clone();
                        let name = name.to_string();
                        move |_| link.send_delete(&name, None)
                    })
                    .into();
                MenuItem::new(tr!("Delete device")).on_select({
                    let link = ctx.link().clone();
                    move |_| link.send_show_dialog(Some(dialog.clone()))
                })
            });

        self.property_tile_with_menu(
            ctx,
            record,
            pending,
            network_property,
            Fa::new("exchange"),
            menu,
            EditAction::Edit,
        )
    }

    fn disk_menu(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        name: &str,
        with_reassign: bool,
        with_resize: bool,
    ) -> Menu {
        let mut menu = Menu::new();
        menu.add_item({
            let name = name.to_string();
            MenuItem::new(tr!("Move Storage"))
                .icon_class("fa fa-database")
                .on_select(
                    ctx.link()
                        .custom_callback(move |_| Msg::MoveDisk(name.clone())),
                )
        });
        if with_reassign {
            menu.add_item({
                let name = name.to_string();
                MenuItem::new(tr!("Reassign Owner"))
                    .icon_class("fa fa-desktop")
                    .on_select(
                        ctx.link()
                            .custom_callback(move |_| Msg::ReassignDisk(name.clone())),
                    )
            });
        }
        if with_resize {
            menu.add_item({
                let name = name.to_string();
                MenuItem::new(tr!("Resize"))
                    .icon_class("fa fa-plus")
                    .on_select(
                        ctx.link()
                            .custom_callback(move |_| Msg::ResizeDisk(name.clone())),
                    )
            });
        }
        menu
    }

    fn disk_list_tile(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        name: &str,
        media: PveQmIdeMedia,
        record: &Value,
        pending: &Value,
    ) -> ListTile {
        let props = ctx.props();

        let (property, icon) = if media == PveQmIdeMedia::Cdrom {
            (
                qemu_cdrom_property(
                    Some(name.to_string()),
                    Some(props.node.clone()),
                    props.remote.clone(),
                    true,
                ),
                Fa::new("cdrom"),
            )
        } else {
            (
                qemu_disk_property(
                    Some(name.to_string()),
                    Some(props.node.clone()),
                    props.remote.clone(),
                    true,
                ),
                Fa::new("hdd-o"),
            )
        };

        let mut menu = if media == PveQmIdeMedia::Disk {
            self.disk_menu(ctx, name, true, true)
        } else {
            Menu::new()
        };

        menu.add_item({
            let on_done = {
                let link = ctx.link().clone();
                move |_| link.send_show_dialog(None)
            };
            let on_confirm = {
                let link = ctx.link().clone();
                let name = name.to_string();
                move |_| link.send_delete(&name, None)
            };

            let (title, icon_class) = if media == PveQmIdeMedia::Disk {
                (tr!("Detach"), "fa fa-sign-out")
            } else {
                (tr!("Remove"), "fa fa-trash-o")
            };

            let dialog: Html = if media == PveQmIdeMedia::Disk {
                confirm_detach_entry(name, true)
                    .on_close(on_done)
                    .on_confirm(on_confirm)
                    .into()
            } else {
                confirm_remove_entry(name, true)
                    .on_close(on_done)
                    .on_confirm(on_confirm)
                    .into()
            };

            MenuItem::new(title).icon_class(icon_class).on_select({
                let link = ctx.link().clone();
                move |_| link.send_show_dialog(Some(dialog.clone()))
            })
        });

        let mut tile = self.property_tile_with_menu(
            ctx,
            record,
            pending,
            property,
            icon,
            (media != PveQmIdeMedia::Disk || props.can_manage_disks()).then_some(menu),
            EditAction::Edit,
        );
        tile.set_key(name.to_string());
        tile
    }

    fn unused_disk_list_tile(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        name: &str,
        record: &Value,
        pending: &Value,
    ) -> ListTile {
        let props = ctx.props();
        let menu = self.disk_menu(ctx, name, true, false).with_item({
            let volume = record[name].as_str().unwrap_or(name);
            let dialog: Html = confirm_delete_volume(name, volume, true)
                .on_close({
                    let link = ctx.link().clone();
                    move |_| link.send_show_dialog(None)
                })
                .on_confirm({
                    let link = ctx.link().clone();
                    let name = name.to_string();
                    move |_| link.send_delete(&name, None)
                })
                .into();

            MenuItem::new(tr!("Delete volume"))
                .icon_class("fa fa-trash-o")
                .on_select({
                    let link = ctx.link().clone();
                    move |_| link.send_show_dialog(Some(dialog.clone()))
                })
        });

        let icon = Fa::new("hdd-o");
        let property = qemu_disk_property(
            Some(name.to_string()),
            Some(props.node.clone()),
            props.remote.clone(),
            true,
        );

        let mut tile = self.property_tile_with_menu(
            ctx,
            record,
            pending,
            property,
            icon,
            props.can_manage_disks().then_some(menu),
            EditAction::Add,
        );
        tile.set_key(name.to_string());
        tile
    }

    // efi or tpm disks
    fn state_disk_list_tile(
        &self,
        ctx: &PveQemuHardwarePanelContext,
        property: EditableProperty,
        record: &Value,
        pending: &Value,
    ) -> ListTile {
        let name = property.get_name().cloned().unwrap();
        let menu = self.disk_menu(ctx, &name, false, false).with_item({
            let dialog: Html = confirm_remove_entry(&name, true)
                .on_close({
                    let link = ctx.link().clone();
                    move |_| link.send_show_dialog(None)
                })
                .on_confirm({
                    let link = ctx.link().clone();
                    let name = name.to_string();
                    let async_submit = self.async_submit.clone();
                    move |_| link.send_delete(&name, Some(async_submit.clone()))
                })
                .into();

            MenuItem::new(tr!("Delete disk")).on_select({
                let link = ctx.link().clone();
                move |_| link.send_show_dialog(Some(dialog.clone()))
            })
        });

        let icon = Fa::new("hdd-o");

        let mut tile = self.property_tile_with_menu(
            ctx,
            record,
            pending,
            property,
            icon,
            ctx.props().can_manage_disks().then_some(menu),
            EditAction::None,
        );
        tile.set_key(name.to_string());
        tile
    }

    fn view_list(&self, ctx: &PveQemuHardwarePanelContext, data: &PvePendingConfiguration) -> Html {
        let props = ctx.props();
        let mut list: Vec<ListTile> = Vec::new();

        let PvePendingConfiguration {
            current,
            pending,
            keys,
        } = data;

        let push_property_tile = |list: &mut Vec<_>, property: EditableProperty, icon, editable| {
            let name = match property.get_name() {
                Some(name) => name.to_string(),
                None::<_> => return,
            };

            if property.required || keys.contains(&name) {
                let mut tile =
                    self.property_tile(ctx, current, pending, property, icon, (), editable);
                tile.set_key(name);
                list.push(tile);
            }
        };

        push_property_tile(
            &mut list,
            self.memory_property.clone(),
            Fa::new("memory"),
            EditAction::Edit,
        );
        list.push(self.processor_list_tile(ctx, current, pending));
        push_property_tile(
            &mut list,
            self.bios_property.clone(),
            Fa::new("microchip"),
            EditAction::Edit,
        );
        push_property_tile(
            &mut list,
            self.display_property.clone(),
            Fa::new("desktop"),
            EditAction::Edit,
        );
        push_property_tile(
            &mut list,
            self.machine_property.clone(),
            Fa::new("cogs"),
            EditAction::Edit,
        );
        push_property_tile(
            &mut list,
            self.scsihw_property.clone(),
            Fa::new("database"),
            EditAction::Edit,
        );

        // fixme: this should be removable - add menu with delete
        push_property_tile(
            &mut list,
            self.vmstate_property.clone(),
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
            list.push(self.disk_list_tile(ctx, &name, media, current, pending));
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
            list.push(self.disk_list_tile(ctx, &name, media, current, pending));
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
            list.push(self.disk_list_tile(ctx, &name, media, current, pending));
        }

        for n in 0..QemuConfigVirtioArray::MAX {
            let name = format!("virtio{n}");
            if !keys.contains(&name) {
                continue;
            }
            list.push(self.disk_list_tile(ctx, &name, PveQmIdeMedia::Disk, current, pending));
        }

        for n in 0..QemuConfigNetArray::MAX {
            let name = format!("net{n}");
            if !keys.contains(&name) {
                continue;
            }
            list.push(self.network_list_tile(ctx, &name, current, pending));
        }

        if keys.contains("efidisk0") {
            let property = qemu_efidisk_property(
                Some("efidisk0".into()),
                Some(props.node.clone()),
                props.remote.clone(),
                true,
            );
            list.push(self.state_disk_list_tile(ctx, property, current, pending));
        }

        if keys.contains("tpmstate0") {
            let property = qemu_tpmstate_property(
                Some("tpmstate0".into()),
                Some(props.node.clone()),
                props.remote.clone(),
                true,
            );
            list.push(self.state_disk_list_tile(ctx, property, current, pending));
        }

        for n in 0..QemuConfigUnusedArray::MAX {
            let name = format!("unused{n}");
            if !keys.contains(&name) {
                continue;
            }
            list.push(self.unused_disk_list_tile(ctx, &name, current, pending));
        }

        List::from_tiles(list)
            .grid_template_columns("auto 1fr")
            .into()
    }

    fn card_menu(&self, ctx: &PveQemuHardwarePanelContext, data: &PvePendingConfiguration) -> Html {
        let props = ctx.props();

        if !props.can_manage_disks() {
            return html! {};
        }

        let PvePendingConfiguration {
            current: _,
            pending,
            keys: _,
        } = data;

        let has_efidisk = pending.get("efidisk0").is_some();
        let has_tpmstate = pending.get("tpmstate0").is_some();

        let menu = Menu::new()
            .with_item({
                MenuItem::new(tr!("Add Hard Disk"))
                    .icon_class("fa fa-hdd-o")
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_disk_property(
                            None,
                            Some(props.node.clone()),
                            props.remote.clone(),
                            true,
                        );
                        let async_submit = self.async_submit.clone();
                        move |_| {
                            link.send_add_property(property.clone(), Some(async_submit.clone()))
                        }
                    })
            })
            .with_item({
                MenuItem::new(tr!("Add CD/DVD drive"))
                    .icon_class("fa fa-cdrom")
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_cdrom_property(
                            None,
                            Some(props.node.clone()),
                            props.remote.clone(),
                            true,
                        );
                        move |_| link.send_add_property(property.clone(), None)
                    })
            })
            .with_item({
                MenuItem::new(tr!("Add Network card"))
                    .icon_class("fa fa-exchange")
                    .on_select({
                        let link = ctx.link().clone();
                        let property = qemu_network_property(None, Some(props.node.clone()), true);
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
                            true,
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
                            true,
                        );
                        move |_| link.send_add_property(property.clone(), None)
                    })
            });

        MenuButton::new("")
            .icon_class("fa fa-bars")
            .class("circle")
            .menu(menu)
            .into()
    }
}

type PveQemuHardwarePanelContext = Context<PvePendingPropertyView<PveQemuHardwarePanel>>;

impl PendingPropertyView for PveQemuHardwarePanel {
    type Message = Msg;
    type Properties = QemuHardwarePanel;
    const MOBILE: bool = true;

    fn create(ctx: &PveQemuHardwarePanelContext) -> Self {
        let props = ctx.props();

        let mobile = true;

        let username = crate::http_get_auth()
            .map(|info| info.userid.clone())
            .unwrap_or_default();
        let user_is_root = props.remote.is_none() && username == "root@pam";

        let submit_url =
            guest_config_submit_url(props.vmid, &props.node, &props.remote, PveGuestType::Qemu);

        Self {
            view_state: PendingPropertyViewState::default(),

            async_submit: super::create_on_submit(
                submit_url,
                props.on_start_command.clone(),
                true,
                5,
            ),
            memory_property: qemu_memory_property(mobile),
            bios_property: qemu_bios_property(mobile),
            sockets_cores_property: qemu_sockets_cores_property(
                props.node.clone(),
                props.remote.clone(),
                user_is_root,
                mobile,
            ),
            kernel_scheduler_property: qemu_kernel_scheduler_property(user_is_root, mobile),
            cpu_flags_property: qemu_cpu_flags_property(mobile),
            display_property: qemu_display_property(mobile),
            machine_property: qemu_machine_property(mobile),
            scsihw_property: qemu_scsihw_property(mobile),
            vmstate_property: qemu_vmstate_property(),
        }
    }

    fn changed(&mut self, ctx: &PveQemuHardwarePanelContext, old_props: &Self::Properties) -> bool {
        let props = ctx.props();

        if props.editable_properties != old_props.editable_properties
            || props.readonly != old_props.readonly
        {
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
        let title = tr!("Hardware");
        let min_height = 200;

        let card = match (&self.data, &self.error) {
            (None::<_>, None::<_>) => standard_card(title, (), ())
                .class(pwt::css::Display::Flex)
                .class(pwt::css::FlexDirection::Column)
                .min_height(min_height)
                .with_child(pwt::widget::Progress::new().class("pwt-delay-visibility"))
                .with_child(
                    Container::new()
                        .class(pwt::css::FlexFit)
                        .class("pwt-bg-color-neutral"),
                ),
            (None::<_>, Some(err)) => standard_card(title, (), ())
                .class(pwt::css::Display::Flex)
                .class(pwt::css::FlexDirection::Column)
                .min_height(min_height)
                .with_child(
                    pwt::widget::error_message(&err.to_string())
                        .padding(2)
                        .class(pwt::css::FlexFit)
                        .class("pwt-bg-color-neutral"),
                ),
            (Some(data), Some(err)) => {
                let card_menu = self.card_menu(ctx, data);
                standard_card(title, (), card_menu)
                    .with_child(
                        pwt::widget::error_message(&err.to_string())
                            .padding(2)
                            .border_bottom(true)
                            .class("pwt-bg-color-neutral"),
                    )
                    .with_child(self.view_list(ctx, data))
            }
            (Some(data), None::<_>) => {
                let card_menu = self.card_menu(ctx, data);
                standard_card(title, (), card_menu).with_child(self.view_list(ctx, data))
            }
        };
        card.with_optional_child(self.dialog.clone()).into()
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
