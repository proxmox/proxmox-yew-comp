//! Reusable modal window and menu builder for Proxmox VE bulk guest actions.

use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::rc::Rc;

use yew::html::{IntoEventCallback, IntoPropValue};
use yew::virtual_dom::{Key, VComp, VList, VNode};

use pwt::css::{
    AlignItems, ColorScheme, Display, Flex, FlexDirection, FlexFit, JustifyContent, Overflow,
};
use pwt::prelude::*;
use pwt::props::{IntoOptionalRenderFn, PwtSpace, RenderFn, SubmitCallback};
use pwt::state::{Selection, Store};
use pwt::widget::data_table::{DataTable, DataTableColumn, DataTableHeader, MultiSelectMode};
use pwt::widget::form::{Checkbox, Combobox, Field, Form, FormContext, Number, ResetButton};
use pwt::widget::menu::{Menu, MenuButton, MenuCheckbox, MenuEvent, MenuItem};
use pwt::widget::{
    error_message, get_unique_element_id, Button, Column, ConfirmDialog, Container, Dialog, Fa,
    FieldLabel, InputPanel, Mask, Panel, Row, Trigger,
};
use pwt::{tr, AsyncAbortGuard};
use pwt_macros::builder;

use crate::form::pve::PveGuestType;
use crate::GuestState;

/// Supported bulk operations on Proxmox VE guests.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum BulkGuestAction {
    Start,
    Shutdown,
    Hibernate,
    Migrate,
}

impl BulkGuestAction {
    /// All supported bulk actions in menu display order.
    pub const ALL: [Self; 4] = [Self::Start, Self::Shutdown, Self::Hibernate, Self::Migrate];

    /// Localized title used for menu entries and dialog titles.
    pub fn title(self) -> String {
        match self {
            Self::Start => tr!("Bulk Start"),
            Self::Shutdown => tr!("Bulk Shutdown"),
            Self::Hibernate => tr!("Bulk Hibernate"),
            Self::Migrate => tr!("Bulk Migrate"),
        }
    }

    /// Localized verb used for the primary submit button.
    pub fn label(self) -> String {
        match self {
            Self::Start => tr!("Start"),
            Self::Shutdown => tr!("Shutdown"),
            Self::Hibernate => tr!("Hibernate"),
            Self::Migrate => tr!("Migrate"),
        }
    }

    /// FontAwesome icon class matching the corresponding single-guest action.
    pub fn icon_class(self) -> &'static str {
        match self {
            Self::Start => "fa fa-fw fa-play",
            Self::Shutdown => "fa fa-fw fa-power-off",
            Self::Hibernate => "fa fa-fw fa-download",
            Self::Migrate => "fa fa-fw fa-paper-plane-o",
        }
    }

    fn allows_templates(self) -> bool {
        matches!(self, Self::Migrate)
    }

    fn requires_single_remote(self) -> bool {
        matches!(self, Self::Migrate)
    }

    fn needs_confirm(self) -> bool {
        !matches!(self, Self::Start)
    }

    fn default_filters(self) -> (Option<&'static str>, Option<PveGuestType>) {
        match self {
            Self::Start => (Some("stopped"), None),
            Self::Shutdown => (Some("running"), None),
            Self::Hibernate => (Some("running"), Some(PveGuestType::Qemu)),
            Self::Migrate => (None, None),
        }
    }
}

fn guest_type_key(guest_type: PveGuestType) -> &'static str {
    match guest_type {
        PveGuestType::Qemu => "qemu",
        PveGuestType::Lxc => "lxc",
    }
}

fn guest_type_label(guest_type: PveGuestType) -> String {
    match guest_type {
        PveGuestType::Qemu => tr!("VM"),
        PveGuestType::Lxc => tr!("CT"),
    }
}

/// Generic guest description passed to [`BulkGuestActionWindow`].
#[derive(Clone, Debug, PartialEq)]
pub struct BulkGuestItem {
    pub key: Key,
    pub vmid: u32,
    pub name: String,
    pub guest_type: PveGuestType,
    pub status: String,
    pub template: bool,
    pub remote: Option<String>,
    pub node: String,
    pub pool: Option<String>,
    pub tags: Vec<String>,
    pub ha_state: Option<String>,
}

/// Arguments passed to [`BulkGuestActionWindow::target_node_selector`].
#[derive(Clone, PartialEq)]
pub struct BulkTargetNodeSelectorArgs {
    pub remote: Option<AttrValue>,
    pub source_node: Option<AttrValue>,
    pub disabled: bool,
}

/// Options collected by [`BulkGuestActionWindow`] on submission.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BulkGuestOptions {
    pub max_workers: Option<u8>,
    pub force_stop: bool,
    pub timeout: Option<u16>,
    pub target_node: Option<String>,
    pub with_local_disks: bool,
    pub online: bool,
}

/// Submission payload emitted by [`BulkGuestActionWindow::on_submit`].
#[derive(Clone, Debug, PartialEq)]
pub struct BulkGuestSubmit {
    pub action: BulkGuestAction,
    pub remote: Option<String>,
    pub guests: Vec<BulkGuestItem>,
    pub options: BulkGuestOptions,
}

fn split_pve_tags(tags: &str) -> Vec<String> {
    tags.split([';', ',', ' '])
        .filter(|tag| !tag.is_empty())
        .map(String::from)
        .collect()
}

fn toggle_tag_in_list(current: &str, tag: &str) -> String {
    let mut tags = split_pve_tags(current);
    let before = tags.len();
    tags.retain(|existing| !existing.eq_ignore_ascii_case(tag));
    if tags.len() == before && !tag.is_empty() {
        tags.push(tag.to_string());
    }
    tags.join("; ")
}

fn guest_status_label(status: &str) -> String {
    match status {
        "running" => tr!("Running"),
        "stopped" => tr!("Stopped"),
        "paused" => tr!("Paused"),
        "suspended" => tr!("Suspended"),
        other => other.to_string(),
    }
}

/// Builds the 4-entry action menu (`Bulk Start`, `Bulk Shutdown`, `Bulk Hibernate`, `Bulk Migrate`).
///
/// Entries for which `disabled_reason` returns `Some(reason)` are disabled with `reason` as
/// their tooltip.
pub fn bulk_guest_action_menu(
    on_action: impl Into<Callback<BulkGuestAction>>,
    disabled_reason: impl Fn(BulkGuestAction) -> Option<String>,
) -> Menu {
    let on_action = on_action.into();
    Menu::new().items(BulkGuestAction::ALL.into_iter().map(|action| {
        let reason = disabled_reason(action);
        let text: Html = match &reason {
            Some(reason) => html! { <span title={reason.clone()}>{action.title()}</span> },
            None => action.title().into(),
        };
        let on_action = on_action.clone();
        MenuItem::new(text)
            .icon_class(action.icon_class())
            .disabled(reason.is_some())
            .on_select(move |_| on_action.emit(action))
            .into()
    }))
}

/// Modal dialog for selecting guests, filtering, configuring options, and running bulk operations.
///
/// The action, fixed scope (`show_remote`, `show_node`, `fixed_remote`, `source_node`), and custom
/// renderers are fixed for a mounted instance; callers must key the window when they change. Only
/// `guests` refreshes live while open.
#[derive(Clone, PartialEq, Properties)]
#[builder]
pub struct BulkGuestActionWindow {
    /// Optional Yew component key to remount the dialog when action or fixed scope changes.
    #[prop_or_default]
    pub key: Option<Key>,
    /// Bulk action to perform.
    pub action: BulkGuestAction,
    /// Pre-filtered list of guests in scope that the user may act on.
    pub guests: Rc<Vec<BulkGuestItem>>,
    /// Async submit callback invoked with the chosen action, visible selected guests, and options.
    pub on_submit: SubmitCallback<BulkGuestSubmit>,
    /// Whether to show the Remote column and filter when multiple remotes exist.
    #[builder]
    #[prop_or(false)]
    pub show_remote: bool,
    /// Whether to show the Node column and filter (hide in single-node scope).
    #[builder]
    #[prop_or(true)]
    pub show_node: bool,
    /// Fixed owning remote when the caller already scoped the dialog to a single remote.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub fixed_remote: Option<AttrValue>,
    /// Source node to exclude from target node selection in single-node scope.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub source_node: Option<AttrValue>,
    /// Target node field renderer for migration; must be registered as `target-node` in `FormContext`.
    #[builder_cb(
        IntoOptionalRenderFn,
        into_optional_render_fn,
        BulkTargetNodeSelectorArgs
    )]
    #[prop_or_default]
    pub target_node_selector: Option<RenderFn<BulkTargetNodeSelectorArgs>>,
    /// Optional custom renderer for the guest Name cell.
    #[builder_cb(IntoOptionalRenderFn, into_optional_render_fn, BulkGuestItem)]
    #[prop_or_default]
    pub render_name: Option<RenderFn<BulkGuestItem>>,
    /// Optional custom renderer for the guest Tags cell.
    #[builder_cb(IntoOptionalRenderFn, into_optional_render_fn, BulkGuestItem)]
    #[prop_or_default]
    pub render_tags: Option<RenderFn<BulkGuestItem>>,
    /// Called when the user closes or cancels the dialog.
    #[builder_cb(IntoEventCallback, into_event_callback, ())]
    #[prop_or_default]
    pub on_close: Option<Callback<()>>,
}

