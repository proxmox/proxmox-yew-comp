use std::borrow::BorrowMut;
use std::cell::RefCell;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use anyhow::Error;
use futures::future::{abortable, try_join_all, AbortHandle};
use indexmap::IndexMap;
use serde_json::json;

use yew::html::IntoPropValue;
use yew::virtual_dom::{Key, VComp, VNode};

use pwt::css;
use pwt::prelude::*;
use pwt::state::{Selection, Store};
use pwt::widget::data_table::{DataTable, DataTableColumn, DataTableHeader};
use pwt::widget::form::Checkbox;
use pwt::widget::menu::{Menu, MenuButton, MenuItem};
use pwt::widget::{Container, Toolbar};

use pwt_macros::builder;

use proxmox_access_control::types::{AclListItem, AclUgidType};

use crate::{
    ConfirmButton, EditWindow, LoadableComponent, LoadableComponentContext,
    LoadableComponentMaster, LoadableComponentScopeExt, LoadableComponentState,
};

use super::acl_edit::AclEditWindow;

#[derive(PartialEq, Properties)]
#[builder]
pub struct AclView {
    /// Show the ACL entries for the specified API path and sub-paths only.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    acl_path: Option<AttrValue>,

    /// Show entries on these exact paths in the supplied order, without their subtrees. Overrides
    /// `acl_path` when set; an empty list shows no entries and makes no request. Changing the
    /// scope or endpoint clears the selection and closes any open add dialog.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    exact_paths: Option<Rc<Vec<AttrValue>>>,

    /// Offer removal of the selected entry. Disable for a read-only list; the add menu can be
    /// configured independently.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or(true)]
    allow_remove: bool,

    /// Specifies the endpoint from which to fetch the ACL entries from via GET and to update them
    /// via PUT requests.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or(String::from("/access/acl"))]
    acl_api_endpoint: String,

    /// Menu entries for editing the ACL. The key is used as the menu label while the value should
    /// be a tuple containing icon class and the dialog for editing ACL entries.
    #[prop_or_default]
    // using an index map here preserves the insertion order
    edit_acl_menu: IndexMap<AttrValue, (Classes, EditWindow)>,

    /// Interval in milliseconds for periodically reloading the entries; `None` only loads on
    /// explicit actions. ACL entries can change behind the view's back, so this defaults to 5000.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or(Some(5000))]
    auto_reload_interval: Option<u32>,
}

impl AclView {
    pub fn new() -> Self {
        yew::props!(Self {})
    }

    fn list_urls(&self) -> Vec<String> {
        let url = &self.acl_api_endpoint;
        let scoped = |path: &str, exact| {
            let (base, query) = url.split_once('?').unwrap_or((url, ""));
            let mut params = url::form_urlencoded::Serializer::new(String::new());
            for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
                if key != "path" && !(exact && key == "exact") {
                    params.append_pair(&key, &value);
                }
            }
            params.append_pair("path", path);
            if exact {
                params.append_pair("exact", "1");
            }
            format!("{base}?{}", params.finish())
        };
        if let Some(paths) = &self.exact_paths {
            let mut seen = HashSet::new();
            paths
                .iter()
                .filter(|p| seen.insert(p.as_str()))
                .map(|p| scoped(p, true))
                .collect()
        } else if let Some(path) = &self.acl_path {
            vec![scoped(path, false)]
        } else {
            vec![url.clone()]
        }
    }

    pub fn with_acl_edit_menu_entry(
        mut self,
        lable: impl Into<AttrValue>,
        icon: impl Into<Classes>,
        dialog: impl AclEditWindow,
    ) -> Self {
        self.add_acl_edit_menu_entry(lable, icon, dialog);
        self
    }

    pub fn add_acl_edit_menu_entry(
        &mut self,
        lable: impl Into<AttrValue>,
        icon: impl Into<Classes>,
        dialog: impl AclEditWindow,
    ) {
        self.edit_acl_menu
            .borrow_mut()
            .insert(lable.into(), (icon.into(), dialog.into()));
    }
}

impl Default for AclView {
    fn default() -> Self {
        AclView::new()
    }
}

impl From<AclView> for VNode {
    fn from(value: AclView) -> Self {
        VComp::new::<LoadableComponentMaster<ProxmoxAclView>>(Rc::new(value), None).into()
    }
}

#[derive(Clone, PartialEq)]
enum ViewState {
    AddAcl(AttrValue),
}

enum Msg {
    Remove,
}

struct ProxmoxAclView {
    state: LoadableComponentState<ViewState>,
    selection: Selection,
    store: Store<AclListItem>,
    pending: RefCell<Option<AbortHandle>>,
}

