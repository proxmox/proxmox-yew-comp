use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use yew::prelude::*;

use proxmox_access_control::acl::AclTree;
use proxmox_access_control::types::{AclListItem, AclUgidType};
use pwt::state::PersistentState;
use pwt::AsyncAbortGuard;

use pbs_api_types::Authid;

use crate::CLIENT;

type TreeUpdate = Callback<Rc<AclTree>>;

thread_local! {
    // Set by the current `AclContextProvider`, only one `AclContextProvider` should be used at a
    // time. `LocalAclTree::load()` will use this callback, if present, to inform the `AclContext`
    // that a new `AclTree` has been loaded. If the tree is different from the previously used
    // tree, all components using the `AclContext` will be re-rendered with the new information.
    static ACL_TREE_UPDATE_CB: RefCell<Option<TreeUpdate>> = const { RefCell::new(None) };
    static LOAD_GENERATION: Cell<u64> = const { Cell::new(0) };
}

/// Permission queries for products whose effective privileges cannot be read from a local ACL tree.
pub trait AclResolver {
    /// Return whether the current user has any of `required` at `path`.
    fn check_privs(&self, path: &[&str], required: u64) -> bool;

    /// Return whether the current user has any of `required` below `path`.
    fn any_privs_below(&self, path: &[&str], required: u64) -> bool;
}

#[derive(Clone)]
enum AclSource {
    Local(UseReducerHandle<LocalAclTree>),
    Product(Rc<dyn AclResolver>),
}

#[derive(Clone)]
pub struct AclContext(AclSource);

impl AclContext {
    /// Refresh the mounted local ACL provider for the current identity. Without a local provider
    /// no request is made. Load failures are logged and leave the last snapshot intact.
    pub async fn reload_local_tree() {
        LocalAclTree::load().await;
    }

    /// Supply an immutable permission snapshot without loading or persisting a local ACL tree.
    /// Use the same `Rc` while answers are unchanged and replace it to notify context consumers.
    /// The product must replace or clear the resolver on logout or user switch.
    pub fn from_resolver(resolver: Rc<dyn AclResolver>) -> Self {
        Self(AclSource::Product(resolver))
    }

    /// Check whether a user has any of the specified privileges at a given ACL path.
    ///
    /// # Panics
    ///
    /// The local provider requires `proxmox_access_control::init::init_access_config`.
    pub fn check_privs(&self, path: &[&str], required_privs: u64) -> bool {
        match &self.0 {
            AclSource::Local(tree) => tree.check_privs(path, required_privs),
            AclSource::Product(resolver) => resolver.check_privs(path, required_privs),
        }
    }

    /// Allows checking whether a user has any of the specified privileges under a certain ACL path.
    ///
    /// # Panics
    ///
    /// The local provider requires `proxmox_access_control::init::init_access_config`.
    pub fn any_privs_below(&self, path: &[&str], required_privs: u64) -> bool {
        match &self.0 {
            AclSource::Local(tree) => tree.any_privs_below(path, required_privs),
            AclSource::Product(resolver) => resolver.any_privs_below(path, required_privs),
        }
    }
}

impl PartialEq for AclContext {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (AclSource::Local(a), AclSource::Local(b)) => a == b,
            (AclSource::Product(a), AclSource::Product(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Properties, Debug, PartialEq)]
pub struct AclContextProviderProps {
    #[prop_or_default]
    pub children: Html,
}

#[function_component]
pub fn AclContextProvider(props: &AclContextProviderProps) -> Html {
    let reduce_handle = use_reducer_eq(LocalAclTree::new);
    let dispatcher = reduce_handle.dispatcher();
    use_effect_with((), move |_| {
        let callback = Callback::from(move |tree| dispatcher.dispatch(tree));
        ACL_TREE_UPDATE_CB.with_borrow_mut(|cb| *cb = Some(callback.clone()));
        let load = AsyncAbortGuard::spawn(LocalAclTree::load());
        move || {
            drop(load);
            ACL_TREE_UPDATE_CB.with_borrow_mut(|cb| {
                if cb.as_ref() == Some(&callback) {
                    *cb = None;
                    LOAD_GENERATION.set(LOAD_GENERATION.get() + 1);
                }
            });
        }
    });

    let context = AclContext(AclSource::Local(reduce_handle));

    html!(
        <ContextProvider<AclContext> context={context} >
            {props.children.clone()}
        </ContextProvider<AclContext>>
    )
}

#[derive(Clone, PartialEq)]
pub(crate) struct LocalAclTree {
    acl_tree: Rc<AclTree>,
}

impl LocalAclTree {
    const LOCAL_KEY: &str = "ProxmoxLocalAclTree";