impl BulkGuestActionWindow {
    pwt::impl_yew_std_props_builder!();

    /// Creates a new [`BulkGuestActionWindow`] for `action` over `guests`.
    pub fn new<F, R>(action: BulkGuestAction, guests: Rc<Vec<BulkGuestItem>>, on_submit: F) -> Self
    where
        F: 'static + Fn(BulkGuestSubmit) -> R,
        R: 'static + Future<Output = Result<(), anyhow::Error>>,
    {
        yew::props!(Self {
            action,
            guests,
            on_submit: SubmitCallback::new(on_submit),
        })
    }
}

impl From<BulkGuestActionWindow> for VNode {
    fn from(val: BulkGuestActionWindow) -> Self {
        let key = val.key.clone();
        VComp::new::<ProxmoxBulkGuestActionWindow>(Rc::new(val), key).into()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct CompiledFilter {
    name_lower: String,
    status: Option<String>,
    guest_type: Option<PveGuestType>,
    remote: Option<String>,
    node: Option<String>,
    exclude_node: Option<String>,
    pool: Option<String>,
    ha_state: Option<String>,
    include_tags: Vec<String>,
    exclude_tags: Vec<String>,
}

impl CompiledFilter {
    fn for_action(
        action: BulkGuestAction,
        required_remote: Option<&str>,
        exclude_node: Option<&str>,
    ) -> Self {
        let (status, guest_type) = action.default_filters();
        Self {
            status: status.map(String::from),
            guest_type,
            remote: required_remote.map(String::from),
            exclude_node: exclude_node.map(String::from),
            ..Default::default()
        }
    }

    fn from_form(
        form: &FormContext,
        required_remote: Option<&str>,
        exclude_node: Option<&str>,
    ) -> Self {
        let guard = form.read();
        let text = |k: &'static str| {
            let v = guard.get_field_text(k);
            (!v.is_empty()).then_some(v)
        };
        let guest_type = match guard.get_field_text("type").as_str() {
            "qemu" => Some(PveGuestType::Qemu),
            "lxc" => Some(PveGuestType::Lxc),
            _ => None,
        };
        let include_tags = guard.get_field_text("include-tags");
        let exclude_tags = guard.get_field_text("exclude-tags");
        Self {
            name_lower: guard.get_field_text("name").to_lowercase(),
            status: text("status"),
            guest_type,
            remote: required_remote.map(String::from).or_else(|| text("remote")),
            node: text("node"),
            exclude_node: exclude_node.map(String::from),
            pool: text("pool"),
            ha_state: text("ha"),
            include_tags: split_pve_tags(&include_tags),
            exclude_tags: split_pve_tags(&exclude_tags),
        }
    }

    fn matches(&self, item: &BulkGuestItem) -> bool {
        let has_tag = |wanted: &[String]| {
            item.tags
                .iter()
                .any(|tag| wanted.iter().any(|w| tag.eq_ignore_ascii_case(w)))
        };
        self.remote
            .as_deref()
            .is_none_or(|r| !r.is_empty() && item.remote.as_deref() == Some(r))
            && self.exclude_node.as_deref() != Some(item.node.as_str())
            && (self.name_lower.is_empty() || item.name.to_lowercase().contains(&self.name_lower))
            && self.status.as_deref().is_none_or(|s| item.status == s)
            && self.guest_type.is_none_or(|t| item.guest_type == t)
            && self.node.as_deref().is_none_or(|n| item.node == n)
            && self
                .pool
                .as_deref()
                .is_none_or(|p| item.pool.as_deref() == Some(p))
            && self
                .ha_state
                .as_deref()
                .is_none_or(|h| item.ha_state.as_deref() == Some(h))
            && (self.include_tags.is_empty() || has_tag(&self.include_tags))
            && (self.exclude_tags.is_empty() || !has_tag(&self.exclude_tags))
    }
}

fn collect_sorted<'a>(values: impl Iterator<Item = &'a str>) -> Rc<Vec<AttrValue>> {
    let unique: BTreeSet<AttrValue> = values
        .filter(|value| !value.is_empty())
        .map(|value| AttrValue::from(value.to_string()))
        .collect();
    Rc::new(unique.into_iter().collect())
}

#[derive(Clone, Debug, Default, PartialEq)]
struct FilterMetadata {
    remotes: Rc<Vec<AttrValue>>,
    statuses: Vec<String>,
    nodes: Rc<Vec<AttrValue>>,
    pools: Rc<Vec<AttrValue>>,
    tags: Rc<Vec<AttrValue>>,
    ha_states: Rc<Vec<AttrValue>>,
}

impl FilterMetadata {
    fn from_items(items: &[BulkGuestItem]) -> Self {
        let statuses: BTreeSet<String> = items
            .iter()
            .map(|item| item.status.clone())
            .filter(|status| !status.is_empty())
            .collect();
        Self {
            remotes: collect_sorted(items.iter().filter_map(|i| i.remote.as_deref())),
            statuses: statuses.into_iter().collect(),
            nodes: collect_sorted(items.iter().map(|i| i.node.as_str())),
            pools: collect_sorted(items.iter().filter_map(|i| i.pool.as_deref())),
            tags: collect_sorted(items.iter().flat_map(|i| i.tags.iter().map(String::as_str))),
            ha_states: collect_sorted(items.iter().filter_map(|i| i.ha_state.as_deref())),
        }
    }
}

fn eligible_items(action: BulkGuestAction, guests: &[BulkGuestItem]) -> Vec<BulkGuestItem> {
    let mut list: Vec<BulkGuestItem> = guests
        .iter()
        .filter(|item| !item.template || action.allows_templates())
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        (a.remote.as_deref().unwrap_or(""), a.node.as_str(), a.vmid).cmp(&(
            b.remote.as_deref().unwrap_or(""),
            b.node.as_str(),
            b.vmid,
        ))
    });
    list
}

/// Updates `store` (when `new_items` is `Some`) and its filter, keeping only selected keys that
/// remain visible.
///
/// Clears `selection` before changing data or filter so PWT's `DataTable` resets any remembered
/// header Select All intent before processing the queued `DataChange` messages.
fn update_store_and_prune_selection(
    store: &Store<BulkGuestItem>,
    selection: &Selection,
    new_items: Option<Vec<BulkGuestItem>>,
    filter: CompiledFilter,
) {
    let previous: HashSet<Key> = selection.selected_keys().into_iter().collect();
    if !previous.is_empty() {
        selection.clear();
    }
    if let Some(items) = new_items {
        store.set_data(items);
    }
    store.set_filter(move |item: &BulkGuestItem| filter.matches(item));
    if !previous.is_empty() {
        let kept: HashSet<Key> = store
            .filtered_data()
            .map(|(_pos, node)| node.key())
            .filter(|key| previous.contains(key))
            .collect();
        if !kept.is_empty() {
            selection.bulk_select(kept);
        }
    }
}

fn selected_visible_guests(
    store: &Store<BulkGuestItem>,
    selection: &Selection,
) -> Vec<BulkGuestItem> {
    store
        .filtered_data()
        .filter_map(|(_pos, node)| {
            let item = node.record();
            selection.contains(&item.key).then(|| item.clone())
        })
        .collect()
}

fn default_render_name(item: &BulkGuestItem) -> Html {
    let state = match (item.template, item.status.as_str()) {
        (true, _) => GuestState::Template,
        (false, "running") => GuestState::Running,
        (false, "paused") => GuestState::Paused,
        (false, "stopped") => GuestState::Stopped,
        (false, _) => GuestState::Unknown,
    };
    let icon = match (item.template, item.guest_type) {
        (true, _) => "file-o",
        (false, PveGuestType::Qemu) => "desktop",
        (false, PveGuestType::Lxc) => "cube",
    };
    Row::new()
        .min_width(0)
        .class(AlignItems::Center)
        .gap(2)
        .with_child(Fa::new(icon).fixed_width())
        .with_child(Fa::from(state).fixed_width())
        .with_child(
            Container::new()
                .min_width(0)
                .style("text-overflow", "ellipsis")
                .style("overflow", "hidden")
                .style("white-space", "nowrap")
                .attribute("title", item.name.clone())
                .with_child(item.name.clone()),
        )
        .into()
}

