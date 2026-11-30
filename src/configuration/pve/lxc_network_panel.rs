use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use anyhow::Error;
use proxmox_schema::property_string::PropertyString;
use pve_api_types::{LxcConfig, LxcConfigNet};
use serde_json::{json, Value};

use pwt::widget::data_table::{DataTable, DataTableColumn, DataTableHeader, DataTableMouseEvent};
use pwt::widget::{Button, Column, Container, Fa, List, ListTile, Toolbar};
use yew::html::IntoPropValue;
use yew::virtual_dom::{Key, VComp, VNode};

use proxmox_deb_version::Version;
use pwt::prelude::*;
use pwt::props::{ExtractPrimaryKey, SubmitCallback};
use pwt::state::{Selection, Store};

use pwt_macros::builder;

use crate::configuration::{guest_config_submit_url, guest_config_url};
use crate::form::pve::{lxc_network_property, PveGuestType};
use crate::form::typed_load;
use crate::{
    http_put, ConfirmButton, LoadableComponentMaster, LoadableComponentState, PropertyEditDialog,
};
use crate::{LoadableComponent, LoadableComponentContext, LoadableComponentScopeExt};

#[derive(Clone, PartialEq, Properties)]
#[builder]
pub struct LxcNetworkPanel {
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
}

impl LxcNetworkPanel {
    pub fn new(node: impl Into<AttrValue>, vmid: u32) -> Self {
        yew::props!(Self {
            node: node.into(),
            vmid,
        })
    }
}

#[derive(Clone, PartialEq)]
struct NetworkEntry {
    key: Key,
    config: LxcConfigNet,
}

impl ExtractPrimaryKey for NetworkEntry {
    fn extract_key(&self) -> Key {
        self.key.clone()
    }
}

#[derive(PartialEq)]
pub enum ViewState {
    Add,
    Edit(Key),
}

pub enum Msg {
    SelectionChange,
    Remove(Key),
}

pub struct LxcNetworkComp {
    state: LoadableComponentState<ViewState>,
    columns: Rc<Vec<DataTableHeader<NetworkEntry>>>,
    store: Store<NetworkEntry>,
    selection: Selection,
}

pwt::impl_deref_mut_property!(LxcNetworkComp, state, LoadableComponentState<ViewState>);

impl LxcNetworkComp {
    fn edit_dialog(&self, ctx: &LoadableComponentContext<Self>, name: Option<String>) -> Html {
        let props = ctx.props();
        let link = ctx.link().clone();

        let property = lxc_network_property(
            Some(props.node.clone()),
            props.remote.clone(),
            name,
            props.mobile,
        );

        let url = guest_config_url(props.vmid, &props.node, &props.remote, PveGuestType::Lxc);
        let loader = typed_load::<LxcConfig>(url);
        let on_submit = (!props.readonly).then(|| {
            let url =
                guest_config_submit_url(props.vmid, &props.node, &props.remote, PveGuestType::Lxc);
            SubmitCallback::new(move |value: Value| {
                let url = url.clone();
                async move { http_put(url, Some(value)).await }
            })
        });
        PropertyEditDialog::from(property.clone())
            .mobile(props.mobile)
            .on_done(move |_| {
                link.change_view(None);
                link.send_reload();
            })
            .loader(loader)
            .on_submit(on_submit)
            .into()
    }
}

impl LoadableComponent for LxcNetworkComp {
    type Message = Msg;
    type Properties = LxcNetworkPanel;
    type ViewState = ViewState;

    fn load(
        &self,
        ctx: &LoadableComponentContext<Self>,
    ) -> Pin<Box<dyn Future<Output = Result<(), Error>>>> {
        let props = ctx.props();
        let store = self.store.clone();
        let url = guest_config_url(props.vmid, &props.node, &props.remote, PveGuestType::Lxc);
        Box::pin(async move {
            let data: LxcConfig = crate::http_get(url, None).await?;

            let mut list = Vec::new();
            for (index, net) in data.net.iter() {
                let net: PropertyString<LxcConfigNet> =
                    serde_json::from_value(Value::String(net.clone()))?;

                list.push(NetworkEntry {
                    key: Key::from(format!("net{}", index)),
                    config: net.into_inner(),
                });
            }
            store.write().set_data(list);
            Ok(())
        })
    }

    fn create(ctx: &LoadableComponentContext<Self>) -> Self {
        let selection = Selection::new().on_select(ctx.link().callback(|_| Msg::SelectionChange));
        let store = Store::new().on_change({
            let link = ctx.link().clone();
            move |_| link.send_redraw()
        });

        ctx.link().repeated_load(3000);

        Self {
            state: LoadableComponentState::new(),
            store,
            selection,
            columns: columns(),
        }
    }

