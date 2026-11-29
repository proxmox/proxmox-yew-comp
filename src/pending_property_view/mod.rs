mod pending_property_grid;
pub use pending_property_grid::PendingPropertyGrid;

mod pending_property_list;
pub use pending_property_list::PendingPropertyList;
use yew::html::Scope;

use std::collections::HashSet;
use std::ops::DerefMut;

use anyhow::Error;
use gloo_timers::callback::Timeout;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

use proxmox_client::ApiResponseData;

use pwt::props::SubmitCallback;
use pwt::touch::{SnackBar, SnackBarContextExt};
use pwt::widget::AlertDialog;
use pwt::AsyncAbortGuard;
use pwt::{prelude::*, AsyncPool};

use crate::{http_get_full, ApiLoadCallback, EditableProperty, PropertyEditDialog};
use pve_api_types::PendingConfigValue;

pub(crate) fn property_is_editable(
    editable_properties: Option<&[AttrValue]>,
    name: Option<&str>,
) -> bool {
    editable_properties.is_none_or(|properties| {
        name.is_some_and(|name| properties.iter().any(|property| &**property == name))
    })
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn editable_properties_match_exact_row_names() {
        let properties = [AttrValue::from("memory"), AttrValue::from("scsi0")];
        assert!(property_is_editable(None, Some("scsi1")));
        assert!(property_is_editable(Some(&properties), Some("scsi0")));
        assert!(!property_is_editable(Some(&properties), Some("scsi1")));
        assert!(!property_is_editable(Some(&properties), None));
        assert!(!property_is_editable(Some(&[]), Some("memory")));
    }
}

/// Pending configuration data
///
/// The PVE interface often returns `<Vec<QemuPendingConfigValue>>`, which
/// can be converted into this struct with: [PvePendingConfiguration::from_config_array] or
/// [pve_pending_config_array_to_objects_typed].
pub struct PvePendingConfiguration {
    /// Current, active configuration
    pub current: Value,
    pub pending: Value,
    pub keys: HashSet<String>,
}

impl Default for PvePendingConfiguration {
    fn default() -> Self {
        Self::new()
    }
}

impl PvePendingConfiguration {
    pub fn new() -> Self {
        Self {
            current: Value::Null,
            pending: Value::Null,
            keys: HashSet::new(),
        }
    }

    pub fn from_config_array(data: Vec<PendingConfigValue>) -> Self {
        let (current, pending, keys) = pve_pending_config_array_to_objects(data);
        Self {
            current,
            pending,
            keys,
        }
    }
}

/// Load data using PVE pending api
///
/// The generic type T is used to  to convert between perl and rust types.
///
pub fn pending_typed_load<T: DeserializeOwned + Serialize>(
    url: impl Into<String>,
) -> ApiLoadCallback<PvePendingConfiguration> {
    let url = url.into();
    let url_cloned = url.clone();
    ApiLoadCallback::new(move || {
        let url = url.clone();
        async move {
            let ApiResponseData { data, attribs } = http_get_full(&url, None).await?;
            let data = pve_pending_config_array_to_objects_typed::<T>(data)?;
            Ok(ApiResponseData { attribs, data })
        }
    })
    .url(url_cloned)
}

/// Note: PVE API sometime return numbers as string, and bool as 1/0
pub fn pve_pending_config_array_to_objects_typed<T: DeserializeOwned + Serialize>(
    data: Vec<PendingConfigValue>,
) -> Result<PvePendingConfiguration, Error> {
    let (current, pending, keys) = pve_pending_config_array_to_objects(data);

    let current: T = serde_json::from_value(current)?;
    let current = serde_json::to_value(current)?;

    let pending: T = serde_json::from_value(pending)?;
    let pending = serde_json::to_value(pending)?;

    Ok(PvePendingConfiguration {
        current,
        pending,
        keys,
    })
}

