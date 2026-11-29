use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use anyhow::{bail, Error};
use proxmox_client::ApiResponseData;
use pwt_macros::builder;
use serde_json::Value;
use yew::html::IntoPropValue;

use proxmox_access_control::types::UserWithTokens;
use proxmox_auth_api::types::Username;
use proxmox_schema::api_types::PASSWORD_SCHEMA;
use proxmox_schema::ApiType;

use yew::virtual_dom::{Key, VComp, VNode};

use pwt::prelude::*;
use pwt::state::{Selection, Store};
use pwt::widget::data_table::{DataTable, DataTableColumn, DataTableHeader};
use pwt::widget::form::{Checkbox, DateField, Field, FormContext, InputType};
use pwt::widget::{Button, Dialog, InputPanel, Toolbar};

use crate::form::delete_empty_values;
use crate::percent_encoding::percent_encode_component;
use crate::utils::{
    epoch_to_input_date, epoch_to_input_time, parse_input_datetime, render_epoch_short,
};
use crate::{
    ConfirmButton, EditWindow, LoadableComponent, LoadableComponentContext,
    LoadableComponentMaster, LoadableComponentScopeExt, LoadableComponentState, PermissionPanel,
    RealmSelector, SchemaValidation,
};

async fn load_user_list() -> Result<Vec<UserWithTokens>, Error> {
    crate::http_get("/access/users", None).await
}

async fn load_user(userid: Key) -> Result<ApiResponseData<Value>, Error> {
    let url = format!("/access/users/{}", percent_encode_component(&userid));

    let mut resp: ApiResponseData<Value> = crate::http_get_full(&url, None).await?;

    // Split the stored epoch into the date and time helper fields the form renders. Zero means
    // no expiry, leave both fields empty so the control reads "never".
    if let Some(epoch) = resp.data["expire"].as_i64() {
        if epoch != 0 {
            resp.data["expire-date"] = Value::String(epoch_to_input_date(epoch));
            resp.data["expire-time"] = Value::String(epoch_to_input_time(epoch));
        }
    }

    Ok(resp)
}

/// Join the split `expire-date` (ISO, the DateField submit format) and 24h `expire-time` helper
/// fields into the "Y-m-dTH:i" shape [`parse_input_datetime`] accepts. An empty date yields
/// `None` so the caller can clear the expiry; an empty time defaults to midnight.
fn join_expire(form_ctx: &FormContext) -> Option<String> {
    let date = match form_ctx.get_submit_data().get("expire-date") {
        Some(Value::String(date)) if !date.is_empty() => date.clone(),
        _ => return None,
    };
    let time = form_ctx.read().get_field_text("expire-time");
    let time = match time.trim() {
        "" => "00:00".to_string(),
        // allow a single digit hour like 9:30
        time if time.len() == 4 && time.as_bytes()[1] == b':' => format!("0{time}"),
        time => time.to_string(),
    };
    Some(format!("{date}T{time}"))
}

// the split helper fields must not reach the API, it only knows the `expire` epoch
fn strip_expire_helpers(data: &mut Value) {
    if let Some(obj) = data.as_object_mut() {
        obj.remove("expire-date");
        obj.remove("expire-time");
    }
}

async fn delete_user(userid: Key) -> Result<(), Error> {
    let url = format!("/access/users/{}", percent_encode_component(&userid));
    crate::http_delete(&url, None).await?;
    Ok(())
}

async fn create_user(form_ctx: FormContext) -> Result<(), Error> {
    let mut data = form_ctx.get_submit_data();

    let username = form_ctx.read().get_field_text("username");
    let realm = form_ctx.read().get_field_text("realm");
    data["userid"] = Value::String(format!("{username}@{realm}"));

    if let Some(value) = join_expire(&form_ctx) {
        match parse_input_datetime(&value) {
            Some(epoch) => data["expire"] = epoch.into(),
            // a date the field validator let through but the calendar rejects, like a
            // nonexistent February 31st; error out over silently dropping the expiry
            None => bail!(tr!("invalid expire date")),
        }
    }
    strip_expire_helpers(&mut data);

    crate::http_post("/access/users", Some(data)).await
}

