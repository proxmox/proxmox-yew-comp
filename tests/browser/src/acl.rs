use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use proxmox_access_control::init::{init_access_config, AccessControlConfig};
use proxmox_yew_comp::{
    http_login, AclContext, AclContextProvider, AclEdit, AclPathCandidate, AclPathSelector,
    AclResolver, AclView,
};
use pwt::prelude::*;
use pwt::widget::form::{Form, FormContext};
use pwt::widget::Dialog;

struct Config;

impl AccessControlConfig for Config {
    fn privileges(&self) -> &HashMap<&str, u64> {
        static PRIVS: LazyLock<HashMap<&str, u64>> = LazyLock::new(|| HashMap::from([("Read", 1)]));
        &PRIVS
    }

    fn roles(&self) -> &HashMap<&str, (u64, &str)> {
        static ROLES: LazyLock<HashMap<&str, (u64, &str)>> =
            LazyLock::new(|| HashMap::from([("Reader", (1, ""))]));
        &ROLES
    }
}

struct Empty;

impl AclResolver for Empty {
    fn check_privs(&self, _: &[&str], _: u64) -> bool {
        false
    }

    fn any_privs_below(&self, _: &[&str], _: u64) -> bool {
        false
    }
}

#[function_component]
fn Probe() -> Html {
    let context = use_context::<AclContext>().unwrap();
    let allowed = context.check_privs(&["object"], 3) && context.any_privs_below(&["object"], 3);
    html! { <output id="answer">{ allowed.to_string() }</output> }
}

#[function_component]
pub fn PickerTest() -> Html {
    let source = use_state(|| "Empty");
    let form = use_state(FormContext::new);
    let sources = ["Empty", "Endpoint", "Catalog"].into_iter().map(|name| {
        let source = source.clone();
        html! { <button onclick={move |_| source.set(name)}>{name}</button> }
    });
    let candidates = match *source {
        "Empty" => Some(Rc::new(Vec::new())),
        "Endpoint" => None,
        _ => Some(Rc::new(vec![
            AclPathCandidate {
                path: "/object/first".into(),
                label: "Site / West".into(),
            },
            AclPathCandidate {
                path: "/object/second".into(),
                label: "Site / East".into(),
            },
            AclPathCandidate {
                path: "/object/first".into(),
                label: "Duplicate".into(),
            },
        ])),
    };
    let submit = {
        let form = form.clone();
        Callback::from(move |_| super::record(form.get_submit_data()["path"].as_str().unwrap()))
    };
    Dialog::new("ACL path")
        .with_child(html! { <>{for sources}</> })
        .with_child(
            Form::new().form_context((*form).clone()).with_child(
                AclPathSelector::default()
                    .name("path")
                    .default_path("/default")
                    .candidates(candidates),
            ),
        )
        .with_child(html! { <><button onclick={submit}>{"Submit"}</button><pre id="events" /></> })
        .into()
}

#[function_component]
pub fn ViewTest() -> Html {
    let mode = use_state(|| "Empty");
    let buttons = ["Empty", "Single", "Several", "Poll", "Add only"]
        .into_iter()
        .map(|name| {
            let mode = mode.clone();
            html! { <button onclick={move |_| mode.set(name)}>{name}</button> }
        });
    let mut list = AclView::new()
        .acl_path("/single")
        .auto_reload_interval((*mode == "Poll").then_some(100))
        .allow_remove(*mode == "Single");
    match *mode {
        "Empty" => list.set_exact_paths(Rc::new(Vec::new())),
        "Single" => (),
        _ => list.set_exact_paths(Rc::new(vec!["/two".into(), "/one".into()])),
    }
    if *mode == "Add only" {
        list.add_acl_edit_menu_entry(
            "User",
            "fa fa-user",
            AclEdit::new("Path", AclPathSelector::new().default_path("/two")),
        );
    }
    Dialog::new("ACL entries")
        .width(650)
        .height(450)
        .with_child(html! { <>{for buttons}</> })
        .with_child(list)
        .into()
}

#[function_component]
pub fn ResolverTest() -> Html {
    let local = use_state(|| {
        init_access_config(&Config).unwrap();
        true
    });
    let switch = {
        let local = local.clone();
        Callback::from(move |_| local.set(!*local))
    };
    let login = Callback::from(|_| {
        yew::platform::spawn_local(async {
            http_login("user", "test", "pam").await.unwrap();
            super::record("login");
        });
    });
    let refresh = Callback::from(|_| {
        yew::platform::spawn_local(async {
            AclContext::reload_local_tree().await;
            super::record("refresh");
        });
    });
    let product = use_memo((), |_| AclContext::from_resolver(Rc::new(Empty)));
    Dialog::new("ACL context")
        .with_child(html! { <>
            <button onclick={switch}>{"Switch provider"}</button>
            <button onclick={login}>{"Login"}</button>
            <button onclick={refresh}>{"Refresh"}</button>
            <pre id="events" />
            if *local {
                <AclContextProvider><Probe /></AclContextProvider>
            } else {
                <ContextProvider<AclContext> context={(*product).clone()}>
                    <Probe />
                </ContextProvider<AclContext>>
            }
        </> })
        .into()
}