    fn update(&mut self, ctx: &LoadableComponentContext<Self>, msg: Self::Message) -> bool {
        let props = ctx.props();
        let link = ctx.link().clone();
        match msg {
            Msg::SelectionChange => true,
            Msg::Remove(key) => {
                let url = guest_config_submit_url(
                    props.vmid,
                    &props.node,
                    &props.remote,
                    PveGuestType::Lxc,
                );

                self.spawn(async move {
                    let param = json!({ "delete": [ key.to_string() ]});
                    let result: Result<(), _> = crate::http_put(&url, Some(param)).await;
                    if let Err(err) = result {
                        link.show_error(tr!("Remove network failed"), err, true);
                    }
                });
                true
            }
        }
    }

    fn changed(
        &mut self,
        ctx: &LoadableComponentContext<Self>,
        old_props: &Self::Properties,
    ) -> bool {
        let props = ctx.props();

        if !(props.vmid == old_props.vmid
            && props.node == old_props.node
            && props.remote == old_props.remote)
        {
            ctx.link().send_reload();
        }
        true
    }

    fn toolbar(&self, ctx: &LoadableComponentContext<Self>) -> Option<Html> {
        let props = ctx.props();
        let link = ctx.link();

        if props.mobile || props.readonly {
            return None;
        }

        let selected_key = self.selection.selected_key();
        let disable_edit = selected_key.is_none();
        let disable_remove = selected_key.is_none();

        let toolbar = Toolbar::new()
            .class("pwt-overflow-hidden")
            .class("pwt-border-bottom")
            .with_child(Button::new(tr!("Add")).onclick({
                let link = link.clone();
                move |_| link.change_view(Some(ViewState::Add))
            }))
            .with_child({
                let msg = selected_key
                    .as_ref()
                    .map(|key| super::guest::confirm_remove_message(&key.to_string()));
                ConfirmButton::new(tr!("Remove"))
                    .disabled(disable_remove)
                    .confirm_message(msg)
                    .on_activate({
                        let link = link.clone();
                        let key = selected_key.clone();
                        move |_| {
                            if let Some(key) = &key {
                                link.send_message(Msg::Remove(key.clone()))
                            }
                        }
                    })
            })
            .with_child(Button::new(tr!("Edit")).disabled(disable_edit).onclick({
                let link = link.clone();
                let key = selected_key.clone();
                move |_| {
                    if let Some(key) = &key {
                        link.change_view(Some(ViewState::Edit(key.clone())))
                    }
                }
            }));

        Some(toolbar.into())
    }

    fn main_view(&self, ctx: &LoadableComponentContext<Self>) -> Html {
        let props = ctx.props();
        let readonly = props.readonly;
        let link = ctx.link().clone();

        if props.mobile {
            let mut tiles = Vec::new();

            let guard = self.store.read();
            let data = guard.data();

            for item in data {
                let mut tile = render_list_tile(item);

                if !readonly {
                    tile.set_interactive(true);
                    let link = link.clone();
                    let key = item.extract_key();
                    tile.set_on_activate(move |_| {
                        link.change_view(Some(ViewState::Edit(key.clone())))
                    })
                }
                tiles.push(tile)
            }

            List::from_tiles(tiles)
                .class(pwt::css::FlexFit)
                .grid_template_columns("auto 1fr")
                .into()
        } else {
            DataTable::new(Rc::clone(&self.columns), self.store.clone())
                .class(pwt::css::FlexFit)
                .selection(self.selection.clone())
                .striped(true)
                .virtual_scroll(false)
                .show_header(!props.mobile)
                .on_row_dblclick(move |event: &mut DataTableMouseEvent| {
                    if !readonly {
                        let key: Key = event.record_key.clone();
                        link.change_view(Some(ViewState::Edit(key)));
                    }
                })
                .into()
        }
    }

    fn dialog_view(
        &self,
        ctx: &LoadableComponentContext<Self>,
        view_state: &Self::ViewState,
    ) -> Option<Html> {
        match view_state {
            ViewState::Add => Some(self.edit_dialog(ctx, None)),
            ViewState::Edit(key) => Some(self.edit_dialog(ctx, Some(key.to_string()))),
        }
    }
}

fn render_two_lines(
    line1: Option<impl std::fmt::Display>,
    line2: Option<impl std::fmt::Display>,
) -> Html {
    let line1 = line1.map(|l| l.to_string()).filter(|l| !l.is_empty());
    let line2 = line2.map(|l| l.to_string()).filter(|l| !l.is_empty());

    match (line1, line2) {
        (Some(line1), Some(line2)) => html! {<><div>{line1}</div><div>{line2}</div></>},
        (Some(line1), None) => html! {line1},
        (None, Some(line2)) => html! {line2},
        _ => html! {},
    }
}

