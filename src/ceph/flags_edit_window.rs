use std::rc::Rc;

use anyhow::Error;
use serde_json::{Map, Value};

use yew::html::{IntoEventCallback, IntoPropValue};
use yew::virtual_dom::{VComp, VNode};

use pwt::css::AlignItems;
use pwt::prelude::*;
use pwt::props::{IntoSubmitCallback, SubmitCallback};
use pwt::widget::form::{Checkbox, FormContext};
use pwt::widget::{Column, Container, Row};

use pwt_macros::builder;

use proxmox_client::ApiResponseData;
use pve_api_types::{CephFlagInfo, CephFlagInfoName, SetCephFlags};

use crate::{ApiLoadCallback, EditWindow, IntoApiLoadCallback};

/// Whether the API accepts changing this flag. A flag added by a newer Ceph release is returned in
/// the listing as an unknown enum variant and cannot be submitted back through `SetCephFlags`.
fn settable(flag: &CephFlagInfo) -> bool {
    !matches!(flag.name, CephFlagInfoName::UnknownEnumValue(_))
}

/// Collect only the flags whose checkbox differs from the loaded state so concurrent changes to
/// other flags are not overwritten on submit.
fn changed_flags(form_ctx: &FormContext, flags: &[String]) -> Result<Value, Error> {
    let data = form_ctx.get_submit_data();
    let form = form_ctx.read();
    let changes: Map<String, Value> = flags
        .iter()
        .filter(|name| form.is_field_dirty(name.to_string()).unwrap_or(false))
        .map(|name| (name.clone(), data[name].as_bool().unwrap_or(false).into()))
        .collect();
    let value = Value::Object(changes);
    let _: SetCephFlags = serde_json::from_value(value.clone())?;
    Ok(value)
}

/// Modal window to toggle global Ceph OSD flags ("Manage Global OSD Flags").
#[derive(Clone, PartialEq, Properties)]
#[builder]
pub struct CephFlagsEditWindow {
    /// Endpoint to load the flags from and, when `on_submit` is unset, submit changes to.
    #[prop_or("/cluster/ceph/flags".into())]
    #[builder(IntoPropValue, into_prop_value)]
    pub url: AttrValue,

    /// Custom loader overriding `GET <url>`.
    #[builder_cb(IntoApiLoadCallback, into_api_load_callback, Vec<CephFlagInfo>)]
    #[prop_or_default]
    pub loader: Option<ApiLoadCallback<Vec<CephFlagInfo>>>,

    /// Callback submitting only the changed flags as a JSON object; defaults to `PUT <url>`.
    #[builder_cb(IntoSubmitCallback, into_submit_callback, Value)]
    #[prop_or_default]
    pub on_submit: Option<SubmitCallback<Value>>,

    /// Optional explanatory line shown above the flag checkboxes.
    #[prop_or_default]
    #[builder(IntoPropValue, into_prop_value)]
    pub hint: Option<AttrValue>,

    /// Close/Abort callback.
    #[builder_cb(IntoEventCallback, into_event_callback, ())]
    #[prop_or_default]
    pub on_close: Option<Callback<()>>,

    /// Done callback, called after Close, Abort or Submit.
    #[builder_cb(IntoEventCallback, into_event_callback, ())]
    #[prop_or_default]
    pub on_done: Option<Callback<()>>,
}

impl Default for CephFlagsEditWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl CephFlagsEditWindow {
    pub fn new() -> Self {
        yew::props!(Self {})
    }
}

pub enum Msg {
    Loaded(Vec<CephFlagInfo>),
}

#[doc(hidden)]
pub struct ProxmoxCephFlagsEditWindow {
    flags: Rc<Vec<CephFlagInfo>>,
    loader: ApiLoadCallback<Value>,
}

impl ProxmoxCephFlagsEditWindow {
    fn build_loader(
        link: html::Scope<Self>,
        url: AttrValue,
        custom_loader: Option<ApiLoadCallback<Vec<CephFlagInfo>>>,
    ) -> ApiLoadCallback<Value> {
        let eq_url = custom_loader.is_none().then(|| url.clone());
        let mut loader = ApiLoadCallback::new(move || {
            let link = link.clone();
            let url = url.clone();
            let custom_loader = custom_loader.clone();
            async move {
                let ApiResponseData { data, attribs } = match custom_loader {
                    Some(loader) => loader.apply().await?,
                    None => crate::http_get_full::<Vec<CephFlagInfo>>(url.as_str(), None).await?,
                };
                let offered: Vec<CephFlagInfo> = data.into_iter().filter(settable).collect();
                let values: Map<String, Value> = offered
                    .iter()
                    .map(|flag| (flag.name.to_string(), flag.value.into()))
                    .collect();
                link.send_message(Msg::Loaded(offered));
                Ok(ApiResponseData {
                    data: Value::Object(values),
                    attribs,
                })
            }
        });
        if let Some(eq_url) = eq_url {
            loader = loader.url(eq_url);
        }
        loader
    }
}