fn build_guest_columns(props: &BulkGuestActionWindow) -> Rc<Vec<DataTableHeader<BulkGuestItem>>> {
    let show_remote =
        props.show_remote && props.fixed_remote.is_none() && !props.action.requires_single_remote();
    let (render_name, render_tags) = (props.render_name.clone(), props.render_tags.clone());
    let text_col = |title: String, width: &'static str, get: fn(&BulkGuestItem) -> &str| {
        DataTableColumn::new(title)
            .width(width)
            .get_property(get)
            .into()
    };

    let mut columns: Vec<DataTableHeader<BulkGuestItem>> = vec![
        DataTableColumn::selection_indicator().into(),
        DataTableColumn::new(tr!("ID"))
            .width("70px")
            .get_property_owned(|item: &BulkGuestItem| item.vmid)
            .into(),
        DataTableColumn::new(tr!("Name"))
            .width("minmax(200px, 3fr)")
            .render(move |item: &BulkGuestItem| match &render_name {
                Some(r) => r.apply(item),
                None => default_render_name(item),
            })
            .sorter(|a: &BulkGuestItem, b: &BulkGuestItem| a.name.cmp(&b.name))
            .into(),
        DataTableColumn::new(tr!("Status"))
            .width("95px")
            .render(|item: &BulkGuestItem| {
                if item.template {
                    tr!("Template")
                } else {
                    guest_status_label(&item.status)
                }
                .into()
            })
            .sorter(|a: &BulkGuestItem, b: &BulkGuestItem| {
                (a.template, a.status.as_str()).cmp(&(b.template, b.status.as_str()))
            })
            .into(),
    ];
    if show_remote {
        columns.push(text_col(tr!("Remote"), "minmax(80px, 130px)", |i| {
            i.remote.as_deref().unwrap_or_default()
        }));
    }
    if props.show_node {
        columns.push(text_col(tr!("Node"), "minmax(80px, 130px)", |i| {
            i.node.as_str()
        }));
    }
    columns.extend([
        text_col(tr!("Pool"), "minmax(70px, 110px)", |i| {
            i.pool.as_deref().unwrap_or_default()
        }),
        DataTableColumn::new(tr!("Type"))
            .width("64px")
            .render(|item: &BulkGuestItem| guest_type_label(item.guest_type).into())
            .sorter(|a: &BulkGuestItem, b: &BulkGuestItem| a.guest_type.cmp(&b.guest_type))
            .into(),
        DataTableColumn::new(tr!("Tags"))
            .width("minmax(110px, 160px)")
            .render(move |item: &BulkGuestItem| match &render_tags {
                Some(r) => r.apply(item),
                None => html! { {item.tags.join(", ")} },
            })
            .into(),
        text_col(tr!("HA Status"), "90px", |i| {
            i.ha_state.as_deref().unwrap_or_default()
        }),
    ]);
    Rc::new(columns)
}

fn has_running_lxc(guests: &[BulkGuestItem]) -> bool {
    guests
        .iter()
        .any(|item| item.guest_type == PveGuestType::Lxc && item.status == "running")
}

fn count_guests_on_node(items: &[BulkGuestItem], remote: Option<&str>, node: &str) -> usize {
    items
        .iter()
        .filter(|item| {
            item.node == node && remote.is_none_or(|r| item.remote.as_deref() == Some(r))
        })
        .count()
}

fn collect_options_from_form(
    action: BulkGuestAction,
    form: &FormContext,
    target_node: Option<String>,
) -> BulkGuestOptions {
    let data = form.get_submit_data();
    let num = |k: &str| data.get(k).and_then(serde_json::Value::as_u64);
    let max_workers = num("max-workers").and_then(|v| u8::try_from(v).ok());
    match action {
        BulkGuestAction::Start | BulkGuestAction::Hibernate => BulkGuestOptions {
            max_workers,
            ..Default::default()
        },
        BulkGuestAction::Shutdown => BulkGuestOptions {
            max_workers,
            force_stop: form.read().get_field_checked("force-stop"),
            timeout: num("timeout").and_then(|v| u16::try_from(v).ok()),
            ..Default::default()
        },
        BulkGuestAction::Migrate => BulkGuestOptions {
            max_workers,
            target_node,
            with_local_disks: form.read().get_field_checked("with-local-disks"),
            online: true,
            ..Default::default()
        },
    }
}

fn confirm_payload(
    pending: &mut Option<BulkGuestSubmit>,
    still_valid: bool,
) -> Option<BulkGuestSubmit> {
    if !still_valid {
        *pending = None;
        return None;
    }
    pending.take()
}

#[derive(Clone, Copy, PartialEq)]
struct SubmitRequirements {
    submitting: bool,
    form_valid: bool,
    has_selected: bool,
    requires_single_remote: bool,
    has_target_selector: bool,
    requires_remote_picker: bool,
    has_remote: bool,
    has_target_node: bool,
}

impl SubmitRequirements {
    fn satisfied(self) -> bool {
        !self.submitting
            && self.form_valid
            && self.has_selected
            && (!self.requires_single_remote
                || (self.has_target_selector
                    && (!self.requires_remote_picker || self.has_remote)
                    && self.has_target_node))
    }
}

#[doc(hidden)]
pub enum Msg {
    SelectionChanged,
    FilterChanged,
    OptionsFormChanged,
    ToggleFilters,
    SelectRemote(Option<AttrValue>),
    RequestSubmit,
    ConfirmSubmit,
    DismissConfirm,
    SubmitResult(Result<(), String>),
}

#[doc(hidden)]
pub struct ProxmoxBulkGuestActionWindow {
    store: Store<BulkGuestItem>,
    selection: Selection,
    columns: Rc<Vec<DataTableHeader<BulkGuestItem>>>,
    metadata: FilterMetadata,
    filter_form: FormContext,
    include_tags_label_id: AttrValue,
    exclude_tags_label_id: AttrValue,
    last_filter: CompiledFilter,
    filters_expanded: bool,
    selected_remote: Option<AttrValue>,
    last_target_node: Option<String>,
    options_form: FormContext,
    pending_confirm: Option<BulkGuestSubmit>,
    submitting: bool,
    submit_error: Option<String>,
    submit_guard: Option<AsyncAbortGuard>,
}

impl ProxmoxBulkGuestActionWindow {
    fn requires_remote_picker(&self, props: &BulkGuestActionWindow) -> bool {
        props.action.requires_single_remote()
            && props.fixed_remote.is_none()
            && self.metadata.remotes.len() > 1
    }

    fn effective_remote(&self, props: &BulkGuestActionWindow) -> Option<AttrValue> {
        if let Some(fixed) = &props.fixed_remote {
            return Some(fixed.clone());
        }
        if !props.action.requires_single_remote() {
            None
        } else if self.metadata.remotes.len() > 1 {
            self.selected_remote.clone()
        } else {
            self.metadata.remotes.first().cloned()
        }
    }

    fn target_node(&self, props: &BulkGuestActionWindow) -> Option<String> {
        if !props.action.requires_single_remote() {
            return None;
        }
        let target = self.options_form.read().get_field_text("target-node");
        (!target.is_empty() && props.source_node.as_deref() != Some(target.as_str()))
            .then_some(target)
    }

    fn sync_scope(&mut self, props: &BulkGuestActionWindow) {
        if !props.action.requires_single_remote() {
            self.selected_remote = None;
            return;
        }
        if let Some(fixed) = &props.fixed_remote {
            self.selected_remote = Some(fixed.clone());
        } else if self.metadata.remotes.len() <= 1 {
            self.selected_remote = self.metadata.remotes.first().cloned();
        } else if self.selected_remote.as_ref().is_some_and(|c| {
            !self
                .metadata
                .remotes
                .iter()
                .any(|r| r.as_str() == c.as_str())
        }) {
            self.selected_remote = None;
            self.last_target_node = None;
            self.options_form.write().reset_field("target-node");
        }
    }

    fn compiled_filter(&self, props: &BulkGuestActionWindow) -> CompiledFilter {
        let required_remote = self
            .requires_remote_picker(props)
            .then(|| self.selected_remote.as_deref().unwrap_or(""));
        let exclude_node = (props.action == BulkGuestAction::Migrate)
            .then(|| self.target_node(props))
            .flatten();
        CompiledFilter::from_form(&self.filter_form, required_remote, exclude_node.as_deref())
    }