async fn update_user(form_ctx: FormContext) -> Result<(), Error> {
    let mut data = form_ctx.get_submit_data();

    let expire_dirty = Some(true) == form_ctx.read().is_field_dirty("expire-date")
        || Some(true) == form_ctx.read().is_field_dirty("expire-time");
    if expire_dirty {
        match join_expire(&form_ctx) {
            Some(value) => match parse_input_datetime(&value) {
                Some(epoch) => data["expire"] = epoch.into(),
                // a date the field validator let through but the calendar rejects, like a
                // nonexistent February 31st; error out over silently clearing the expiry
                None => bail!(tr!("invalid expire date")),
            },
            // a cleared date removes the expiry, zero means never expire
            None => data["expire"] = 0i64.into(),
        }
    }
    strip_expire_helpers(&mut data);

    let data = delete_empty_values(&data, &["firstname", "lastname", "email", "comment"], true);

    let userid = form_ctx.read().get_field_text("userid");

    let url = format!("/access/users/{}", percent_encode_component(&userid));

    crate::http_put(&url, Some(data)).await
}

/// Set only the password. The user update would also delete every property its form leaves out,
/// and this form shows none of them.
async fn update_password(form_ctx: FormContext) -> Result<(), Error> {
    let data = form_ctx.get_submit_data();
    let userid = form_ctx.read().get_field_text("userid");
    let url = format!("/access/users/{}", percent_encode_component(&userid));
    crate::http_put(&url, Some(data)).await
}

#[derive(PartialEq, Properties)]
#[builder]
pub struct UserPanel {
    /// The realm of the current product. For example: "pdm"
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or_default]
    product_realm: Option<AttrValue>,

    /// Display format for the expire date input. Submitted values always use ISO "Y-m-d".
    #[builder(IntoPropValue, into_prop_value)]
    #[prop_or(AttrValue::from("Y-m-d"))]
    date_format: AttrValue,

    /// Read-only view - disable everything that changes users, for example for auditors.
    #[builder]
    #[prop_or_default]
    readonly: bool,
}

impl Default for UserPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl UserPanel {
    pub fn new() -> Self {
        yew::props!(Self {})
    }
}

#[derive(PartialEq)]
pub enum ViewState {
    Add,
    Edit,
    ChangePassword,
    ShowPermissions,
}

pub enum Msg {
    RemoveItem,
}

pub struct ProxmoxUserPanel {
    state: LoadableComponentState<ViewState>,
    store: Store<UserWithTokens>,
    selection: Selection,
    product_realm: Option<AttrValue>,
}

pwt::impl_deref_mut_property!(ProxmoxUserPanel, state, LoadableComponentState<ViewState>);

impl LoadableComponent for ProxmoxUserPanel {
    type Message = Msg;
    type Properties = UserPanel;
    type ViewState = ViewState;

    fn load(
        &self,
        _ctx: &LoadableComponentContext<Self>,
    ) -> Pin<Box<dyn Future<Output = Result<(), Error>>>> {
        let store = self.store.clone();
        Box::pin(async move {
            let data = load_user_list().await?;
            store.write().set_data(data);
            Ok(())
        })
    }

    fn create(ctx: &LoadableComponentContext<Self>) -> Self {
        let store = Store::with_extract_key(|record: &UserWithTokens| {
            Key::from(record.user.userid.as_str())
        });

        let selection = Selection::new().on_select({
            let link = ctx.link().clone();
            move |_| link.send_redraw()
        });

        Self {
            state: LoadableComponentState::new(),
            store,
            selection,
            product_realm: ctx.props().product_realm.clone(),
        }
    }

    fn update(&mut self, ctx: &LoadableComponentContext<Self>, msg: Self::Message) -> bool {
        match msg {
            Msg::RemoveItem => {
                if ctx.props().readonly {
                    return false;
                }
                if let Some(key) = self.selection.selected_key() {
                    let link = ctx.link().clone();
                    link.clone().spawn(async move {
                        if let Err(err) = delete_user(key).await {
                            link.show_error(tr!("Unable to delete user"), err, true);
                        }
                        link.send_reload();
                    })
                }
                false
            }
        }
    }