impl Component for ProxmoxCephFlagsEditWindow {
    type Message = Msg;
    type Properties = CephFlagsEditWindow;

    fn create(ctx: &Context<Self>) -> Self {
        let props = ctx.props();
        Self {
            flags: Rc::new(Vec::new()),
            loader: Self::build_loader(ctx.link().clone(), props.url.clone(), props.loader.clone()),
        }
    }

    fn update(&mut self, _ctx: &Context<Self>, msg: Self::Message) -> bool {
        match msg {
            Msg::Loaded(flags) => {
                self.flags = Rc::new(flags);
                true
            }
        }
    }

    fn changed(&mut self, ctx: &Context<Self>, old_props: &Self::Properties) -> bool {
        let props = ctx.props();
        if props.url != old_props.url || props.loader != old_props.loader {
            self.loader =
                Self::build_loader(ctx.link().clone(), props.url.clone(), props.loader.clone());
        }
        true
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let props = ctx.props();
        let flags = Rc::clone(&self.flags);
        let hint = props.hint.clone();
        let url = props.url.clone();
        let on_submit = props.on_submit.clone();

        EditWindow::new(tr!("Manage Global OSD Flags"))
            .submit_text(tr!("Apply"))
            .submit_digest(false)
            .loader(self.loader.clone())
            .on_close(props.on_close.clone())
            .on_done(props.on_done.clone())
            .renderer({
                let flags = Rc::clone(&flags);
                move |_| {
                    let rows = flags.iter().map(|flag| {
                        let name = flag.name.to_string();
                        Row::new()
                            .key(name.clone())
                            .gap(2)
                            .class(AlignItems::Baseline)
                            .with_child(
                                Checkbox::new()
                                    .name(name.clone())
                                    .default(flag.value)
                                    .box_label(name)
                                    .style("min-width", "10em"),
                            )
                            .with_child(Container::new().with_child(flag.description.clone()))
                            .into()
                    });
                    Column::new()
                        .padding(4)
                        .gap(2)
                        .min_width(500)
                        .with_optional_child(hint.clone().map(|h| Container::new().with_child(h)))
                        .children(rows)
                        .into()
                }
            })
            .on_submit(move |form_ctx: FormContext| {
                let flags = Rc::clone(&flags);
                let url = url.clone();
                let on_submit = on_submit.clone();
                async move {
                    let names: Vec<String> =
                        flags.iter().map(|flag| flag.name.to_string()).collect();
                    let changes = changed_flags(&form_ctx, &names)?;
                    match on_submit {
                        Some(cb) => cb.apply(changes).await,
                        None => {
                            let _: Value = crate::http_put(url.as_str(), Some(changes)).await?;
                            Ok(())
                        }
                    }
                }
            })
            .into()
    }
}

impl From<CephFlagsEditWindow> for VNode {
    fn from(val: CephFlagsEditWindow) -> Self {
        let comp = VComp::new::<ProxmoxCephFlagsEditWindow>(Rc::new(val), None);
        VNode::from(comp)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use pwt::widget::form::FieldOptions;

    use super::*;

    fn flag(name: &str, value: bool) -> CephFlagInfo {
        serde_json::from_value(json!({ "name": name, "description": "", "value": value })).unwrap()
    }

    fn offered(flags: &[CephFlagInfo]) -> Vec<String> {
        flags
            .iter()
            .filter(|flag| settable(flag))
            .map(|flag| flag.name.to_string())
            .collect()
    }

    #[test]
    fn only_changed_flags_are_sent() {
        let flags = [
            flag("noout", false),
            flag("norebalance", true),
            flag("noscrub", true),
            flag("future-flag", false),
        ];
        assert_eq!(offered(&flags), ["noout", "norebalance", "noscrub"]);

        let form = FormContext::new();
        for f in flags.iter().filter(|f| settable(f)) {
            let val = json!(f.value);
            std::mem::forget(form.register_field(
                f.name.to_string(),
                val.clone(),
                val,
                false,
                None,
                FieldOptions {
                    submit: true,
                    submit_empty: true,
                    required: false,
                    disabled: false,
                },
                false,
            ));
        }
        form.write().set_field_value("noout", json!(true));
        form.write().set_field_value("norebalance", json!(false));

        let expected = json!({ "noout": true, "norebalance": false });
        let changes = changed_flags(&form, &offered(&flags)).unwrap();
        assert_eq!(changes, expected);

        let reloaded = [
            flag("noout", false),
            flag("norebalance", true),
            flag("noscrub", false),
        ];
        let changes = changed_flags(&form, &offered(&reloaded)).unwrap();
        assert_eq!(changes, expected);
    }
}