fn render_list_tile(item: &NetworkEntry) -> ListTile {
    let mut title = format!("{}: {}", item.key, item.config.name);

    if let Some(bridge) = &item.config.bridge {
        title += &format!(" ({bridge})");
    }

    let mut options = Vec::new();

    if let Some(hwaddr) = &item.config.hwaddr {
        options.push(hwaddr.clone());
    }

    if let Some(tag) = &item.config.tag {
        options.push(format!("[tag={tag}]"));
    }

    let mut column = Column::new().gap(1).style("min-width", "140px").with_child(
        Container::new()
            .class("pwt-font-size-title-medium")
            .style("overflow-wrap", "anywhere")
            .key("title")
            .with_child(title),
    );

    let mut add_text_line = |text: String| {
        column.add_child(
            Container::new()
                .class("pwt-font-size-title-small")
                .style("overflow-wrap", "anywhere")
                .key("title")
                .with_child(text),
        );
    };

    if let Some(ip) = &item.config.ip {
        let text = if ip.contains('/') {
            ip.clone()
        } else {
            format!("ip: {ip}")
        };
        add_text_line(text);
    }

    if let Some(ip6) = &item.config.ip6 {
        let text = if ip6.contains('/') {
            ip6.clone()
        } else {
            format!("ip6: {ip6}")
        };
        add_text_line(text);
    }

    let down = item.config.link_down.unwrap_or(false);
    let firewall = item.config.firewall.unwrap_or(false);
    let icon_class = if down {
        "ban"
    } else if firewall {
        "shield"
    } else {
        "exchange"
    };

    let icon = Fa::new(icon_class)
        .large_2x()
        .fixed_width()
        .class(pwt::css::AlignSelf::Center);

    ListTile::new()
        .class(pwt::css::AlignItems::Center)
        .class("pwt-column-gap-2")
        .border_bottom(true)
        .with_child(icon)
        .with_child(column)
}

fn columns() -> Rc<Vec<DataTableHeader<NetworkEntry>>> {
    Rc::new(vec![
        DataTableColumn::new(tr!("ID"))
            .width("minmax(80px, auto)")
            .get_property(|item: &NetworkEntry| &item.key)
            .into(),
        DataTableColumn::new(tr!("Name"))
            .width("minmax(80px, auto)")
            .get_property(|item: &NetworkEntry| &item.config.name)
            // The disconnected column is hidden by default, so keep that state visible here.
            .render(|item: &NetworkEntry| match item.config.link_down {
                Some(true) => html! { tr!("{0} (disconnected)", item.config.name) },
                _ => html! { &item.config.name },
            })
            .into(),
        DataTableColumn::new(tr!("Bridge"))
            .width("minmax(80px, auto)")
            .get_property_owned(|item: &NetworkEntry| {
                item.config.bridge.clone().unwrap_or_default()
            })
            .into(),
        DataTableColumn::new(tr!("Firewall"))
            .width("minmax(80px, auto)")
            .render({
                let yes_text = tr!("Yes");
                let no_text = tr!("No");

                move |item: &NetworkEntry| {
                    html! {{
                        match item.config.firewall.unwrap_or(false) {
                            true => &yes_text,
                            false => &no_text,
                        }
                    }}
                }
            })
            .into(),
        DataTableColumn::new(tr!("VLAN Tag"))
            .width("minmax(80px, auto)")
            .hidden(true)
            .render(|item: &NetworkEntry| {
                html! { item.config.tag.map(|tag| tag.to_string()).unwrap_or_default()}
            })
            .into(),
        DataTableColumn::new(tr!("MAC address"))
            .width("minmax(160px,1fr)")
            .hidden(true)
            .render(|item: &NetworkEntry| {
                html! { item.config.hwaddr.as_deref().unwrap_or("")}
            })
            .into(),
        DataTableColumn::new(tr!("CIDR"))
            .width("minmax(150px,1fr)")
            .render(move |item: &NetworkEntry| {
                render_two_lines(item.config.ip.as_ref(), item.config.ip6.as_ref())
            })
            .into(),
        DataTableColumn::new(tr!("Gateway"))
            .width("minmax(150px,1fr)")
            .hidden(true)
            .render(move |item: &NetworkEntry| {
                render_two_lines(item.config.gw.as_ref(), item.config.gw6.as_ref())
            })
            .into(),
        DataTableColumn::new(tr!("MTU"))
            .width("minmax(80px, auto)")
            .hidden(true)
            .render(|item: &NetworkEntry| {
                html! { item.config.mtu.map(|mtu| mtu.to_string()).unwrap_or_default()}
            })
            .into(),
        DataTableColumn::new(tr!("Disconnected"))
            .width("minmax(80px, auto)")
            .hidden(true)
            .render({
                let yes_text = tr!("Yes");
                let no_text = tr!("No");

                move |item: &NetworkEntry| {
                    html! {{
                        match item.config.link_down.unwrap_or(false) {
                            true => &yes_text,
                            false => &no_text,
                        }
                    }}
                }
            })
            .into(),
    ])
}

impl From<LxcNetworkPanel> for VNode {
    fn from(props: LxcNetworkPanel) -> Self {
        let comp = VComp::new::<LoadableComponentMaster<LxcNetworkComp>>(Rc::new(props), None);
        VNode::from(comp)
    }
}