    fn changed(&mut self, ctx: &LoadableComponentContext<Self>, _old_props: &UserPanel) -> bool {
        if ctx.props().readonly
            && matches!(
                self.dialog_state(),
                Some(ViewState::Add | ViewState::Edit | ViewState::ChangePassword)
            )
        {
            ctx.link().change_view(None);
        }
        true
    }

    fn toolbar(&self, ctx: &LoadableComponentContext<Self>) -> Option<Html> {
        let link = ctx.link();
        let readonly = ctx.props().readonly;

        let no_selection = self.selection.is_empty();
        let selected_user = self.get_selected_user().and_then(|user| Some(user));
        let disable_change_password = selected_user
            .as_ref()
            .and_then(|user| {
                self.product_realm
                    .as_ref()
                    .map(|p| p != user.user.userid.realm().as_str())
            })
            .unwrap_or(no_selection);
        let is_root_user = selected_user
            .as_ref()
            .is_some_and(|user| user.user.userid.as_str() == "root@pam");

        let toolbar = Toolbar::new()
            .class("pwt-w-100")
            .class("pwt-overflow-hidden")
            .class("pwt-border-bottom")
            .with_child(
                Button::new(tr!("Add"))
                    .disabled(readonly)
                    .onclick(link.change_view_callback(|_| Some(ViewState::Add))),
            )
            .with_spacer()
            .with_child(
                Button::new(tr!("Edit"))
                    .disabled(no_selection || readonly)
                    .onclick(link.change_view_callback(|_| Some(ViewState::Edit))),
            )
            .with_child(
                ConfirmButton::new(tr!("Remove"))
                    // Remount the button to close any open removal confirmation.
                    .key(if readonly { "readonly" } else { "writable" })
                    .dangerous(true)
                    .disabled(no_selection || is_root_user || readonly)
                    .confirm_message(match selected_user {
                        Some(user) => tr!(
                            "Are you sure you want to remove user '{}'? This also deletes \
                             all API tokens, permissions and TFA methods of that user.",
                            user.user.userid.as_str()
                        ),
                        None => tr!("Are you sure you want to remove this entry?"),
                    })
                    .on_activate(link.callback(|_| Msg::RemoveItem)),
            )
            .with_spacer()
            .with_child(
                Button::new(tr!("Change Password"))
                    .disabled(disable_change_password || readonly)
                    .onclick(link.change_view_callback(|_| Some(ViewState::ChangePassword))),
            )
            .with_child(
                Button::new(tr!("Show Permissions"))
                    .disabled(no_selection)
                    .onclick(link.change_view_callback(|_| Some(ViewState::ShowPermissions))),
            )
            .with_flex_spacer()
            .with_child({
                let loading = self.loading();
                let link = ctx.link().clone();
                Button::refresh(loading).onclick(move |_| link.send_reload())
            });

        Some(toolbar.into())
    }

    fn main_view(&self, ctx: &LoadableComponentContext<Self>) -> Html {
        let link = ctx.link().clone();
        let readonly = ctx.props().readonly;
        DataTable::new(columns(), self.store.clone())
            .class("pwt-flex-fill pwt-overflow-auto")
            .selection(self.selection.clone())
            .striped(true)
            .on_row_dblclick(move |_: &mut _| {
                if !readonly {
                    link.change_view(Some(ViewState::Edit));
                }
            })
            .into()
    }

    fn dialog_view(
        &self,
        ctx: &LoadableComponentContext<Self>,
        view_state: &Self::ViewState,
    ) -> Option<Html> {
        if ctx.props().readonly && *view_state != ViewState::ShowPermissions {
            return None;
        }
        match view_state {
            ViewState::Add => Some(self.create_add_dialog(ctx)),
            ViewState::Edit => self
                .selection
                .selected_key()
                .map(|key| self.create_edit_dialog(ctx, key)),
            ViewState::ChangePassword => self
                .selection
                .selected_key()
                .map(|key| self.create_change_password_dialog(ctx, key)),
            ViewState::ShowPermissions => self
                .selection
                .selected_key()
                .map(|key| self.create_show_permissions_dialog(ctx, key)),
        }
    }
}

