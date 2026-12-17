//! The interface between the app and an issue tracker (GitHub Projects, later Jira).
//! The app only talks to a `dyn Backend`; it never calls a tracker's API directly.

use crate::model::{Comment, Item, Milestone, Project};
use anyhow::Result;
use std::future::Future;
use std::pin::Pin;

/// A boxed future, so `Backend` can be used as a trait object.
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

/// What changed remotely since the last refresh (see `Backend::poll`).
#[derive(Debug, Default)]
pub struct Delta {
    /// Issues changed in the polled window, mapped like a full load (no order).
    pub changed: Vec<Item>,
    /// Ids of all issues in scope, if asked for: to notice issues that came or went.
    pub keys: Option<Vec<String>>,
    /// Rank values of all issues in scope (id → rank), when a rank changed: a move can
    /// change the rank values of other issues, too (Jira), without touching `updated`.
    pub ranks: Option<Vec<(String, String)>>,
    /// More changes than one request returns: a full reload is cheaper.
    pub too_many: bool,
}

/// Result of an op the sync worker didn't send because an earlier one failed.
pub const NOT_SENT: &str = "not sent: an earlier change failed";

pub trait Backend: Send + Sync {
    /// Shown while loading and in errors, e.g. `example-org/projects/3`.
    fn name(&self) -> String;
    /// Base of the local cache file names, e.g. `example-org-3`. Must stay stable:
    /// the cached project, the groups and the UI state are stored under it.
    fn cache_key(&self) -> String;
    /// Load the whole project: items in the tracker's order plus the metadata the
    /// panels need.
    fn load(&self) -> BoxFut<'_, Project>;
    /// Comments of one issue (`content_id` as in `Item::content_id`).
    fn comments<'a>(&'a self, content_id: &'a str) -> BoxFut<'a, Vec<Comment>>;
    /// Run a `RemoteOp::CreateIssue`.
    fn create_issue<'a>(&'a self, op: &'a RemoteOp) -> BoxFut<'a, Created>;
    fn create_milestone<'a>(&'a self, repo: &'a str, title: &'a str, due: Option<&'a str>) -> BoxFut<'a, Milestone>;
    /// Run any other `RemoteOp`.
    fn execute<'a>(&'a self, op: &'a RemoteOp) -> BoxFut<'a, ()>;
    /// Why nothing may be changed, if so. The app refuses every edit up front, and a
    /// read-only backend also rejects every write it is handed.
    fn read_only(&self) -> Option<&'static str> {
        None
    }
    /// For a read-only backend with a few allowed writes: may `field` of the issue
    /// with this `content_id` be changed? Checked before the local change is made;
    /// the backend checks again before sending.
    fn check_write(&self, _content_id: &str, _field: &str) -> Result<(), String> {
        Err("read-only".into())
    }
    /// The description of this issue is a conversion of the tracker's markup (Jira wiki
    /// → markdown) and saving it would change parts the user didn't edit: those lines
    /// (`- ` as now, `+ ` as sent), so the app can ask first. None: nothing is lost.
    fn body_loss(&self, _content_id: &str) -> Option<Vec<String>> {
        None
    }
    /// Does every write compare the issue with the tracker first and refuse it when
    /// someone else changed it since it was loaded? If not, the app refuses an undo of
    /// an issue whose fields changed since the edit (it would overwrite that change).
    fn refuses_stale_writes(&self) -> bool {
        false
    }
    /// Writes per minute before the app asks for confirmation (None: no limit).
    fn writes_per_minute(&self) -> Option<usize> {
        None
    }
    /// Short description of the write mode for the footer, e.g. "titles · dry run".
    fn write_mode(&self) -> Option<String> {
        None
    }
    /// People a mention can name, as (name shown, login; None when two people share
    /// that name). `None`: the tracker shows logins anyway (GitHub), the app takes them
    /// from the loaded issues.
    fn mention_people(&self) -> Option<Vec<(String, Option<String>)>> {
        None
    }
    /// Incremental refresh: issues changed in about the last `minutes` minutes, and with
    /// `keys` the ids of all issues in scope. `None`: not supported (the app relies on
    /// the full reload). Read-only.
    fn poll(&self, _minutes: u32, _keys: bool) -> BoxFut<'_, Option<Delta>> {
        Box::pin(async { Ok(None) })
    }
    /// The app has shown these remote versions of issues (from `poll`): writes compare
    /// against them from now on.
    fn merged(&self, _items: &[Item]) {}
    /// The versions an issue gets when its milestone becomes `to` (for trackers whose
    /// milestone is one of several versions, e.g. Jira Fix Versions with a pattern and a
    /// paired version). `Ok(None)`: the milestone is a single value (GitHub).
    fn versions_after(&self, _content_id: &str, _current: &[String], _to: Option<&str>) -> Result<Option<Vec<String>>, String> {
        Ok(None)
    }
}

