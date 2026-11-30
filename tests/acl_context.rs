use std::rc::Rc;

use proxmox_yew_comp::{AclContext, AclResolver};

struct Snapshot;

impl AclResolver for Snapshot {
    fn check_privs(&self, path: &[&str], required: u64) -> bool {
        path == ["a", "b"] && required & 2 != 0
    }

    fn any_privs_below(&self, path: &[&str], required: u64) -> bool {
        path == ["a"] && required & 4 != 0
    }
}

#[test]
fn product_snapshot() {
    let resolver = Rc::new(Snapshot);
    let context = AclContext::from_resolver(resolver.clone());
    assert!(context == AclContext::from_resolver(resolver));
    assert!(context != AclContext::from_resolver(Rc::new(Snapshot)));
    assert!(context.check_privs(&["a", "b"], 3));
    assert!(!context.check_privs(&["a"], 2));
    assert!(context.any_privs_below(&["a"], 6));
    assert!(!context.any_privs_below(&["a", "b"], 4));
}
