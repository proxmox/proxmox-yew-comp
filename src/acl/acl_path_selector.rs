use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use serde_json::Value;

use yew::html::IntoPropValue;
use yew::virtual_dom::Key;

use pwt::prelude::*;
use pwt::props::{IntoTextFilterFn, TextFilterFn};
use pwt::state::Store;
use pwt::widget::data_table::{DataTable, DataTableColumn};
use pwt::widget::form::{Selector, SelectorRenderArgs};
use pwt::widget::GridPicker;
use pwt::AsyncAbortGuard;

use pwt_macros::{builder, widget};

/// A grantable ACL path and its human-readable picker label.
#[derive(Clone, PartialEq)]
pub struct AclPathCandidate {
    /// Unique path used as the field value.
    pub path: AttrValue,
    /// Display name, such as a breadcrumb, used only in the picker.
    pub label: AttrValue,
}

impl AclPathCandidate {
    fn text_filter() -> TextFilterFn<Self> {
        let cache = RefCell::new((String::new(), String::new()));
        TextFilterFn::new(move |item: &Self, query: &str| {
            let mut cached = cache.borrow_mut();
            if cached.0 != query {
                *cached = (query.to_owned(), query.to_lowercase());
            }
            item.label.to_lowercase().contains(&cached.1)
                || item.path.to_lowercase().contains(&cached.1)
        })
    }
}

/// Selector for ACL paths, offering the paths on which permissions can be granted.
///
/// By default the candidates are the object keys of the permissions listing endpoint. The field
/// stays editable, so a path missing from the listing, or one that could not be loaded, can
/// still be entered by hand.
#[widget(comp=ProxmoxAclPathSelector, @input, @element)]
#[derive(Clone, PartialEq, Properties)]
#[builder]
pub struct AclPathSelector {
    /// Endpoint returning the grantable paths as object keys.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or(AttrValue::Static("/access/permissions"))]
    pub permissions_api_endpoint: AttrValue,

    /// Use these candidates in the supplied order instead of loading the endpoint, even if empty.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub candidates: Option<Rc<Vec<AclPathCandidate>>>,

    /// Picker search predicate. Defaults to a case-insensitive substring match on path or label.
    #[builder_cb(IntoTextFilterFn, into_text_filter_fn, AclPathCandidate)]
    #[prop_or_default]
    pub filter: Option<TextFilterFn<AclPathCandidate>>,

    /// Initial editable path, which need not appear in the candidates.
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    pub default_path: Option<AttrValue>,
}

impl AclPathSelector {
    /// Creates a new instance.
    pub fn new() -> Self {
        yew::props!(Self {})
    }
}

impl Default for AclPathSelector {
    fn default() -> Self {
        Self::new()
    }
}

#[doc(hidden)]
pub struct ProxmoxAclPathSelector {
    store: Store<AclPathCandidate>,
    load: Option<AsyncAbortGuard>,
}

impl ProxmoxAclPathSelector {
    fn set_source(&mut self, props: &AclPathSelector) {
        self.load = None;
        if let Some(candidates) = &props.candidates {
            let mut seen = HashSet::new();
            self.store.set_data(
                candidates
                    .iter()
                    .filter(|c| seen.insert(c.path.as_str()))
                    .cloned()
                    .collect(),
            );
            return;
        }

        self.store.clear();
        let endpoint = props.permissions_api_endpoint.clone();
        let store = self.store.clone();
        self.load = Some(AsyncAbortGuard::spawn(async move {
            let mut paths: Vec<String> =
                match crate::http_get::<Value>(endpoint.as_str(), None).await {
                    Ok(Value::Object(map)) => map.into_iter().map(|(path, _)| path).collect(),
                    Ok(_) => return,
                    Err(err) => {
                        log::error!("loading ACL paths from {endpoint} failed: {err}");
                        return;
                    }
                };
            paths.sort();
            store.set_data(
                paths
                    .into_iter()
                    .map(|path| {
                        let path = AttrValue::from(path);
                        AclPathCandidate {
                            label: path.clone(),
                            path,
                        }
                    })
                    .collect(),
            );
        }));
    }
}

impl Component for ProxmoxAclPathSelector {
    type Message = ();
    type Properties = AclPathSelector;

    fn create(ctx: &Context<Self>) -> Self {
        let mut me = Self {
            store: Store::with_extract_key(|item: &AclPathCandidate| Key::from(item.path.as_str())),
            load: None,
        };
        me.set_source(ctx.props());
        me
    }

    fn changed(&mut self, ctx: &Context<Self>, old: &Self::Properties) -> bool {
        let props = ctx.props();
        if props.candidates != old.candidates
            || (props.candidates.is_none()
                && props.permissions_api_endpoint != old.permissions_api_endpoint)
        {
            self.set_source(props);
        }
        true
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let props = ctx.props();
        let show_filter = props.candidates.as_ref().map(|c| !c.is_empty());
        let filter = props
            .filter
            .clone()
            .unwrap_or_else(AclPathCandidate::text_filter);
        Selector::new(
            self.store.clone(),
            move |args: &SelectorRenderArgs<Store<AclPathCandidate>>| {
                let column = Rc::new(vec![DataTableColumn::new("Path")
                    .show_menu(false)
                    .render(|v: &AclPathCandidate| {
                        let title =
                            (v.label != v.path).then(|| format!("{} ({})", v.label, v.path));
                        html! { <span {title}>{&v.label}</span> }
                    })
                    .into()]);

                let table = DataTable::new(column, args.store.clone())
                    .striped(true)
                    .borderless(true)
                    .bordered(false)
                    .show_header(false);

                GridPicker::new(table)
                    .show_filter(show_filter)
                    .filter_below(args.controller.dropup())
                    .filter(filter.clone())
                    .selection(args.selection.clone())
                    .on_select(args.controller.on_select_callback())
                    .into()
            },
        )
        .with_std_props(&props.std_props)
        .with_input_props(&props.input_props)
        .default(props.default_path.clone())
        .editable(true)
        .into()
    }
}