pwt::impl_deref_mut_property!(ProxmoxAclView, state, LoadableComponentState<ViewState>);

impl ProxmoxAclView {
    fn columns(exact: bool) -> Rc<Vec<DataTableHeader<AclListItem>>> {
        let sort_order = (!exact).then_some(true);
        Rc::new(vec![
            DataTableColumn::new(tr!("Path"))
                .flex(1)
                .render(|item: &AclListItem| item.path.as_str().into())
                .sorter(|a: &AclListItem, b: &AclListItem| {
                    a.path.to_lowercase().cmp(&b.path.to_lowercase())
                })
                .sort_order(sort_order)
                .into(),
            DataTableColumn::new(tr!("User/Group/API Token"))
                .flex(1)
                .render(|item: &AclListItem| item.ugid.as_str().into())
                .sorter(|a: &AclListItem, b: &AclListItem| {
                    a.ugid.to_lowercase().cmp(&b.ugid.to_lowercase())
                })
                .sort_order(sort_order)
                .into(),
            DataTableColumn::new(tr!("Role"))
                .flex(1)
                .render(|item: &AclListItem| item.roleid.as_str().into())
                .sorter(|a: &AclListItem, b: &AclListItem| {
                    a.roleid.to_lowercase().cmp(&b.roleid.to_lowercase())
                })
                .into(),
            DataTableColumn::new(tr!("Propagate"))
                .justify("center")
                .render(|item: &AclListItem| {
                    Container::new()
                        .class("pwt-d-flex pwt-justify-content-center")
                        .with_child(
                            // read-only cell, keep it out of the tab order (the checkbox
                            // element takes its tabindex from the input props)
                            FieldBuilder::tabindex(
                                Checkbox::new().checked(item.propagate).disabled(true),
                                -1,
                            ),
                        )
                        .into()
                })
                .sorter(|a: &AclListItem, b: &AclListItem| a.propagate.cmp(&b.propagate))
                .into(),
        ])
    }
}

impl LoadableComponent for ProxmoxAclView {
    type Properties = AclView;
    type Message = Msg;
    type ViewState = ViewState;

    fn create(ctx: &LoadableComponentContext<Self>) -> Self {
        let link = ctx.link();
        if let Some(interval) = ctx.props().auto_reload_interval {
            link.repeated_load(interval);
        }

        let selection = Selection::new().on_select({
            let link = ctx.link().clone();
            move |_| link.send_redraw()
        });

        let store = Store::with_extract_key(|record: &AclListItem| {
            let acl_id = format!("{} for {} - {}", record.path, record.ugid, record.roleid);
            Key::from(acl_id)
        });

        Self {
            state: LoadableComponentState::new(),
            selection,
            store,
            pending: RefCell::default(),
        }
    }

    fn changed(&mut self, ctx: &LoadableComponentContext<Self>, old: &Self::Properties) -> bool {
        let props = ctx.props();
        if props.acl_path != old.acl_path
            || props.exact_paths != old.exact_paths
            || props.acl_api_endpoint != old.acl_api_endpoint
        {
            if let Some(load) = self.pending.take() {
                load.abort();
            }
            self.selection.clear();
            self.store.clear();
            ctx.link().change_view(None);
            ctx.link().send_reload();
        }
        if props.auto_reload_interval != old.auto_reload_interval {
            ctx.link()
                .repeated_load(props.auto_reload_interval.unwrap_or(0));
        }
        true
    }

    fn load(
        &self,
        ctx: &LoadableComponentContext<Self>,
    ) -> Pin<Box<dyn Future<Output = Result<(), Error>>>> {
        let store = self.store.clone();
        let urls = ctx.props().list_urls();
        let (load, handle) = abortable(async move {
            let requests = urls
                .into_iter()
                .map(|url| crate::http_get::<Vec<AclListItem>>(url, None));
            let entries = try_join_all(requests).await?;
            // The API returns entries in hash map order. Sort each reply by itself, so the rows
            // stay stable across reloads while the replies keep the order of `exact_paths`. Fold
            // case like the column sorters; the exact text orders entries differing only in case.
            store.set_data(
                entries
                    .into_iter()
                    .flat_map(|mut entries| {
                        entries.sort_by_cached_key(|entry| {
                            let folded = (
                                entry.path.to_lowercase(),
                                entry.ugid.to_lowercase(),
                                entry.roleid.to_lowercase(),
                            );
                            let exact =
                                (entry.path.clone(), entry.ugid.clone(), entry.roleid.clone());
                            (folded, exact)
                        });
                        entries
                    })
                    .collect(),
            );
            Ok(())
        });
        if let Some(previous) = self.pending.replace(Some(handle)) {
            previous.abort();
        }
        Box::pin(async move { load.await? })
    }

