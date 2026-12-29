use super::last_used;
use crate::{
    local_device::LocalDevice,
    repository::guide::{self, guide, part},
};
use meh_daemon_common::formatting::error_string;
use meh_link::api::{
    connector_skills::{SkillFile, SkillToReview},
    project_guide::ProjectGuide,
    worker_commands::{ReadGuideFile, ReadGuidePart},
};
use meh_proto::id::ProjectId;
use std::path::PathBuf;

const LAID_OUT: &str = "project-";
const SUM: usize = 16;
const CHANGED_SINCE: &str = "it changed just now. Look at it again";

struct Laid {
    folder: PathBuf,
    sum: String,
}

impl LocalDevice {
    pub(in crate::local_device) async fn read_guide(
        &self,
        project: ProjectId,
    ) -> Result<ProjectGuide, String> {
        let Laid { folder, sum } = self.lays_out_guide(project).await?;
        let is_all_for_agents = !self.is_folder(project);
        let look = move || guide(&folder, is_all_for_agents);
        let its = meh_telemetry::blocking(look).await.map_err(error_string)?;
        Ok(ProjectGuide {
            sum,
            instructions: its.instructions,
            skills: its.skills,
        })
    }

    pub(in crate::local_device) async fn read_guide_part(
        &self,
        asked: ReadGuidePart,
    ) -> Result<SkillToReview, String> {
        let laid = self.guide_with(asked.project, &asked.sum).await?;
        let look = move || part(&laid.folder, laid.sum, &asked.path);
        meh_telemetry::blocking(look).await.map_err(error_string)?
    }

    pub(in crate::local_device) async fn read_guide_file(
        &self,
        asked: ReadGuideFile,
    ) -> Result<SkillFile, String> {
        let laid = self.guide_with(asked.project, &asked.sum).await?;
        if laid.sum != asked.sum {
            return Err(CHANGED_SINCE.to_owned());
        }
        let look = move || guide::file(&laid.folder, &asked.path, &asked.file);
        let text = meh_telemetry::blocking(look)
            .await
            .map_err(error_string)??;
        Ok(SkillFile { text })
    }

    async fn guide_with(&self, project: ProjectId, sum: &str) -> Result<Laid, String> {
        let is_one = sum.len() == SUM && sum.bytes().all(|byte| byte.is_ascii_hexdigit());
        if is_one && !self.is_folder(project) {
            let _one = self.0.skills.laying.lock().await;
            let folder = self
                .0
                .skills
                .home
                .skills_laid_out()
                .join(format!("{LAID_OUT}{sum}"));
            if folder.is_dir() {
                last_used::is_now(&folder).map_err(error_string)?;
                let sum = sum.to_owned();
                return Ok(Laid { folder, sum });
            }
        }
        self.lays_out_guide(project).await
    }

    async fn lays_out_guide(&self, project: ProjectId) -> Result<Laid, String> {
        let folder = self.as_a_new_thread_has_it(project).await?;
        let name = folder.file_name().and_then(|name| name.to_str());
        let sum = name.and_then(|name| name.strip_prefix(LAID_OUT));
        let sum = sum.filter(|_| !self.is_folder(project));
        let sum = sum.unwrap_or_default().to_owned();
        Ok(Laid { folder, sum })
    }
}