    fn apply_filters(&mut self, ctx: &Context<Self>) {
        let compiled = self.compiled_filter(ctx.props());
        self.last_filter = compiled.clone();
        update_store_and_prune_selection(&self.store, &self.selection, None, compiled);
    }

    fn apply_action_filter_defaults(&self, action: BulkGuestAction) {
        let mut guard = self.filter_form.write();
        guard.reset_form();
        let (status, guest_type) = action.default_filters();
        if let Some(status) = status {
            guard.set_field_value("status", serde_json::Value::String(status.to_string()));
        }
        if let Some(guest_type) = guest_type {
            guard.set_field_value(
                "type",
                serde_json::Value::String(guest_type_key(guest_type).to_string()),
            );
        }
    }

    fn has_running_selected_lxc(&self) -> bool {
        self.store.filtered_data().any(|(_pos, node)| {
            let item = node.record();
            self.selection.contains(&item.key)
                && item.guest_type == PveGuestType::Lxc
                && item.status == "running"
        })
    }

    fn can_submit(&self, ctx: &Context<Self>) -> bool {
        let props = ctx.props();
        SubmitRequirements {
            submitting: self.submitting,
            form_valid: self.options_form.read().is_valid(),
            has_selected: !selected_visible_guests(&self.store, &self.selection).is_empty(),
            requires_single_remote: props.action.requires_single_remote(),
            has_target_selector: props.target_node_selector.is_some(),
            requires_remote_picker: self.requires_remote_picker(props),
            has_remote: self.selected_remote.is_some(),
            has_target_node: self.target_node(props).is_some(),
        }
        .satisfied()
    }

    fn collect_options(&self, props: &BulkGuestActionWindow) -> BulkGuestOptions {
        collect_options_from_form(props.action, &self.options_form, self.target_node(props))
    }

    fn build_submit(&self, props: &BulkGuestActionWindow) -> BulkGuestSubmit {
        BulkGuestSubmit {
            action: props.action,
            remote: self.effective_remote(props).map(|r| r.to_string()),
            guests: selected_visible_guests(&self.store, &self.selection),
            options: self.collect_options(props),
        }
    }

    fn dispatch_submit(&mut self, ctx: &Context<Self>, payload: BulkGuestSubmit) {
        let on_submit = ctx.props().on_submit.clone();
        self.pending_confirm = None;
        self.submitting = true;
        self.submit_error = None;
        let link = ctx.link().clone();
        self.submit_guard = Some(AsyncAbortGuard::spawn(async move {
            let res = on_submit
                .apply(payload)
                .await
                .map_err(|err| err.to_string());
            link.send_message(Msg::SubmitResult(res));
        }));
    }

    fn render_options(&self, ctx: &Context<Self>) -> Html {
        let (props, link) = (ctx.props(), ctx.link());
        let max_workers = Number::<u8>::new()
            .name("max-workers")
            .min(1)
            .max(64)
            .submit_empty(false)
            .placeholder(tr!("Default"));
        let mut panel = InputPanel::new()
            .key(format!("options-{:?}", props.action))
            .label_width("max-content")
            .class("pwt-w-100");

        match props.action {
            BulkGuestAction::Start => panel.add_field(tr!("Parallel Jobs"), max_workers),
            BulkGuestAction::Hibernate => {
                panel.add_field(tr!("Parallel Jobs"), max_workers);
                panel.add_large_custom_child(Container::new().class("pwt-font-size-small").with_child(
                    tr!("Hibernating saves the memory of a virtual machine to disk, and starting it again resumes it."),
                ));
            }
            BulkGuestAction::Shutdown => {
                panel.add_field(
                    tr!("Timeout (s)"),
                    Number::<u16>::new()
                        .name("timeout")
                        .min(0)
                        .max(7200)
                        .submit_empty(false)
                        .placeholder("180"),
                );
                panel.add_right_field(tr!("Parallel Jobs"), max_workers);
                panel.add_large_field(
                    false,
                    false,
                    tr!("Force Stop"),
                    Checkbox::new()
                        .name("force-stop")
                        .default(true)
                        .box_label(tr!("Stop guests that do not shut down within the timeout")),
                );
            }
            BulkGuestAction::Migrate => {
                let requires_remote = self.requires_remote_picker(props);
                let target_disabled = requires_remote && self.selected_remote.is_none();
                let active_remote = self.effective_remote(props);
                if requires_remote {
                    panel.add_field(
                        tr!("Remote"),
                        Combobox::new()
                            .key("migrate-remote")
                            .submit(false)
                            .items(Rc::clone(&self.metadata.remotes))
                            .value(self.selected_remote.clone())
                            .required(true)
                            .force_selection(true)
                            .placeholder(tr!("Select remote"))
                            .on_change(link.callback(|v: String| {
                                Msg::SelectRemote((!v.is_empty()).then(|| AttrValue::from(v)))
                            })),
                    );
                }
                if let Some(selector) = &props.target_node_selector {
                    let target = selector.apply(&BulkTargetNodeSelectorArgs {
                        remote: active_remote,
                        source_node: props.source_node.clone(),
                        disabled: target_disabled,
                    });
                    panel.add_custom_child(target);
                }
                panel.add_right_field(tr!("Parallel Jobs"), max_workers);
                panel.add_large_field(
                    false,
                    false,
                    tr!("Local Disks"),
                    Checkbox::new()
                        .name("with-local-disks")
                        .default(true)
                        .box_label(tr!("Allow local disk migration")),
                );
                if self.has_running_selected_lxc() {
                    panel.add_large_custom_child(
                        Row::new()
                            .class(AlignItems::Center)
                            .class(ColorScheme::Warning)
                            .gap(1)
                            .attribute("role", "status")
                            .with_child(Fa::new("exclamation-triangle"))
                            .with_child(tr!(
                                "Running containers will be migrated in restart mode."
                            )),
                    );
                }
            }
        }
        Form::new()
            .class(Flex::None)
            .form_context(self.options_form.clone())
            .onsubmit(link.callback(|event: SubmitEvent| {
                event.prevent_default();
                Msg::RequestSubmit
            }))
            .with_child(panel)
            .into()
    }

    fn add_tag_filter_field(
        &self,
        col: &mut InputPanel,
        label: String,
        label_id: &AttrValue,
        name: &'static str,
        placeholder: String,
        picker_aria_label: String,
    ) {
        let has_value = !self.filter_form.read().get_field_text(name).is_empty();
        // Keep the trigger slot present while empty so focus stays in the input as text changes.
        let field = Field::new()
            .name(name)
            .placeholder(placeholder)
            .with_trigger(
                Trigger::new(if has_value { "fa fa-times" } else { "" })
                    .tip(has_value.then(|| AttrValue::from(tr!("Clear Value"))))
                    .on_activate(has_value.then(|| {
                        let form = self.filter_form.clone();
                        move |_| form.write().set_field_value(name, "".into())
                    })),
                true,
            );

        if self.metadata.tags.is_empty() {
            col.add_field(label, field);
            return;
        }

        let form = self.filter_form.clone();
        let known_tags = Rc::clone(&self.metadata.tags);
        let picker = MenuButton::new("")
            .class(Flex::None)
            .icon_class("fa fa-tags")
            .show_arrow(true)
            .aria_label(picker_aria_label.clone())
            .attribute("title", picker_aria_label)
            .menu_builder(move || {
                let current = form.read().get_field_text(name);
                let selected = split_pve_tags(&current);
                Menu::new().items(known_tags.iter().map(|tag| {
                    let checked = selected
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(tag.as_str()));
                    let form = form.clone();
                    let tag = tag.clone();
                    // Leave MenuCheckbox unnamed so it does not change filter_form.dirty_count().
                    MenuCheckbox::new(tag.clone())
                        .checked(checked)
                        .on_click(move |event: MenuEvent| {
                            event.keep_open(true);
                            let current = form.read().get_field_text(name);
                            let next = toggle_tag_in_list(&current, tag.as_str());
                            form.write().set_field_value(name, next.into());
                        })
                        .into()
                }))
            });