/// Lenient email shape check: a non-empty local part, a single `@` and a non-empty domain
/// without whitespace or edge dots. Single-label domains like root@localhost stay allowed, they
/// are valid for local or intranet mail setups and got accepted by this dialog in the past. An
/// empty value is fine too, the field is optional. Full validation is left to the server; this
/// only stops obviously broken addresses like a bare user name.
fn validate_email(mail: &String) -> Result<(), Error> {
    let mail = mail.trim();
    if mail.is_empty() {
        return Ok(());
    }
    let valid = match mail.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !mail.contains(char::is_whitespace)
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    };
    if !valid {
        bail!(tr!("not a valid E-Mail address"));
    }
    Ok(())
}

/// A 24h HH:MM time-of-day check for the expire time helper field; empty is allowed and
/// defaults to midnight on submit.
fn validate_time(time: &String) -> Result<(), Error> {
    let time = time.trim();
    if time.is_empty() {
        return Ok(());
    }
    if let Some((hour, minute)) = time.split_once(':') {
        if (1..=2).contains(&hour.len())
            && minute.len() == 2
            && matches!(hour.parse::<u8>(), Ok(0..=23))
            && matches!(minute.parse::<u8>(), Ok(0..=59))
        {
            return Ok(());
        }
    }
    bail!(tr!("not a valid time of day (24h HH:MM)"));
}

fn check_confirm_password(form_ctx: FormContext) {
    let pw = form_ctx.read().get_field_text("password");
    let confirm = form_ctx.read().get_field_text("confirm_password");
    if !confirm.is_empty() {
        let valid = if pw == confirm {
            Ok(confirm.into())
        } else {
            Err(tr!("Passwords do not match!"))
        };
        form_ctx.write().set_field_valid("confirm_password", valid);
    }
}

impl ProxmoxUserPanel {
    fn get_selected_user(&self) -> Option<UserWithTokens> {
        self.selection
            .selected_key()
            .and_then(|key| self.store.read().lookup_record(&key).cloned())
    }

    fn create_add_dialog(&self, ctx: &LoadableComponentContext<Self>) -> Html {
        let product_realm = self.product_realm.clone();
        let date_format = ctx.props().date_format.clone();
        EditWindow::new(tr!("Add") + ": " + &tr!("User"))
            .renderer(move |form_ctx| add_user_input_panel(form_ctx, &product_realm, &date_format))
            .on_submit(create_user)
            .on_done(ctx.link().change_view_callback(|_| None))
            .on_change(check_confirm_password)
            .into()
    }

    fn create_edit_dialog(&self, ctx: &LoadableComponentContext<Self>, key: Key) -> Html {
        let date_format = ctx.props().date_format.clone();
        EditWindow::new(tr!("Edit") + ": " + &tr!("User"))
            .renderer(move |form_ctx: &FormContext| edit_user_input_panel(form_ctx, &date_format))
            .on_submit(update_user)
            .on_done(ctx.link().change_view_callback(|_| None))
            .loader(move || load_user(key.clone()))
            .into()
    }

    fn create_change_password_dialog(
        &self,
        ctx: &LoadableComponentContext<Self>,
        key: Key,
    ) -> Html {
        EditWindow::new(tr!("Change Password"))
            .renderer(password_change_input_panel)
            .on_submit(update_password)
            .on_done(ctx.link().change_view_callback(|_| None))
            .on_change(check_confirm_password)
            .loader(move || load_user(key.clone()))
            .into()
    }

    fn create_show_permissions_dialog(
        &self,
        ctx: &LoadableComponentContext<Self>,
        key: Key,
    ) -> Html {
        Dialog::new(key.to_string() + " - " + &tr!("Granted Permissions"))
            .resizable(true)
            .width(840)
            .height(600)
            .with_child(PermissionPanel::new().auth_id(key.to_string()))
            .on_close(ctx.link().change_view_callback(|_| None))
            .into()
    }
}