    fn toolbar(&self, ctx: &LoadableComponentContext<Self>) -> Option<Html> {
        if !ctx.props().allow_remove && ctx.props().edit_acl_menu.is_empty() {
            return None;
        }

        let mut toolbar = Toolbar::new()
            .class("pwt-w-100")
            .class("pwt-overflow-hidden")
            .border_bottom(true);

        if !ctx.props().edit_acl_menu.is_empty() {
            let add_menu = ctx.props().edit_acl_menu.iter().fold(
                Menu::new(),
                |add_menu, (label, (icon, _))| {
                    let msg = label.to_owned();

                    add_menu.with_item(
                        MenuItem::new(label.to_owned())
                            .icon_class(icon.to_owned())
                            .on_select(ctx.link().change_view_callback(move |_| {
                                Some(ViewState::AddAcl(msg.clone()))
                            })),
                    )
                },
            );

            toolbar.add_child(MenuButton::new(tr!("Add")).show_arrow(true).menu(add_menu));
        }

        if ctx.props().allow_remove {
            toolbar.add_child(
                ConfirmButton::new(tr!("Remove ACL Entry"))
                    .dangerous(true)
                    .confirm_message(tr!("Are you sure you want to remove this ACL entry?"))
                    .disabled(self.selection.selected_key().is_none())
                    .on_activate(ctx.link().callback(|_| Msg::Remove)),
            );
        }

        Some(toolbar.into())
    }

    fn update(&mut self, ctx: &LoadableComponentContext<Self>, msg: Self::Message) -> bool {
        match msg {
            Msg::Remove => {
                if !ctx.props().allow_remove {
                    return false;
                }
                if let Some(key) = self.selection.selected_key() {
                    if let Some(record) = self.store.read().lookup_record(&key).cloned() {
                        let link = ctx.link().clone();
                        let url = ctx.props().acl_api_endpoint.to_owned();

                        self.spawn(async move {
                            let data = match record.ugid_type {
                                AclUgidType::User => json!({
                                    "delete": true,
                                    "path": record.path,
                                    "role": record.roleid,
                                    "auth-id": record.ugid,
                                }),
                                AclUgidType::Group => json!({
                                    "delete": true,
                                    "path": record.path,
                                    "role": record.roleid,
                                    "group": record.ugid,
                                }),
                            };

                            match crate::http_put(url, Some(data)).await {
                                Ok(()) => {
                                    link.send_reload();
                                    crate::AclContext::reload_local_tree().await;
                                }
                                Err(err) => link.show_error("Removing ACL failed", err, true),
                            }
                        });
                    }
                }
                false
            }
        }
    }

    fn main_view(&self, ctx: &LoadableComponentContext<Self>) -> Html {
        let exact = ctx.props().exact_paths.is_some();
        DataTable::new(Self::columns(exact), self.store.clone())
            // PWT retains header sort state across changes to columns with the same names.
            .key(if exact { "exact" } else { "subtree" })
            .class(css::FlexFit)
            .selection(self.selection.clone())
            .into()
    }

    fn dialog_view(
        &self,
        ctx: &LoadableComponentContext<Self>,
        view_state: &Self::ViewState,
    ) -> Option<Html> {
        match view_state {
            ViewState::AddAcl(key) => ctx.props().edit_acl_menu.get(key).map(|(_, dialog)| {
                dialog
                    .clone()
                    .on_done(ctx.link().change_view_callback(|_| None))
                    .into()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_urls() {
        let view = AclView::new();
        assert_eq!(view.list_urls(), ["/access/acl"]);
        let view = view.acl_path("/one");
        assert_eq!(view.list_urls(), ["/access/acl?path=%2Fone"]);
        let view = view.acl_api_endpoint("/acl?other=yes&exact=0");
        assert_eq!(view.list_urls(), ["/acl?other=yes&exact=0&path=%2Fone"]);
        let view = view.exact_paths(Rc::new(vec!["/a b".into(), "/a&b".into(), "/a b".into()]));
        assert_eq!(
            view.list_urls(),
            [
                "/acl?other=yes&path=%2Fa+b&exact=1",
                "/acl?other=yes&path=%2Fa%26b&exact=1"
            ]
        );
        assert!(view.exact_paths(Rc::new(Vec::new())).list_urls().is_empty());
    }
}