        col.add_custom_child(
            Container::new()
                .key(name)
                .class(FlexDirection::Column)
                .style("overflow", "hidden")
                .min_width(0)
                .with_child(
                    FieldLabel::new(label)
                        .id(label_id.clone())
                        .padding_bottom(PwtSpace::Em(0.3)),
                )
                .with_child(
                    Row::new()
                        .min_width(0)
                        .gap(1)
                        .with_child(
                            field
                                .label_id(label_id.clone())
                                .class(Flex::Fill)
                                .min_width(0),
                        )
                        .with_child(picker),
                ),
        );
    }

    fn render_filters(&self, ctx: &Context<Self>) -> Html {
        let (props, link) = (ctx.props(), ctx.link());
        let dirty_count = self.filter_form.read().dirty_count();
        let header_label = if dirty_count > 0 {
            tr!("Filters ({0})", dirty_count)
        } else {
            tr!("Filters")
        };
        let collapse_button = Button::new(header_label)
            .class("pwt-button-text")
            .icon_class(if self.filters_expanded {
                "fa fa-fw fa-chevron-down"
            } else {
                "fa fa-fw fa-chevron-right"
            })
            .attribute("aria-expanded", self.filters_expanded.to_string())
            .on_activate(link.callback(|_| Msg::ToggleFilters));

        let show_remote = props.show_remote
            && props.fixed_remote.is_none()
            && self.metadata.remotes.len() > 1
            && !props.action.requires_single_remote();
        let scoped_nodes: Rc<Vec<AttrValue>> = if self.requires_remote_picker(props) {
            match self.selected_remote.as_deref() {
                Some(remote) => collect_sorted(
                    self.store
                        .read()
                        .data()
                        .iter()
                        .filter(|item| item.remote.as_deref() == Some(remote))
                        .map(|item| item.node.as_str()),
                ),
                None => Default::default(),
            }
        } else {
            Rc::clone(&self.metadata.nodes)
        };

        let mut statuses = self.metadata.statuses.clone();
        let active_status = self.filter_form.read().get_field_text("status");
        let default_status = props.action.default_filters().0.map(str::to_string);
        for extra in [active_status, default_status.unwrap_or_default()] {
            if !extra.is_empty() && !statuses.contains(&extra) {
                statuses.push(extra);
            }
        }
        statuses.sort();
        let status_pairs: Vec<(String, String)> = statuses
            .into_iter()
            .map(|s| (s.clone(), guest_status_label(&s)))
            .collect();

        let mut cols = [
            InputPanel::new().mobile(true),
            InputPanel::new().mobile(true),
            InputPanel::new().mobile(true),
        ];
        let mut idx = 0usize;
        let mut next_col = || {
            let col = idx % 3;
            idx += 1;
            col
        };

        cols[next_col()].add_field(
            tr!("Name"),
            Field::new().name("name").placeholder(tr!("Any name")),
        );
        cols[next_col()].add_field(
            tr!("Status"),
            Combobox::from_key_value_pairs(status_pairs)
                .name("status")
                .placeholder(tr!("All")),
        );
        cols[next_col()].add_field(
            tr!("Type"),
            Combobox::from_key_value_pairs([
                (guest_type_key(PveGuestType::Qemu), tr!("Virtual Machine")),
                (guest_type_key(PveGuestType::Lxc), tr!("LXC Container")),
            ])
            .name("type")
            .placeholder(tr!("All")),
        );
        for (visible, label, name, items) in [
            (
                show_remote,
                tr!("Remote"),
                "remote",
                Rc::clone(&self.metadata.remotes),
            ),
            (
                props.show_node && scoped_nodes.len() > 1,
                tr!("Node"),
                "node",
                scoped_nodes,
            ),
            (
                !self.metadata.pools.is_empty(),
                tr!("Pool"),
                "pool",
                Rc::clone(&self.metadata.pools),
            ),
            (
                !self.metadata.ha_states.is_empty(),
                tr!("HA Status"),
                "ha",
                Rc::clone(&self.metadata.ha_states),
            ),
        ] {
            if visible {
                cols[next_col()].add_field(
                    label,
                    Combobox::new()
                        .name(name)
                        .items(items)
                        .placeholder(tr!("All")),
                );
            }
        }
        let col_idx = next_col();
        self.add_tag_filter_field(
            &mut cols[col_idx],
            tr!("Include Tags"),
            &self.include_tags_label_id,
            "include-tags",
            tr!("Any tag (e.g. prod; web)"),
            tr!("Select Include Tags"),
        );
        let col_idx = next_col();
        self.add_tag_filter_field(
            &mut cols[col_idx],
            tr!("Exclude Tags"),
            &self.exclude_tags_label_id,
            "exclude-tags",
            tr!("No matching tag"),
            tr!("Select Exclude Tags"),
        );

        let grid = Container::new()
            .class(if self.filters_expanded {
                Display::Grid
            } else {
                Display::None
            })
            .padding(2)
            .class("pwt-gap-2")
            .style("grid-template-columns", "repeat(3, minmax(180px, 1fr))")
            .children(cols.into_iter().map(VNode::from));

        Form::new()
            .class(Flex::None)
            .form_context(self.filter_form.clone())
            .onsubmit(Callback::from(|event: SubmitEvent| {
                event.prevent_default();
            }))
            .with_child(
                Panel::new()
                    .border(false)
                    .class("pwt-w-100")
                    .title(Html::from(collapse_button))
                    .with_tool(ResetButton::new().text(tr!("Clear Filters")))
                    .with_child(grid),
            )
            .into()
    }

    fn render_confirm_dialog(&self, ctx: &Context<Self>) -> Option<VNode> {
        let pending = self.pending_confirm.as_ref()?;
        let count = pending.guests.len();
        let remotes: BTreeSet<&str> = pending
            .guests
            .iter()
            .filter_map(|i| i.remote.as_deref())
            .collect();
        let remote_count = remotes.len();
        let remote_names = remotes.into_iter().collect::<Vec<_>>().join(", ");

        let question = match pending.action {
            BulkGuestAction::Start => unreachable!("Start does not open a confirmation dialog"),
            BulkGuestAction::Shutdown => {
                tr!("Shut down {n} selected guest?" | "Shut down {n} selected guests?" % count)
            }
            BulkGuestAction::Hibernate => tr!("Hibernate {n} selected virtual machine?"
                | "Hibernate {n} selected virtual machines?" % count),
            BulkGuestAction::Migrate => {
                let target = pending.options.target_node.as_deref().unwrap_or_default();
                tr!(
                    "Migrate {n} selected guest to node '{0}'?"
                        | "Migrate {n} selected guests to node '{0}'?" % count,
                    target
                )
            }
        };

        // Each line needs its own element: adjacent text children merge into one flex item.
        let line = |text: String| Container::new().with_child(text);
        let mut body = Column::new().gap(2).with_child(line(question));
        if remote_count == 1 {
            body.add_child(line(tr!("Remote: {0}", remote_names)));
        } else if remote_count > 1 {
            body.add_child(line(tr!("Remotes: {0}", remote_names)));
        }
        if pending.action == BulkGuestAction::Shutdown {
            body.add_child(line(if pending.options.force_stop {
                tr!("Guests still running after the timeout are stopped.")
            } else {
                tr!("Guests still running after the timeout stay running.")
            }));
        } else if pending.action == BulkGuestAction::Migrate && has_running_lxc(&pending.guests) {
            body.add_child(line(tr!(
                "Running containers will be migrated in restart mode."
            )));
        }

        Some(
            ConfirmDialog::default()
                .key("bulk-confirm-dialog")
                .title(pending.action.title())
                .confirm_message(body)
                .on_dismiss(ctx.link().callback(|_| Msg::DismissConfirm))
                .on_confirm(ctx.link().callback(|_| Msg::ConfirmSubmit))
                .into(),
        )
    }
}

impl Component for ProxmoxBulkGuestActionWindow {
    type Message = Msg;
    type Properties = BulkGuestActionWindow;

    fn create(ctx: &Context<Self>) -> Self {
        let props = ctx.props();
        let items = eligible_items(props.action, &props.guests);
        let metadata = FilterMetadata::from_items(&items);
        let store = Store::with_extract_key(|item: &BulkGuestItem| item.key.clone());
        store.set_data(items);

        let selection = Selection::new()
            .multiselect(true)
            .on_select(ctx.link().callback(|_| Msg::SelectionChanged));
        let filter_form = FormContext::new().on_change(ctx.link().callback(|_| Msg::FilterChanged));
        let options_form =
            FormContext::new().on_change(ctx.link().callback(|_| Msg::OptionsFormChanged));

        let mut me = Self {
            store,
            selection,
            columns: build_guest_columns(props),
            metadata,
            filter_form,
            include_tags_label_id: AttrValue::from(get_unique_element_id()),
            exclude_tags_label_id: AttrValue::from(get_unique_element_id()),
            last_filter: CompiledFilter::default(),
            filters_expanded: true,
            selected_remote: None,
            last_target_node: None,
            options_form,
            pending_confirm: None,
            submitting: false,
            submit_error: None,
            submit_guard: None,
        };
        me.sync_scope(props);
        let required_remote = me
            .requires_remote_picker(props)
            .then(|| me.selected_remote.as_deref().unwrap_or(""));
        let initial = CompiledFilter::for_action(props.action, required_remote, None);
        me.last_filter = initial.clone();
        update_store_and_prune_selection(&me.store, &me.selection, None, initial);
        me
    }

