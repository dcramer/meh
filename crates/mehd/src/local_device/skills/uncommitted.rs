use super::{NEWEST_WITHIN, make_a_plugin};
use crate::{
    adapter::skills::{BY_ITSELF, IN_A_PLUGIN},
    git::GitError,
    local_device::LocalDevice,
    repository::{agent_worktree_include_files_at_start, uncommitted_skills},
};
use meh_daemon_common::{formatting::error_string, packs::sum_of};
use meh_proto::id::ProjectId;
use std::{
    collections::BTreeMap,
    io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

pub(super) const UNCOMMITTED: &str = "uncommitted";

fn link(skills: &BTreeMap<String, PathBuf>, sum: &str, folder: &Path) -> io::Result<()> {
    for into in [IN_A_PLUGIN, BY_ITSELF] {
        let into = folder.join(into);
        std::fs::create_dir_all(&into)?;
        for (name, its) in skills {
            symlink(its, into.join(name))?;
        }
    }
    make_a_plugin(folder, UNCOMMITTED, "Skills that aren't committed", sum)
}

impl LocalDevice {
    pub(super) async fn uncommitted(
        &self,
        project: ProjectId,
    ) -> Result<(Vec<String>, Option<PathBuf>), String> {
        let skips = self.is_for_chats(project) || self.is_folder(project);
        let Some(repo) = self.known_checkout(project)?.filter(|_| !skips) else {
            return Ok((vec![], None));
        };
        let look = meh_telemetry::blocking(move || {
            let copied = agent_worktree_include_files_at_start(&repo)?;
            let skills = uncommitted_skills(&repo, &copied)?;
            Ok::<_, GitError>((copied, skills))
        });
        let found = tokio::time::timeout(NEWEST_WITHIN, look).await;
        let found = found.map_err(|_| "looking for them took too long")?;
        let (copied, skills) = found.map_err(error_string)?.map_err(error_string)?;
        if skills.is_empty() {
            return Ok((copied, None));
        }
        let sum = sum_of(&serde_json::to_vec(&skills).map_err(error_string)?);
        let name = format!("{UNCOMMITTED}-{}", &sum[..16]);
        let put = async |folder: &Path| link(&skills, &sum, folder).map_err(error_string);
        let folder = self.0.skills.materialized(&name, put).await?;
        Ok((copied, Some(folder)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::skills::in_packs;
    use std::fs::{create_dir_all, read_to_string, write};

    #[test]
    fn an_agent_that_changes_one_changes_the_one_in_the_checkout() {
        let dir = meh_testing::TestDir::new();
        let mine = dir.join("api/.agents/skills/mine");
        create_dir_all(&mine).unwrap();
        write(mine.join("SKILL.md"), "Mine.").unwrap();
        let skills = BTreeMap::from([("mine".to_owned(), mine.clone())]);
        let pack = dir.join("pack");
        link(&skills, &sum_of(b"it"), &pack).unwrap();
        assert_eq!(
            in_packs(std::slice::from_ref(&pack))[0].name,
            "uncommitted:mine"
        );
        write(pack.join("skills/mine/SKILL.md"), "Better.").unwrap();
        let now = read_to_string(mine.join("SKILL.md")).unwrap();
        assert_eq!(now, "Better.");
    }
}