    /// Create a new `LocalAclTree` from the local storage. If no previous tree was persisted, an
    /// empty tree will be used by default.
    fn new() -> Self {
        let saved_tree: PersistentState<SavedAclNodes> = PersistentState::new(Self::LOCAL_KEY);

        LocalAclTree {
            acl_tree: Rc::new((&saved_tree.into_inner()).into()),
        }
    }

    fn check_privs(&self, path: &[&str], required_privs: u64) -> bool {
        let Some(auth_id) = Self::get_current_authid() else {
            log::error!("Could not get current user's authid, cannot check permissions.");
            return false;
        };

        self.acl_tree
            .check_privs(&auth_id, path, required_privs, true)
            .is_ok()
    }

    fn any_privs_below(&self, path: &[&str], required_privs: u64) -> bool {
        let Some(auth_id) = Self::get_current_authid() else {
            log::error!("Could not get current user's authid, cannot check permissions.");
            return false;
        };

        self.acl_tree
            .any_privs_below(&auth_id, path, required_privs)
            .unwrap_or_default()
    }

    /// Loads the currently logged in user's ACL list entries and assembles a local ACL tree. On
    /// successful load, a copy will be persisted to local storage. If `ACL_TREE_UPDATE_CB`
    /// contains a callback, it will be used to update the current `AclContext`.
    pub(crate) async fn load() {
        let generation = LOAD_GENERATION.get() + 1;
        LOAD_GENERATION.set(generation);
        // without a mounted AclContextProvider nothing consumes the tree, and products without
        // the shared proxmox-access-control API reject the all-for-authid parameter
        let Some(callback) = ACL_TREE_UPDATE_CB.with_borrow(Clone::clone) else {
            return;
        };

        let Some(authid) = Self::get_current_authid() else {
            log::error!("Could not get current Authid, please login first.");
            return;
        };

        let nodes: Vec<AclListItem> =
            match crate::http_get("/access/acl?all-for-authid=true", None).await {
                Ok(nodes) => nodes,
                Err(e) => {
                    log::error!("Could not load acl tree - {e:#}");
                    return;
                }
            };

        // Login and ticket refresh can outlive the provider or the identity that started the load.
        if generation != LOAD_GENERATION.get()
            || !ACL_TREE_UPDATE_CB.with_borrow(|cb| cb.as_ref() == Some(&callback))
            || Self::get_current_authid().as_ref() != Some(&authid)
        {
            return;
        }

        let to_save = SavedAclNodes {
            authid: Some(authid),
            nodes,
        };

        callback.emit(Rc::new((&to_save).into()));

        let mut saved_tree: PersistentState<SavedAclNodes> = PersistentState::new(Self::LOCAL_KEY);
        saved_tree.update(to_save);
    }

    fn get_current_authid() -> Option<Authid> {
        let authid = CLIENT.with_borrow(|t| t.get_auth())?;
        authid.userid.parse::<Authid>().ok()
    }
}

impl Reducible for LocalAclTree {
    type Action = Rc<AclTree>;

    fn reduce(self: Rc<Self>, action: Self::Action) -> Rc<Self> {
        Rc::new(Self { acl_tree: action })
    }
}

#[derive(Deserialize, Serialize, PartialEq, Clone, Default)]
struct SavedAclNodes {
    authid: Option<Authid>,
    nodes: Vec<AclListItem>,
}

impl From<&SavedAclNodes> for AclTree {
    fn from(value: &SavedAclNodes) -> Self {
        let mut tree = AclTree::new();

        if let Some(ref authid) = value.authid {
            for entry in &value.nodes {
                match entry.ugid_type {
                    AclUgidType::User => {
                        tree.insert_user_role(&entry.path, authid, &entry.roleid, entry.propagate)
                    }
                    AclUgidType::Group => tree.insert_group_role(
                        &entry.path,
                        &entry.ugid,
                        &entry.roleid,
                        entry.propagate,
                    ),
                }
            }
        }

        tree
    }
}