    fn rendered(&mut self, ctx: &Context<Self>, first_render: bool) {
        if first_render {
            self.apply_action_filter_defaults(ctx.props().action);
        }
    }

    fn update(&mut self, ctx: &Context<Self>, msg: Self::Message) -> bool {
        let props = ctx.props();
        match msg {
            Msg::SelectionChanged => self.pending_confirm = None,
            Msg::FilterChanged => {
                let compiled = self.compiled_filter(props);
                if compiled != self.last_filter {
                    self.pending_confirm = None;
                    self.last_filter = compiled.clone();
                    update_store_and_prune_selection(&self.store, &self.selection, None, compiled);
                }
            }
            Msg::OptionsFormChanged => {
                self.pending_confirm = None;
                if props.action == BulkGuestAction::Migrate {
                    let target = self.target_node(props);
                    if target != self.last_target_node {
                        self.last_target_node = target;
                        self.apply_filters(ctx);
                    }
                }
            }
            Msg::ToggleFilters => self.filters_expanded = !self.filters_expanded,
            Msg::SelectRemote(remote) => {
                self.pending_confirm = None;
                self.selected_remote = remote;
                self.last_target_node = None;
                self.options_form.write().reset_field("target-node");
                self.filter_form.write().reset_field("node");
                self.apply_filters(ctx);
            }
            Msg::RequestSubmit => {
                if !self.can_submit(ctx) {
                    return false;
                }
                self.submit_error = None;
                let payload = self.build_submit(props);
                if props.action.needs_confirm() {
                    self.pending_confirm = Some(payload);
                } else {
                    self.dispatch_submit(ctx, payload);
                }
            }
            Msg::ConfirmSubmit => {
                let valid = self.can_submit(ctx);
                if let Some(payload) = confirm_payload(&mut self.pending_confirm, valid) {
                    self.dispatch_submit(ctx, payload);
                }
            }
            Msg::DismissConfirm => self.pending_confirm = None,
            Msg::SubmitResult(res) => {
                self.submitting = false;
                self.submit_guard = None;
                self.submit_error = res.err();
            }
        }
        true
    }