pub enum PendingPropertyViewMsg<M> {
    Load,
    LoadResult(Result<PvePendingConfiguration, String>),
    ShowDialog(Option<Html>),
    EditProperty(EditableProperty, Option<SubmitCallback<Value>>),
    AddProperty(EditableProperty, Option<SubmitCallback<Value>>),
    RevertProperty(EditableProperty),
    CommandResult(Result<(), Error>, String),
    Delete(String, Option<SubmitCallback<Value>>),
    Redraw,
    Custom(M),
}

pub trait PendingPropertyViewScopeExt<M> {
    fn send_custom_message(&self, msg: M);
    fn send_reload(&self);
    fn send_redraw(&self);
    fn send_show_dialog(&self, dialog: Option<Html>);
    fn send_revert_property(&self, property: EditableProperty);
    fn send_delete(&self, property_name: &str, on_submit: Option<SubmitCallback<Value>>);
    fn send_add_property(
        &self,
        property: EditableProperty,
        on_submit: Option<SubmitCallback<Value>>,
    );
    fn send_edit_property(
        &self,
        property: EditableProperty,
        on_submit: Option<SubmitCallback<Value>>,
    );

    fn custom_callback<F, IN>(&self, function: F) -> Callback<IN>
    where
        M: Into<M>,
        F: Fn(IN) -> M + 'static;
}

impl<M, T: 'static + PendingPropertyView<Message = M>> PendingPropertyViewScopeExt<M>
    for Scope<PvePendingPropertyView<T>>
{
    fn send_custom_message(&self, msg: M) {
        self.send_message(PendingPropertyViewMsg::Custom(msg));
    }

    fn custom_callback<F, IN>(&self, function: F) -> Callback<IN>
    where
        M: Into<M>,
        F: Fn(IN) -> M + 'static,
    {
        let scope = self.clone();
        let closure = move |input| {
            let output = function(input);
            scope.send_custom_message(output);
        };
        Callback::from(closure)
    }

    fn send_reload(&self) {
        self.send_message(PendingPropertyViewMsg::Load);
    }

    fn send_redraw(&self) {
        self.send_message(PendingPropertyViewMsg::Redraw);
    }

    fn send_show_dialog(&self, dialog: Option<Html>) {
        self.send_message(PendingPropertyViewMsg::ShowDialog(dialog));
    }

    fn send_revert_property(&self, property: EditableProperty) {
        self.send_message(PendingPropertyViewMsg::RevertProperty(property));
    }

    fn send_delete(&self, property_name: &str, on_submit: Option<SubmitCallback<Value>>) {
        self.send_message(PendingPropertyViewMsg::Delete(
            property_name.to_string(),
            on_submit,
        ));
    }

    fn send_add_property(
        &self,
        property: EditableProperty,
        on_submit: Option<SubmitCallback<Value>>,
    ) {
        self.send_message(PendingPropertyViewMsg::AddProperty(property, on_submit));
    }

    fn send_edit_property(
        &self,
        property: EditableProperty,
        on_submit: Option<SubmitCallback<Value>>,
    ) {
        self.send_message(PendingPropertyViewMsg::EditProperty(property, on_submit));
    }
}

#[derive(Default)]
pub struct PendingPropertyViewState {
    pub data: Option<PvePendingConfiguration>,
    pub error: Option<String>,
    pub reload_timeout: Option<Timeout>,
    pub load_guard: Option<AsyncAbortGuard>,
    pub revert_guard: Option<AsyncAbortGuard>,
    pub async_pool: AsyncPool,
    pub dialog: Option<Html>,
}

pub trait PendingPropertyView: DerefMut<Target = PendingPropertyViewState> {
    type Properties: Properties;
    type Message;

    const MOBILE: bool;

    fn editor_loader(props: &Self::Properties) -> Option<ApiLoadCallback<Value>>;

    fn pending_loader(props: &Self::Properties)
        -> Option<ApiLoadCallback<PvePendingConfiguration>>;