impl From<UserPanel> for VNode {
    fn from(val: UserPanel) -> Self {
        let comp = VComp::new::<LoadableComponentMaster<ProxmoxUserPanel>>(Rc::new(val), None);
        VNode::from(comp)
    }
}

thread_local! {
    static COLUMNS: Rc<Vec<DataTableHeader<UserWithTokens>>> = Rc::new(vec![
        DataTableColumn::new(tr!("Username"))
            .flex(1)
            .justify("flex-start")
            .render(|item: &UserWithTokens| {
                html!{item.user.userid.name().as_str()}
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                a.user.userid.cmp(&b.user.userid)
            })
            .sort_order(true)
            .into(),

        DataTableColumn::new(tr!("Realm"))
            .render(|item: &UserWithTokens| {
                html!{item.user.userid.realm().as_str()}
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                a.user.userid.realm().as_str().cmp(b.user.userid.realm().as_str())
            })
            .into(),

        DataTableColumn::new(tr!("Enabled"))
            .justify("center")
            .render({
                let yes_text = tr!("Yes");
                let no_text = tr!("No");

                move |item: &UserWithTokens| html!{
                    {
                        match item.user.enable {
                            Some(true) => &yes_text,
                            Some(false) => &no_text,
                            None => &yes_text,
                        }
                    }
                }
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                a.user.enable.cmp(&b.user.enable)
            })
            .into(),

        DataTableColumn::new(tr!("Expire"))
            .width("130px")
            .render({
                let never_text = tr!("never");
                move |item: &UserWithTokens| html!{
                    {
                        match item.user.expire {
                            Some(epoch) if epoch != 0 => render_epoch_short(epoch),
                            _ => never_text.clone(),
                        }
                    }
                }
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                let a = if let Some(0) = a.user.expire { None } else { a.user.expire };
                let b = if let Some(0) = b.user.expire { None } else { b.user.expire };
                a.cmp(&b)
            })
            .into(),

        DataTableColumn::new(tr!("Name"))
            .flex(1)
            .render(|item: &UserWithTokens| {
                html!{
                    {
                        match (&item.user.firstname, &item.user.lastname) {
                            (Some(f), Some(l)) => format!("{} {}", f, l),
                            (Some(f), None) => f.clone(),
                            (None, Some(l)) => l.clone(),
                            (None, None) => String::new(),
                        }
                    }
                }
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                let a = match (&a.user.firstname, &a.user.lastname) {
                    (Some(f), Some(l)) => format!("{} {}", f, l),
                    (Some(f), None) => f.clone(),
                    (None, Some(l)) => l.clone(),
                    (None, None) => String::new(),
                };
                let b = match (&b.user.firstname, &b.user.lastname) {
                    (Some(f), Some(l)) => format!("{} {}", f, l),
                    (Some(f), None) => f.clone(),
                    (None, Some(l)) => l.clone(),
                    (None, None) => String::new(),
                };
                a.cmp(&b)
            })
            .into(),

        DataTableColumn::new(tr!("Email"))
            .flex(1)
            .render(|item: &UserWithTokens| {
                html!{ { item.user.email.clone().unwrap_or_default() } }
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                a.user.email.cmp(&b.user.email)
            })
            .into(),

        DataTableColumn::new(tr!("Comment"))
            .flex(1)
            .render(|item: &UserWithTokens| {
                html!{ { item.user.comment.clone().unwrap_or_default() } }
            })
            .sorter(|a: &UserWithTokens, b: &UserWithTokens| {
                a.user.comment.cmp(&b.user.comment)
            })
            .into(),
    ]);
}

fn columns() -> Rc<Vec<DataTableHeader<UserWithTokens>>> {
    COLUMNS.with(Rc::clone)
}

