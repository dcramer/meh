use crate::{icons, thread_info};
use meh_client::{
    filter_threshold::is_many,
    formatting::sentence,
    spaces::{self, NewSpace, Promoting},
};
use meh_link::api::{
    Index,
    spaces::{CreateSpace, can_link},
};
use meh_proto::id::{DeviceId, ProjectId, SpaceId, ThreadId};
use serde::Deserialize;
use serde_json::{Value, json};

const EXAMPLE_NAME: &str = "Home";

fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Default, Deserialize)]
pub struct SpaceFormUpdate {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub device: Option<DeviceId>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub group: Option<Option<String>>,
    #[serde(default)]
    pub toggle_project: Option<ProjectId>,
}

struct OpenForm {
    id: u64,
    new: NewSpace,
    promoting: Option<Promoting>,
    submitting: bool,
    error: Option<String>,
}

#[derive(Default)]
pub struct SpaceForm {
    next_id: u64,
    open: Option<OpenForm>,
    told: Option<Value>,
}

impl SpaceForm {
    pub fn open_create(&mut self, index: &Index, now_ms: u64) -> Result<(), String> {
        if !spaces::can_create(index) {
            return Err(spaces::NO_DEVICE.to_owned());
        }
        self.next_id += 1;
        self.open = Some(OpenForm {
            id: self.next_id,
            new: NewSpace::on(index, now_ms),
            promoting: None,
            submitting: false,
            error: None,
        });
        Ok(())
    }

    pub fn open_promote(
        &mut self,
        index: &Index,
        thread: ThreadId,
        now_ms: u64,
    ) -> Result<(), String> {
        let Some((new, promoting)) = spaces::promoted_new_space(index, thread, now_ms) else {
            return Err("That thread can't be promoted to a Space.".to_owned());
        };
        self.next_id += 1;
        self.open = Some(OpenForm {
            id: self.next_id,
            new,
            promoting: Some(promoting),
            submitting: false,
            error: None,
        });
        Ok(())
    }