    fn on_submit(props: &Self::Properties) -> Option<SubmitCallback<Value>>;

    fn create(ctx: &Context<PvePendingPropertyView<Self>>) -> Self
    where
        Self: 'static + Sized;

    #[allow(unused_variables)]
    fn update(&mut self, ctx: &Context<PvePendingPropertyView<Self>>, msg: Self::Message) -> bool
    where
        Self: 'static + Sized,
    {
        true
    }

    #[allow(unused_variables)]
    fn changed(
        &mut self,
        ctx: &Context<PvePendingPropertyView<Self>>,
        old_props: &Self::Properties,
    ) -> bool
    where
        Self: 'static + Sized,
    {
        true
    }

    #[allow(unused_variables)]
    fn update_data(&mut self, ctx: &Context<PvePendingPropertyView<Self>>)
    where
        Self: 'static + Sized,
    {
    }

    fn view(&self, ctx: &Context<PvePendingPropertyView<Self>>) -> Html
    where
        Self: 'static + Sized;
}

impl PendingPropertyViewState {
    pub fn set_load_result(&mut self, result: Result<PvePendingConfiguration, String>) {
        match result {
            Ok(data) => {
                self.error = None;
                self.data = Some(data);
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.data.is_none() && self.error.is_none()
    }
}

pub struct PvePendingPropertyView<T> {
    state: T,
}

impl<T: 'static + PendingPropertyView> Component for PvePendingPropertyView<T> {
    type Message = PendingPropertyViewMsg<T::Message>;
    type Properties = T::Properties;

    fn create(ctx: &Context<Self>) -> Self {
        ctx.link().send_message(PendingPropertyViewMsg::Load);
        let mut state = T::create(ctx);
        state.update_data(ctx);
        Self { state }
    }

    fn update(&mut self, ctx: &Context<Self>, msg: Self::Message) -> bool {
        let props = ctx.props();
        match msg {
            PendingPropertyViewMsg::Custom(custom) => {
                return self.state.update(ctx, custom);
            }
            PendingPropertyViewMsg::Redraw => { /* just redraw */ }
            PendingPropertyViewMsg::Delete(name, on_submit) => {
                let link = ctx.link().clone();
                if let Some(on_submit) = on_submit.or_else(|| T::on_submit(props)) {
                    let param = json!({ "delete": [ name ] });
                    self.state.async_pool.spawn(async move {
                        let result = on_submit.apply(param).await;
                        link.send_message(PendingPropertyViewMsg::CommandResult(
                            result,
                            tr!("Delete property failed"),
                        ));
                    });
                }
            }
            PendingPropertyViewMsg::RevertProperty(property) => {
                let link = ctx.link().clone();
                let keys: Vec<String> = match property.revert_keys.as_deref() {
                    Some(keys) => keys.iter().map(|a| a.to_string()).collect(),
                    None::<_> => {
                        if let Some(name) = property.get_name() {
                            vec![name.to_string()]
                        } else {
                            log::error!(
                                "pending property list: cannot revert property without name",
                            );
                            return false;
                        }
                    }
                };
                if let Some(on_submit) = T::on_submit(props) {
                    let param = json!({ "revert": keys });
                    self.state.revert_guard = Some(AsyncAbortGuard::spawn(async move {
                        let result = on_submit.apply(param).await;
                        link.send_message(PendingPropertyViewMsg::CommandResult(result, tr!("")));
                    }));
                }
            }
            PendingPropertyViewMsg::CommandResult(result, message) => {
                if let Err(err) = result {
                    if T::MOBILE {
                        ctx.link().show_snackbar(
                            SnackBar::new().message(message + " - " + &err.to_string()),
                        );
                    } else {
                        self.state.dialog = Some(
                            AlertDialog::new(message + " - " + &err.to_string())
                                .on_close(
                                    ctx.link()
                                        .callback(|_| PendingPropertyViewMsg::ShowDialog(None)),
                                )
                                .into(),
                        );
                    }
                }
                if self.state.reload_timeout.is_some() {
                    ctx.link().send_message(PendingPropertyViewMsg::Load);
                }
            }
            PendingPropertyViewMsg::EditProperty(property, on_submit) => {
                if property.render_input_panel.is_none() {
                    return false;
                }
                let dialog = PropertyEditDialog::from(property.clone())
                    .mobile(T::MOBILE)
                    .on_done(
                        ctx.link()
                            .callback(|_| PendingPropertyViewMsg::ShowDialog(None)),
                    )
                    .loader(T::editor_loader(props))
                    .on_submit(on_submit.or_else(|| T::on_submit(props)))
                    .into();
                self.state.dialog = Some(dialog);
            }
            PendingPropertyViewMsg::AddProperty(property, on_submit) => {
                let dialog = PropertyEditDialog::from(property.clone())
                    .mobile(T::MOBILE)
                    .edit(false)
                    .on_done(
                        ctx.link()
                            .callback(|_| PendingPropertyViewMsg::ShowDialog(None)),
                    )
                    .loader(T::editor_loader(props))
                    .on_submit(on_submit.or_else(|| T::on_submit(props)))
                    .into();
                self.state.dialog = Some(dialog);
            }
            PendingPropertyViewMsg::Load => {
                self.state.reload_timeout = None;
                let link = ctx.link().clone();
                if let Some(loader) = T::pending_loader(props) {
                    self.state.load_guard = Some(AsyncAbortGuard::spawn(async move {
                        let result = loader.apply().await;
                        let data = match result {
                            Ok(result) => Ok(result.data),
                            Err(err) => Err(err.to_string()),
                        };
                        link.send_message(PendingPropertyViewMsg::LoadResult(data));
                    }));
                }
            }
            PendingPropertyViewMsg::LoadResult(result) => {
                self.state.set_load_result(result);
                self.state.update_data(ctx);
                let link = ctx.link().clone();
                self.state.reload_timeout = Some(Timeout::new(3000, move || {
                    link.send_message(PendingPropertyViewMsg::Load);
                }));
            }
            PendingPropertyViewMsg::ShowDialog(dialog) => {
                if dialog.is_none() && self.state.reload_timeout.is_some() {
                    ctx.link().send_message(PendingPropertyViewMsg::Load);
                }
                self.state.dialog = dialog;
            }
        }
        true
    }

    fn changed(&mut self, ctx: &Context<Self>, old_props: &Self::Properties) -> bool {
        self.state.changed(ctx, old_props)
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        self.state.view(ctx)
    }
}

pub fn render_pending_property_value(
    current: &Value,
    pending: &Value,
    property: &EditableProperty,
) -> (Html, Option<Html>) {
    let value = crate::property_view::render_property_value(current, property);
    let new_value = crate::property_view::render_property_value(pending, property);

    if value != new_value {
        (value, Some(new_value))
    } else {
        (value, None)
    }
}

/// Parse PVE pending configuration array
///
/// Returns 2 Objects, containing current and pending configuration,
/// and the set of contained configuration keys.
pub fn pve_pending_config_array_to_objects(
    data: Vec<PendingConfigValue>,
) -> (Value, Value, HashSet<String>) {
    let mut current = serde_json::Map::new();
    let mut pending = serde_json::Map::new();
    let mut keys = HashSet::new();

    for item in data.iter() {
        keys.insert(item.key.clone());

        if let Some(value) = item.value.clone() {
            current.insert(item.key.clone(), value);
        }
        if matches!(item.delete, Some(1) | Some(2)) {
            continue;
        }
        if let Some(value) = item.pending.clone() {
            pending.insert(item.key.clone(), value);
        } else if let Some(value) = item.value.clone() {
            pending.insert(item.key.clone(), value);
        }
    }

    (Value::Object(current), Value::Object(pending), keys)
}