fn password_change_input_panel(_form_ctx: &FormContext) -> Html {
    InputPanel::new()
        .padding(4)
        .with_field(
            tr!("User name"),
            Field::new()
                .name("userid")
                .required(true)
                .disabled(true)
                .schema(&Username::API_SCHEMA)
                .submit(false),
        )
        .with_field(
            tr!("Password"),
            Field::new()
                .name("password")
                .required(true)
                .schema(&PASSWORD_SCHEMA)
                .input_type(InputType::Password),
        )
        .with_field(
            tr!("Confirm password"),
            Field::new()
                .name("confirm_password")
                .required(true)
                .submit(false)
                .input_type(InputType::Password),
        )
        .into()
}

fn add_user_input_panel(
    form_ctx: &FormContext,
    product_realm: &Option<AttrValue>,
    date_format: &AttrValue,
) -> Html {
    let realm = form_ctx.read().get_field_text("realm");
    let is_product_realm = product_realm
        .as_deref()
        .map(|p| p == realm)
        .unwrap_or_default();

    // The grid pairs the n-th left with the n-th right field, so add fields strictly in
    // semantic pairs; a lone left field would knock every following right field into the
    // wrong row.
    let mut panel = InputPanel::new()
        .padding(4)
        .with_field(
            tr!("User name"),
            Field::new()
                .name("username")
                .required(true)
                .autofocus(true)
                .schema(&Username::API_SCHEMA)
                .submit(false),
        )
        .with_right_field(
            tr!("Realm"),
            RealmSelector::new()
                .name("realm")
                .required(true)
                .submit(false),
        );

    if is_product_realm {
        panel = panel
            .with_field(
                tr!("Password"),
                Field::new()
                    .name("password")
                    .required(true)
                    .schema(&PASSWORD_SCHEMA)
                    .input_type(InputType::Password),
            )
            .with_right_field(
                tr!("Confirm password"),
                Field::new()
                    .name("confirm_password")
                    .required(true)
                    .submit(false)
                    .input_type(InputType::Password),
            );
    }

    panel
        .with_field(tr!("First name"), Field::new().name("firstname"))
        .with_right_field(tr!("Last name"), Field::new().name("lastname"))
        .with_field(
            tr!("EMail"),
            Field::new()
                .name("email")
                .input_type(InputType::Email)
                .validate(validate_email),
        )
        .with_right_field(tr!("Enabled"), Checkbox::new().name("enable").default(true))
        .with_field(
            tr!("Expire date"),
            DateField::new()
                .name("expire-date")
                .format(date_format.clone())
                .submit_format("Y-m-d")
                .placeholder(tr!("never")),
        )
        .with_right_field(
            tr!("Expire time"),
            Field::new()
                .name("expire-time")
                .placeholder("HH:MM")
                .validate(validate_time),
        )
        .with_large_field(tr!("Comment"), Field::new().name("comment"))
        .into()
}

fn edit_user_input_panel(_form_ctx: &FormContext, date_format: &AttrValue) -> Html {
    InputPanel::new()
        .padding(4)
        .with_field(
            tr!("User name"),
            Field::new()
                .name("userid")
                .required(true)
                .disabled(true)
                .schema(&Username::API_SCHEMA)
                .submit(false),
        )
        // balance the lone user name row so the semantic pairs below stay aligned
        .with_right_custom_child(html! {})
        .with_field(tr!("First name"), Field::new().name("firstname"))
        .with_right_field(tr!("Last name"), Field::new().name("lastname"))
        .with_field(
            tr!("EMail"),
            Field::new()
                .name("email")
                .input_type(InputType::Email)
                .validate(validate_email),
        )
        .with_right_field(tr!("Enabled"), Checkbox::new().name("enable").default(true))
        .with_field(
            tr!("Expire date"),
            DateField::new()
                .name("expire-date")
                .format(date_format.clone())
                .submit_format("Y-m-d")
                .placeholder(tr!("never")),
        )
        .with_right_field(
            tr!("Expire time"),
            Field::new()
                .name("expire-time")
                .placeholder("HH:MM")
                .validate(validate_time),
        )
        .with_large_field(tr!("Comment"), Field::new().name("comment").autofocus(true))
        .into()
}