/// Remote mutations. Executed sequentially by the sync worker.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum RemoteOp {
    /// Create an issue, add it to the project, set its status and position.
    /// `temp_item` / `temp_content` are local placeholder ids; later ops may use
    /// them and are translated by the worker once the issue exists.
    CreateIssue {
        temp_item: String,
        temp_content: String,
        repo_id: String,
        title: String,
        body: String,
        milestone_id: Option<String>,
        issue_type_id: Option<String>,
        label_ids: Vec<String>,
        project_id: String,
        /// (field id, option id)
        status: Option<(String, String)>,
        after_id: Option<String>,
        /// The section (status / board column) the issue was created in, for backends
        /// that set the status afterwards (Jira: a transition).
        section: Option<String>,
    },
    SetSelect {
        project_id: String,
        item_id: String,
        field_id: String,
        option_id: Option<String>,
    },
    SetMilestone {
        content_id: String,
        is_pr: bool,
        milestone_id: Option<String>,
    },
    /// Organization issue type (None clears it). Issues only.
    SetIssueType {
        content_id: String,
        type_id: Option<String>,
    },
    AddLabels {
        content_id: String,
        label_ids: Vec<String>,
    },
    /// Versions (by name) to add to and remove from an issue (Jira Fix Versions: the
    /// milestone and its paired version). Other versions stay.
    SetVersions {
        content_id: String,
        add: Vec<String>,
        remove: Vec<String>,
    },
    RemoveLabels {
        content_id: String,
        label_ids: Vec<String>,
    },
    SetClosed {
        content_id: String,
        is_pr: bool,
        closed: bool,
        not_planned: bool,
    },
    Move {
        project_id: String,
        item_id: String,
        after_id: Option<String>,
        /// The item that follows at the new place (for trackers that need "before Y"
        /// when there is no "after", e.g. Jira at the top of the list).
        #[serde(default)]
        before_id: Option<String>,
    },
    UpdateText {
        content_id: String,
        is_pr: bool,
        title: String,
        body: String,
    },
    AddComment {
        content_id: String,
        body: String,
    },
    /// Link two issues (Jira issue link): "`content_id` <outward> `other`" when
    /// `outward`, else "`content_id` <inward> `other`". `link_type` is the type's name
    /// as the tracker lists it. A link is never deleted, so it has no undo.
    AddLink {
        content_id: String,
        other: String,
        link_type: String,
        outward: bool,
    },
    /// Assign an issue to a person (display name, as shown) or to nobody.
    SetAssignee {
        content_id: String,
        to: Option<String>,
    },
    /// Move an issue into a board column (Jira: a workflow transition).
    Transition {
        content_id: String,
        to: String,
    },
    /// GraphQL can't close milestones; this goes through REST.
    SetMilestoneOpen {
        repo: String,
        number: u64,
        open: bool,
    },
}