    fn changed(&mut self, ctx: &Context<Self>, old_props: &Self::Properties) -> bool {
        let props = ctx.props();
        if props.guests != old_props.guests {
            let items = eligible_items(props.action, &props.guests);
            self.metadata = FilterMetadata::from_items(&items);
            self.sync_scope(props);
            self.pending_confirm = None;
            let compiled = self.compiled_filter(props);
            self.last_filter = compiled.clone();
            update_store_and_prune_selection(&self.store, &self.selection, Some(items), compiled);
        }
        true
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let (props, link) = (ctx.props(), ctx.link());
        let visible_count = self.store.filtered_data_len();
        let selected_count = selected_visible_guests(&self.store, &self.selection).len();
        let grid_notice = if self.store.data_len() == 0 {
            Some(tr!("There are no guests available for this action."))
        } else if self.requires_remote_picker(props) && self.selected_remote.is_none() {
            Some(tr!("Select a remote above to list guests for migration."))
        } else if visible_count == 0 {
            Some(tr!("No guests match the current filters."))
        } else {
            None
        };

        let grid_area = Column::new()
            .class(Flex::Fill)
            .class(Overflow::Hidden)
            .min_height(0)
            .with_child(
                DataTable::new(Rc::clone(&self.columns), self.store.clone())
                    .selection(self.selection.clone())
                    .multiselect_mode(MultiSelectMode::Simple)
                    .virtual_scroll(true)
                    .striped(true)
                    .hover(true)
                    .class(FlexFit)
                    .min_height(80),
            )
            .with_optional_child(grid_notice.map(|text| {
                Row::new()
                    .class(JustifyContent::Center)
                    .padding(2)
                    .with_child(text)
            }));

        let on_close = props.on_close.clone();
        let footer = Row::new()
            .class(Flex::None)
            .class(AlignItems::Center)
            .class(JustifyContent::SpaceBetween)
            .gap(2)
            .with_child(
                Container::new()
                    .attribute("role", "status")
                    .attribute("aria-live", "polite")
                    .with_child(tr!("{0} of {1} selected", selected_count, visible_count)),
            )
            .with_child(
                Row::new()
                    .gap(2)
                    .with_child(
                        Button::new(tr!("Cancel"))
                            .disabled(self.submitting)
                            .on_activate(move |_| {
                                if let Some(cb) = &on_close {
                                    cb.emit(());
                                }
                            }),
                    )
                    .with_child(
                        Button::new(props.action.label())
                            .class(ColorScheme::Primary)
                            .disabled(!self.can_submit(ctx))
                            .on_activate(link.callback(|_| Msg::RequestSubmit)),
                    ),
            );

        let target_hidden_notice = (props.action == BulkGuestAction::Migrate)
            .then(|| {
                let target = self.target_node(props)?;
                let remote = self.effective_remote(props);
                let hidden =
                    count_guests_on_node(self.store.read().data(), remote.as_deref(), &target);
                (hidden > 0).then(|| {
                    Container::new()
                        .class("pwt-font-size-small")
                        .attribute("role", "status")
                        .with_child(tr!(
                            "{n} guest on target node '{0}' is not listed."
                                | "{n} guests on target node '{0}' are not listed." % hidden,
                            target
                        ))
                })
            })
            .flatten();

        let body = Mask::new(
            Column::new()
                .class(Flex::Fill)
                .class(Overflow::Hidden)
                .min_height(0)
                .padding(3)
                .gap(2)
                .with_child(self.render_options(ctx))
                .with_child(self.render_filters(ctx))
                .with_optional_child(target_hidden_notice)
                .with_child(grid_area)
                .with_optional_child(self.submit_error.as_deref().map(error_message))
                .with_child(footer),
        )
        .class(Flex::Fill)
        .class(Overflow::Hidden)
        .min_height(0)
        .visible(self.submitting)
        .text(tr!("Submitting..."));

        let block_close = self.submitting || self.pending_confirm.is_some();
        let on_close = props.on_close.clone();
        let dialog = Dialog::new(props.action.title())
            .key("bulk-main-dialog")
            .resizable(true)
            .width("min(1400px, 80vw)")
            .height("min(900px, 82vh)")
            .min_width("min(720px, 95vw)")
            .min_height("min(560px, 90vh)")
            .max_width("95vw")
            .max_height("90vh")
            .before_close(Callback::from(move |()| !block_close))
            .on_close(move |()| {
                if let Some(cb) = &on_close {
                    cb.emit(());
                }
            })
            .with_child(body);

        let mut nodes = vec![VNode::from(dialog)];
        if let Some(confirm) = self.render_confirm_dialog(ctx) {
            nodes.push(confirm);
        }
        VList::with_children(nodes, None).into()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    use pwt::state::DataStore;

    use super::*;

    fn guest(vmid: u32, name: &str, node: &str, status: &str) -> BulkGuestItem {
        BulkGuestItem {
            key: Key::from(format!("r1/{node}/{vmid}")),
            vmid,
            name: name.to_string(),
            guest_type: PveGuestType::Qemu,
            status: status.to_string(),
            template: false,
            remote: Some("r1".into()),
            node: node.to_string(),
            pool: None,
            tags: Vec::new(),
            ha_state: None,
        }
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum QueuedEvent {
        DataChange,
        SelectionChange,
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum Status {
        Nothing,
        Some,
        All,
    }

    /// Faithful FIFO replay of `PwtDataTable`'s queued `DataChange` / `SelectionChange` handling
    /// against `Store::add_listener` and `Selection::add_listener`.
    struct QueuedTableSelectionHarness {
        store: Store<BulkGuestItem>,
        selection: Selection,
        status: Status,
        queue: Rc<RefCell<VecDeque<QueuedEvent>>>,
        _store_obs: pwt::state::StoreObserver<BulkGuestItem>,
        _sel_obs: pwt::state::SelectionObserver,
    }

    impl QueuedTableSelectionHarness {
        fn new(store: Store<BulkGuestItem>, selection: Selection) -> Self {
            let queue = Rc::new(RefCell::new(VecDeque::new()));
            let q1 = Rc::clone(&queue);
            let _store_obs = store.add_listener(move |_| {
                q1.borrow_mut().push_back(QueuedEvent::DataChange);
            });
            let q2 = Rc::clone(&queue);
            let _sel_obs = selection.add_listener(move |_| {
                q2.borrow_mut().push_back(QueuedEvent::SelectionChange);
            });
            Self {
                store,
                selection,
                status: Status::Nothing,
                queue,
                _store_obs,
                _sel_obs,
            }
        }

        fn header_select_all(&mut self) {
            self.select_all();
            self.drain();
        }

        fn select_all(&mut self) {
            let count = self.store.filtered_data_len();
            let mut selection = self.selection.write();
            let mut keys = HashSet::new();
            for pos in 0..count {
                if let Some(key) = self.store.lookup_filtered_record_key(pos) {
                    keys.insert(key);
                }
            }
            selection.bulk_select(keys);
            self.status = Status::All;
        }

        fn cleanup_selection(&self) {
            let mut selection = self.selection.write();
            let mut keys = HashSet::new();
            for (_pos, node) in self.store.filtered_data() {
                let key = node.key();
                if selection.contains(&key) {
                    keys.insert(key);
                }
            }
            selection.bulk_select(keys);
        }

        fn update_selection_status(&mut self) {
            let record_count = self.store.filtered_data_len();
            if record_count == 0 {
                self.status = Status::Nothing;
                return;
            }
            let selection_len = self.selection.len();
            self.status = if record_count == selection_len {
                Status::All
            } else if selection_len > 0 {
                Status::Some
            } else {
                Status::Nothing
            };
        }

        fn drain(&mut self) {
            loop {
                let ev = self.queue.borrow_mut().pop_front();
                let Some(ev) = ev else {
                    break;
                };
                match ev {
                    QueuedEvent::SelectionChange => self.update_selection_status(),
                    QueuedEvent::DataChange => {
                        if self.status == Status::All {
                            self.select_all();
                        } else {
                            self.cleanup_selection();
                        }
                        self.update_selection_status();
                    }
                }
            }
        }
    }

    fn selected_vmids(store: &Store<BulkGuestItem>, selection: &Selection) -> Vec<u32> {
        selected_visible_guests(store, selection)
            .into_iter()
            .map(|g| g.vmid)
            .collect()
    }

    #[test]
    fn header_select_all_does_not_extend_on_guest_refresh_or_filter_widen() {
        let store = Store::with_extract_key(|item: &BulkGuestItem| item.key.clone());
        let selection = Selection::new().multiselect(true);
        let g100 = guest(100, "vm-100", "n1", "stopped");
        let g101 = guest(101, "vm-101", "n1", "stopped");
        let g102 = guest(102, "vm-102", "n1", "stopped");
        store.set_data(vec![g100.clone(), g101.clone()]);

        let mut harness = QueuedTableSelectionHarness::new(store.clone(), selection.clone());
        harness.header_select_all();
        assert_eq!(selected_vmids(&store, &selection), vec![100, 101]);

        // Refresh adds guest 102 after header Select All: must not select 102.
        update_store_and_prune_selection(
            &store,
            &selection,
            Some(vec![g100.clone(), g101.clone(), g102.clone()]),
            CompiledFilter::default(),
        );
        harness.drain();
        assert_eq!(selected_vmids(&store, &selection), vec![100, 101]);
        assert!(!selection.contains(&g102.key));

        // Re-select all ([100, 101, 102]), then replace guests with [102, 103]: only surviving 102 stays selected.
        let g103 = guest(103, "vm-103", "n1", "stopped");
        harness.header_select_all();
        update_store_and_prune_selection(
            &store,
            &selection,
            Some(vec![g102.clone(), g103.clone()]),
            CompiledFilter::default(),
        );
        harness.drain();
        assert_eq!(selected_vmids(&store, &selection), vec![102]);
        assert!(!selection.contains(&g103.key));

        // Replace remaining [102, 103] with disjoint [104]: selection clears cleanly.
        let g104 = guest(104, "vm-104", "n1", "stopped");
        update_store_and_prune_selection(
            &store,
            &selection,
            Some(vec![g104]),
            CompiledFilter::default(),
        );
        harness.drain();
        assert_eq!(selected_vmids(&store, &selection), Vec::<u32>::new());

        // Header Select All under a filter, then widen filter to reveal running guest 102.
        let r102 = guest(102, "vm-102", "n1", "running");
        update_store_and_prune_selection(
            &store,
            &selection,
            Some(vec![g100.clone(), g101.clone(), r102.clone()]),
            CompiledFilter::for_action(BulkGuestAction::Start, None, None),
        );
        harness.drain();
        harness.header_select_all();
        assert_eq!(selected_vmids(&store, &selection), vec![100, 101]);

        update_store_and_prune_selection(&store, &selection, None, CompiledFilter::default());
        harness.drain();
        assert_eq!(selected_vmids(&store, &selection), vec![100, 101]);
        assert!(!selection.contains(&r102.key));
    }

    #[test]
    fn selection_prunes_hidden_guests_and_does_not_auto_select_on_widen() {
        let store = Store::with_extract_key(|item: &BulkGuestItem| item.key.clone());
        let a = guest(100, "alpha", "n1", "stopped");
        let b = guest(101, "bravo", "n1", "stopped");
        let c = BulkGuestItem {
            guest_type: PveGuestType::Lxc,
            ..guest(102, "alpha-db", "n1", "stopped")
        };
        let d = guest(103, "delta", "n2", "stopped");
        store.set_data(vec![a.clone(), b.clone(), c.clone(), d.clone()]);

        let selection = Selection::new().multiselect(true);
        selection.bulk_select(HashSet::from([a.key.clone(), b.key.clone(), c.key.clone()]));

        update_store_and_prune_selection(
            &store,
            &selection,
            None,
            CompiledFilter {
                name_lower: "alpha".into(),
                ..Default::default()
            },
        );
        assert_eq!(selected_vmids(&store, &selection), vec![100, 102]);
        assert!(!selection.contains(&b.key));

        update_store_and_prune_selection(&store, &selection, None, CompiledFilter::default());
        assert_eq!(store.filtered_data_len(), 4);
        assert!(!selection.contains(&b.key) && !selection.contains(&d.key));
    }

    #[test]
    fn tag_splitting_and_pve_matching_semantics() {
        assert_eq!(split_pve_tags(""), Vec::<String>::new());
        assert_eq!(split_pve_tags(" ; , "), Vec::<String>::new());
        assert_eq!(
            split_pve_tags("prod;web, tier-1  db"),
            vec!["prod", "web", "tier-1", "db"]
        );

        let tagged = |vmid: u32, tags: &[&str]| BulkGuestItem {
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            ..guest(vmid, "g", "n1", "running")
        };
        let compiled = CompiledFilter {
            include_tags: split_pve_tags("WEB; db"),
            exclude_tags: split_pve_tags("Canary, other"),
            ..Default::default()
        };
        assert!(compiled.matches(&tagged(100, &["Prod", "web"])));
        assert!(compiled.matches(&tagged(101, &["db"])));
        assert!(!compiled.matches(&tagged(102, &["web", "canary"])));
        assert!(!compiled.matches(&tagged(103, &[])));
    }

    #[test]
    fn templates_defaults_and_migrate_remote_and_node_scope() {
        let vm = guest(100, "vm", "n1", "stopped");
        let ct = BulkGuestItem {
            guest_type: PveGuestType::Lxc,
            ..guest(101, "ct", "n1", "running")
        };
        let tpl = BulkGuestItem {
            template: true,
            ..guest(900, "tpl", "n2", "stopped")
        };
        let r2 = BulkGuestItem {
            key: Key::from("r2/n3/200"),
            remote: Some("r2".into()),
            ..guest(200, "vm2", "n3", "running")
        };
        let all = [vm.clone(), ct.clone(), tpl.clone(), r2.clone()];

        assert_eq!(eligible_items(BulkGuestAction::Start, &all).len(), 3);
        assert_eq!(eligible_items(BulkGuestAction::Shutdown, &all).len(), 3);
        assert_eq!(eligible_items(BulkGuestAction::Hibernate, &all).len(), 3);
        assert_eq!(eligible_items(BulkGuestAction::Migrate, &all).len(), 4);

        let f_start = CompiledFilter::for_action(BulkGuestAction::Start, None, None);
        assert!(f_start.matches(&vm) && !f_start.matches(&ct));

        let f_hib = CompiledFilter::for_action(BulkGuestAction::Hibernate, None, None);
        assert!(!f_hib.matches(&ct) && f_hib.matches(&r2));

        let mig_n2 = CompiledFilter::for_action(BulkGuestAction::Migrate, Some("r1"), Some("n2"));
        assert!(mig_n2.matches(&vm) && mig_n2.matches(&ct) && !mig_n2.matches(&tpl));

        let mig_n1 = CompiledFilter::for_action(BulkGuestAction::Migrate, Some("r1"), Some("n1"));
        assert!(!mig_n1.matches(&vm) && mig_n1.matches(&tpl) && !mig_n1.matches(&r2));
    }

    #[test]
    fn confirmation_policy_and_submit_requirements() {
        assert!(!BulkGuestAction::Start.needs_confirm());
        assert!(BulkGuestAction::Shutdown.needs_confirm());
        assert!(BulkGuestAction::Hibernate.needs_confirm());
        assert!(BulkGuestAction::Migrate.needs_confirm());

        let base_power = SubmitRequirements {
            submitting: false,
            form_valid: true,
            has_selected: true,
            requires_single_remote: false,
            has_target_selector: false,
            requires_remote_picker: false,
            has_remote: false,
            has_target_node: false,
        };
        assert!(base_power.satisfied());
        assert!(!SubmitRequirements {
            submitting: true,
            ..base_power
        }
        .satisfied());
        assert!(!SubmitRequirements {
            form_valid: false,
            ..base_power
        }
        .satisfied());
        assert!(!SubmitRequirements {
            has_selected: false,
            ..base_power
        }
        .satisfied());

        let base_migrate = SubmitRequirements {
            requires_single_remote: true,
            has_target_selector: true,
            requires_remote_picker: true,
            has_remote: true,
            has_target_node: true,
            ..base_power
        };
        assert!(base_migrate.satisfied());
        assert!(!SubmitRequirements {
            has_target_selector: false,
            ..base_migrate
        }
        .satisfied());
        assert!(!SubmitRequirements {
            has_remote: false,
            ..base_migrate
        }
        .satisfied());
        assert!(!SubmitRequirements {
            has_target_node: false,
            ..base_migrate
        }
        .satisfied());
    }

    #[test]
    fn confirmed_submit_uses_options_captured_at_request_submit() {
        let form = FormContext::new();
        let opts = || pwt::widget::form::FieldOptions {
            submit: true,
            submit_empty: false,
            required: false,
            disabled: false,
        };
        let _h_timeout = form.register_field(
            "timeout",
            serde_json::json!(60),
            serde_json::Value::Null,
            false,
            None,
            opts(),
            false,
        );
        let _h_workers = form.register_field(
            "max-workers",
            serde_json::json!(2),
            serde_json::Value::Null,
            false,
            None,
            opts(),
            false,
        );
        let _h_force = form.register_field(
            "force-stop",
            serde_json::json!(false),
            serde_json::json!(true),
            false,
            None,
            opts(),
            false,
        );

        let captured = BulkGuestSubmit {
            action: BulkGuestAction::Shutdown,
            remote: None,
            guests: vec![guest(101, "ct-101", "n1", "running")],
            options: collect_options_from_form(BulkGuestAction::Shutdown, &form, None),
        };
        assert_eq!(captured.options.timeout, Some(60));
        assert_eq!(captured.options.max_workers, Some(2));
        assert!(!captured.options.force_stop);

        // Even if the form resets to defaults before ConfirmSubmit runs, the confirmed
        // submission keeps the exact options captured at RequestSubmit.
        let mut pending = Some(captured.clone());
        form.write().reset_form();
        assert_eq!(confirm_payload(&mut pending, false), None);
        assert!(pending.is_none());

        pending = Some(captured.clone());
        let confirmed = confirm_payload(&mut pending, true).unwrap();
        assert_eq!(confirmed, captured);
        assert!(pending.is_none());

        // Migrate options (including target-node and with-local-disks) capture accurately too.
        let _h_disks = form.register_field(
            "with-local-disks",
            serde_json::json!(false),
            serde_json::json!(true),
            false,
            None,
            opts(),
            false,
        );
        let mig = collect_options_from_form(BulkGuestAction::Migrate, &form, Some("n2".into()));
        assert_eq!(mig.target_node.as_deref(), Some("n2"));
        assert!(!mig.with_local_disks);
        assert!(mig.online);
    }

    #[test]
    fn live_tag_filtering_prunes_and_clears_selection() {
        let store = Store::with_extract_key(|item: &BulkGuestItem| item.key.clone());
        let g100 = BulkGuestItem {
            tags: vec!["web".into()],
            ..guest(100, "vm-web", "n1", "running")
        };
        let g101 = BulkGuestItem {
            tags: vec!["db".into()],
            ..guest(101, "vm-db", "n1", "running")
        };
        let g102 = BulkGuestItem {
            tags: vec!["webapp".into()],
            ..guest(102, "vm-webapp", "n1", "running")
        };
        store.set_data(vec![g100.clone(), g101.clone(), g102.clone()]);

        let selection = Selection::new().multiselect(true);
        selection.bulk_select(HashSet::from([g100.key.clone(), g101.key.clone()]));

        let form = FormContext::new();
        let opts = || pwt::widget::form::FieldOptions {
            submit: true,
            submit_empty: false,
            required: false,
            disabled: false,
        };
        let _h_inc = form.register_field(
            "include-tags",
            serde_json::json!("WEB"),
            serde_json::Value::Null,
            false,
            None,
            opts(),
            false,
        );
        let _h_exc = form.register_field(
            "exclude-tags",
            serde_json::json!(""),
            serde_json::Value::Null,
            false,
            None,
            opts(),
            false,
        );

        let last_filter = CompiledFilter::from_form(&form, None, None);
        update_store_and_prune_selection(&store, &selection, None, last_filter.clone());
        assert_eq!(
            store
                .filtered_data()
                .map(|(_pos, n)| n.record().vmid)
                .collect::<Vec<_>>(),
            vec![100]
        );
        assert_eq!(selected_vmids(&store, &selection), vec![100]);

        // Clearing include-tags widens immediately without re-selecting previously pruned 101.
        form.write()
            .set_field_value("include-tags", serde_json::json!(""));
        let widened = CompiledFilter::from_form(&form, None, None);
        assert_ne!(widened, last_filter);
        update_store_and_prune_selection(&store, &selection, None, widened);
        assert_eq!(store.filtered_data_len(), 3);
        assert_eq!(selected_vmids(&store, &selection), vec![100]);
    }

    #[test]
    fn toggle_tag_in_list_and_metadata_collection() {
        assert_eq!(toggle_tag_in_list("", "prod"), "prod");
        assert_eq!(toggle_tag_in_list("prod", "web"), "prod; web");
        assert_eq!(toggle_tag_in_list("prod; web", "prod"), "web");
        assert_eq!(toggle_tag_in_list("prod; web", "WEB"), "prod");
        assert_eq!(toggle_tag_in_list("prod", "PROD"), "");
        assert_eq!(toggle_tag_in_list("prod, web db", "web"), "prod; db");
        assert_eq!(toggle_tag_in_list("prod", ""), "prod");

        let g1 = BulkGuestItem {
            tags: vec!["web".into(), "prod".into()],
            ..guest(100, "vm-100", "n1", "running")
        };
        let g2 = BulkGuestItem {
            tags: vec!["db".into(), "prod".into(), "".into()],
            ..guest(101, "vm-101", "n1", "running")
        };
        let metadata = FilterMetadata::from_items(&[g1, g2]);
        let collected: Vec<&str> = metadata.tags.iter().map(AttrValue::as_str).collect();
        assert_eq!(collected, vec!["db", "prod", "web"]);
    }

    #[test]
    fn hidden_target_node_guest_count() {
        let items = [
            guest(100, "vm-100", "n1", "stopped"),
            guest(101, "vm-101", "n1", "running"),
            guest(102, "vm-102", "n2", "stopped"),
            BulkGuestItem {
                key: Key::from("r2/n1/200"),
                remote: Some("r2".into()),
                ..guest(200, "vm-200", "n1", "stopped")
            },
        ];
        assert_eq!(count_guests_on_node(&items, Some("r1"), "n1"), 2);
        assert_eq!(count_guests_on_node(&items, Some("r1"), "n2"), 1);
        assert_eq!(count_guests_on_node(&items, Some("r1"), "n3"), 0);
        assert_eq!(count_guests_on_node(&items, Some("r2"), "n1"), 1);
        assert_eq!(count_guests_on_node(&items, None, "n1"), 3);
    }
}