    pub fn update(&mut self, index: &Index, change: SpaceFormUpdate) {
        let Some(form) = self.open.as_mut().filter(|form| !form.submitting) else {
            return;
        };
        let mut changed = false;
        if let Some(name) = change.name {
            form.new.name = name;
            changed = true;
        }
        if let Some(device) = change.device {
            form.new.pick_device(index, device);
            changed = true;
        }
        if let Some(group) = change.group {
            let group_locked = form
                .new
                .device
                .is_some_and(|device| spaces::group_of_device(index, device).is_some());
            if !group_locked {
                form.new.pick_group(index, group);
                changed = true;
            }
        }
        if let Some(project) = change.toggle_project
            && (form.new.linked_projects.contains(&project)
                || can_link(&index.state, form.new.group.as_ref(), project))
        {
            form.new.toggle_project(project);
            changed = true;
        }
        if changed {
            form.error = None;
        }
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    pub fn close_if(&mut self, id: u64) -> bool {
        if self.open.as_ref().is_some_and(|form| form.id == id) {
            self.open = None;
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self) -> Option<Value> {
        self.open = None;
        let closed = json!({"heard": "space_form", "form": Value::Null});
        let was_open = self
            .told
            .as_ref()
            .is_some_and(|told| !told["form"].is_null());
        self.told = None;
        was_open.then_some(closed)
    }

    pub fn begin_submit(
        &mut self,
        index: &Index,
        can_operate: bool,
    ) -> Result<(u64, CreateSpace, Option<Promoting>), (bool, String)> {
        let Some(form) = self.open.as_mut() else {
            return Err((false, "The space form isn't open.".to_owned()));
        };
        if form.submitting {
            return Err((true, "Already creating this space.".to_owned()));
        }
        if !can_operate {
            let why = "Creating spaces isn't allowed for this device.".to_owned();
            form.error = Some(why.clone());
            return Err((true, why));
        }
        form.new.follows(index);
        match form.new.asks(index) {
            Ok(create) => {
                form.submitting = true;
                form.error = None;
                Ok((form.id, create, form.promoting.clone()))
            }
            Err(why) => {
                let why = sentence(&why);
                form.error = Some(why.clone());
                Err((true, why))
            }
        }
    }

    pub fn failed(&mut self, id: u64, error: String, may_have_arrived: bool, now_ms: u64) -> bool {
        let Some(form) = self.open.as_mut().filter(|form| form.id == id) else {
            return false;
        };
        form.submitting = false;
        if !may_have_arrived {
            form.new.id = SpaceId::made_at(now_ms);
        }
        form.error = Some(sentence(&error));
        true
    }

    pub fn cancelled(&mut self, id: u64) {
        if let Some(form) = self.open.as_mut().filter(|form| form.id == id) {
            form.submitting = false;
        }
    }

    #[cfg(test)]
    pub(crate) fn current_space_id(&self) -> Option<SpaceId> {
        self.open.as_ref().map(|form| form.new.id)
    }

    pub fn news(&mut self, index: &Index, can_operate: bool) -> Option<Value> {
        let said = match self.open.as_mut() {
            Some(form) => {
                form.new.follows(index);
                json!({"heard": "space_form", "form": render(index, form, can_operate)})
            }
            None => {
                self.told.as_ref()?;
                json!({"heard": "space_form", "form": Value::Null})
            }
        };
        if self.told.as_ref() == Some(&said) {
            return None;
        }
        self.told = Some(said.clone());
        Some(said)
    }
}

fn render(index: &Index, form: &OpenForm, can_operate: bool) -> Value {
    let owners = spaces::owners(index);
    let devices: Vec<Value> = owners
        .iter()
        .map(|owner| {
            json!({
                "id": owner.device,
                "name": owner.name,
                "icon": thread_info::device_icon(index, owner.device),
            })
        })
        .collect();
    let device = form.new.device;
    let device_name = device.map(|id| index.state.device_name(id));
    let device_icon = device.map(|id| thread_info::device_icon(index, id));
    let can_pick_device = owners.iter().any(|owner| Some(owner.device) != device);
    let search_devices = is_many(devices.len());
    let groups = device
        .map(|id| spaces::groups(index, id))
        .unwrap_or_default();
    let search_groups = is_many(groups.len() + 1);
    let device_group = device.and_then(|id| spaces::group_of_device(index, id));
    let group_locked = device_group.is_some();
    let active_group = device_group.or_else(|| form.new.group.clone());
    let show_group = !groups.is_empty() || group_locked || active_group.is_some();
    let group_label = active_group
        .clone()
        .unwrap_or_else(|| "No group".to_owned());
    let icons = meh_client::project_icon::all(&index.state.projects);
    let linkable = spaces::linkable(index, form.new.group.as_ref());
    let selected_count = linkable
        .iter()
        .filter(|(id, _)| form.new.linked_projects.contains(id))
        .count();
    let linked_projects_label = spaces::linked_projects_label(selected_count);
    let search_linked_projects = is_many(linkable.len());
    let linked_projects: Vec<Value> = linkable
        .into_iter()
        .map(|(id, name)| {
            json!({
                "id": id,
                "name": name,
                "selected": form.new.linked_projects.contains(&id),
                "project_icon": icons.get(&id).map(icons::of_project),
            })
        })
        .collect();
    let promote_note = form.promoting.as_ref().map(|promoting| {
        let title = index
            .threads
            .get(&promoting.thread)
            .map_or(promoting.title.as_str(), |listed| {
                listed.summary.title.as_str()
            });
        let can_adopt = if index.threads.contains_key(&promoting.thread) {
            spaces::can_adopt(&index.threads, promoting.thread)
        } else {
            promoting.can_adopt
        };
        let same_group = form.new.group == promoting.group;
        spaces::promote_note(title, same_group, can_adopt)
    });
    let device_available = device.is_some_and(|id| owners.iter().any(|owner| owner.device == id));
    let runs_directly_on = match device {
        Some(id) if device_available => spaces::runs_directly_on(index, id),
        _ if !owners.is_empty() => {
            "Pick an online device for this Space. Threads it starts use each project's usual habitat."
                .to_owned()
        }
        _ => {
            "Spaces run directly on an online device. Threads they start use each project's usual habitat."
                .to_owned()
        }
    };
    let why_not = if !can_operate {
        Some("Creating spaces isn't allowed for this device.".to_owned())
    } else {
        form.new.why_not(index).map(|why| sentence(&why))
    };
    let can_submit = !form.submitting && why_not.is_none();
    let validation_error = if !can_operate || !device_available || !form.new.name.trim().is_empty()
    {
        why_not.clone()
    } else {
        None
    };
    let error = form.error.clone().or(validation_error);
    let (mode, title) = match form.promoting {
        Some(_) => ("promote", "Promote to Space"),
        None => ("create", "New space"),
    };
    json!({
        "id": form.id,
        "mode": mode,
        "title": title,
        "name": form.new.name,
        "name_placeholder": EXAMPLE_NAME,
        "device": device,
        "device_name": device_name,
        "device_icon": device_icon,
        "devices": devices,
        "can_pick_device": can_pick_device,
        "search_devices": search_devices,
        "group": active_group,
        "group_label": group_label,
        "groups": groups,
        "show_group": show_group,
        "group_locked": group_locked,
        "search_groups": search_groups,
        "linked_projects": linked_projects,
        "linked_projects_label": linked_projects_label,
        "search_linked_projects": search_linked_projects,
        "promote_note": promote_note,
        "runs_directly_on": runs_directly_on,
        "why_not": why_not,
        "can_submit": can_submit,
        "submitting": form.submitting,
        "error": error,
        "submit_label": "Create space",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_deserialization_distinguishes_absent_null_and_named() {
        let absent: SpaceFormUpdate = serde_json::from_value(json!({"name": "Home"})).unwrap();
        assert_eq!(absent.group, None);

        let cleared: SpaceFormUpdate = serde_json::from_value(json!({"group": null})).unwrap();
        assert_eq!(cleared.group, Some(None));

        let named: SpaceFormUpdate = serde_json::from_value(json!({"group": "Work"})).unwrap();
        assert_eq!(named.group, Some(Some("Work".to_owned())));
    }
}
