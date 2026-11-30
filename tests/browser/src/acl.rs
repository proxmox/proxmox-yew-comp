use std::collections::HashMap;
use std::sync::LazyLock;

use proxmox_access_control::init::{init_access_config, AccessControlConfig};
use proxmox_yew_comp::{http_login, AclContext, AclContextProvider};
use pwt::prelude::*;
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

#[function_component]
fn Probe() -> Html {
    let context = use_context::<AclContext>().unwrap();
    let allowed = context.check_privs(&["object"], 3) && context.any_privs_below(&["object"], 3);
    html! { <output id="answer">{ allowed.to_string() }</output> }
}

#[function_component]
pub fn ProviderTest() -> Html {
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
    Dialog::new("ACL context")
        .with_child(html! { <>
            <button onclick={switch}>{"Switch provider"}</button>
            <button onclick={login}>{"Login"}</button>
            <button onclick={refresh}>{"Refresh"}</button>
            <pre id="events" />
            if *local {
                <AclContextProvider><Probe /></AclContextProvider>
            }
        </> })
        .into()
}
