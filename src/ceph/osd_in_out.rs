use anyhow::Error;
use serde_json::Value;

use pwt::prelude::*;

use crate::ConfirmButton;

/// Reversible membership action for a Ceph OSD (`in` or `out`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CephOsdAction {
    /// Mark an out OSD back in so Ceph places data on it again.
    In,
    /// Mark an in OSD out so Ceph migrates its data to other OSDs.
    Out,
}

impl CephOsdAction {
    /// Short toolbar button label for the action.
    pub fn label(self) -> String {
        match self {
            Self::In => tr!("In"),
            Self::Out => tr!("Out"),
        }
    }

    /// Font Awesome icon class matching the button label.
    pub fn icon_class(self) -> &'static str {
        match self {
            Self::In => "fa fa-circle",
            Self::Out => "fa fa-circle-o",
        }
    }

    /// Trailing API path segment (`in` or `out`) appended to `<base_url>/{osdid}/`.
    pub fn api_segment(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
        }
    }

    /// Whether this action can be applied to an OSD whose current `in` state is `in_cluster`.
    pub fn applies_to(self, in_cluster: bool) -> bool {
        match self {
            Self::In => !in_cluster,
            Self::Out => in_cluster,
        }
    }

    /// Confirmation prompt describing what marking `osd_name` in or out does.
    ///
    /// Pass `cluster` when managing multiple clusters so the prompt names the target cluster.
    pub fn confirm_message(self, osd_name: &str, cluster: Option<&str>) -> String {
        match (self, cluster) {
            (Self::In, Some(cluster)) => tr!(
                "Mark {0} of Ceph cluster '{1}' in? Ceph then places data on it.",
                osd_name,
                cluster
            ),
            (Self::Out, Some(cluster)) => tr!(
                "Mark {0} of Ceph cluster '{1}' out? Ceph then moves its data to other OSDs.",
                osd_name,
                cluster
            ),
            (Self::In, None) => tr!("Mark {0} in? Ceph then places data on it.", osd_name),
            (Self::Out, None) => {
                tr!(
                    "Mark {0} out? Ceph then moves its data to other OSDs.",
                    osd_name
                )
            }
        }
    }

    /// Endpoint URL (`<base_url>/{osdid}/<in|out>`) for executing the action.
    pub fn url(self, base_url: &str, osdid: i64) -> String {
        format!(
            "{}/{osdid}/{}",
            base_url.trim_end_matches('/'),
            self.api_segment()
        )
    }

    /// Preconfigured [`ConfirmButton`] for this action, disabled when `osd_name` is `None`.
    pub fn confirm_button(self, osd_name: Option<&str>, cluster: Option<&str>) -> ConfirmButton {
        let mut button = ConfirmButton::new(self.label())
            .icon_class(self.icon_class())
            .disabled(osd_name.is_none());
        if let Some(osd_name) = osd_name {
            button = button.confirm_message(self.confirm_message(osd_name, cluster));
        }
        button
    }

    /// POST `<base_url>/{osdid}/<in|out>` without parameters.
    pub async fn execute(self, base_url: &str, osdid: i64) -> Result<(), Error> {
        let _: Value = crate::http_post(self.url(base_url, osdid), None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::CephOsdAction;

    #[test]
    fn osd_action_urls_and_applicability() {
        assert_eq!(
            CephOsdAction::In.url("/nodes/pve1/ceph/osd", 3),
            "/nodes/pve1/ceph/osd/3/in"
        );
        assert_eq!(
            CephOsdAction::Out.url("/ceph/clusters/fsid1/osd/", 5),
            "/ceph/clusters/fsid1/osd/5/out"
        );

        assert!(CephOsdAction::In.applies_to(false));
        assert!(!CephOsdAction::In.applies_to(true));
        assert!(CephOsdAction::Out.applies_to(true));
        assert!(!CephOsdAction::Out.applies_to(false));
    }

    #[test]
    fn osd_action_confirm_messages() {
        assert_eq!(
            CephOsdAction::In.confirm_message("osd.2", Some("ceph-a")),
            "Mark osd.2 of Ceph cluster 'ceph-a' in? Ceph then places data on it."
        );
        assert_eq!(
            CephOsdAction::Out.confirm_message("osd.2", None),
            "Mark osd.2 out? Ceph then moves its data to other OSDs."
        );
    }
}