/// Result of creating an issue.
#[derive(Clone, Debug)]
pub struct Created {
    pub item_id: String,
    pub content_id: String,
    pub number: u64,
    pub url: String,
    /// The tracker's key (Jira: `PROJ-123`).
    pub key: Option<String>,
    /// The issue as the tracker has it now (Jira), to replace the placeholder.
    pub item: Option<crate::model::Item>,
}

impl RemoteOp {
    /// The fields that name an issue (item or content id) and so may hold the placeholder
    /// id of an issue created earlier in this session. Titles, bodies, comments, labels
    /// and other ids never do.
    fn issue_ids_mut(&mut self) -> Vec<&mut String> {
        match self {
            RemoteOp::CreateIssue { after_id, .. } => after_id.iter_mut().collect(),
            RemoteOp::SetSelect { item_id, .. } => vec![item_id],
            RemoteOp::Move { item_id, after_id, before_id, .. } => {
                let mut v = vec![item_id];
                v.extend(after_id.iter_mut());
                v.extend(before_id.iter_mut());
                v
            }
            RemoteOp::AddLink { content_id, other, .. } => vec![content_id, other],
            RemoteOp::SetMilestone { content_id, .. }
            | RemoteOp::SetIssueType { content_id, .. }
            | RemoteOp::AddLabels { content_id, .. }
            | RemoteOp::SetVersions { content_id, .. }
            | RemoteOp::RemoveLabels { content_id, .. }
            | RemoteOp::SetClosed { content_id, .. }
            | RemoteOp::UpdateText { content_id, .. }
            | RemoteOp::AddComment { content_id, .. }
            | RemoteOp::SetAssignee { content_id, .. }
            | RemoteOp::Transition { content_id, .. } => vec![content_id],
            RemoteOp::SetMilestoneOpen { .. } => vec![],
        }
    }

    /// Replace placeholder ids (from issues created earlier in this session) by real ones,
    /// in the fields that name an issue only.
    pub fn translate(mut self, ids: &std::collections::HashMap<String, String>) -> RemoteOp {
        for id in self.issue_ids_mut() {
            if let Some(real) = ids.get(id.as_str()) {
                *id = real.clone();
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the fields that name an issue are translated: a title, body or comment that
    /// happens to equal a placeholder id stays as typed.
    #[test]
    fn translate_touches_issue_ids_only() {
        let ids: std::collections::HashMap<String, String> =
            [("new-1".to_string(), "PROJ-7".to_string()), ("item-1".to_string(), "PVTI_9".to_string())].into();
        let RemoteOp::AddComment { content_id, body } = RemoteOp::AddComment { content_id: "new-1".into(), body: "new-1".into() }.translate(&ids)
        else {
            unreachable!()
        };
        assert_eq!((content_id.as_str(), body.as_str()), ("PROJ-7", "new-1"));
        let RemoteOp::UpdateText { content_id, title, body, .. } =
            RemoteOp::UpdateText { content_id: "new-1".into(), is_pr: false, title: "new-1".into(), body: "item-1".into() }.translate(&ids)
        else {
            unreachable!()
        };
        assert_eq!((content_id.as_str(), title.as_str(), body.as_str()), ("PROJ-7", "new-1", "item-1"));
        let op = RemoteOp::Move { project_id: "item-1".into(), item_id: "item-1".into(), after_id: Some("item-1".into()), before_id: None };
        let RemoteOp::Move { project_id, item_id, after_id, .. } = op.translate(&ids) else { unreachable!() };
        assert_eq!((project_id.as_str(), item_id.as_str(), after_id.as_deref()), ("item-1", "PVTI_9", Some("PVTI_9")));
        let op = RemoteOp::AddLink { content_id: "PROJ-1".into(), other: "new-1".into(), link_type: "new-1".into(), outward: true };
        let RemoteOp::AddLink { other, link_type, .. } = op.translate(&ids) else { unreachable!() };
        assert_eq!((other.as_str(), link_type.as_str()), ("PROJ-7", "new-1"));
    }
}
