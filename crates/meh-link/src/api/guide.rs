use super::{
    connector_skills::{SkillFile, SkillToReview},
    endpoint::endpoint,
};
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectGuide {
    pub sum: String,
    pub instructions: Vec<Instructions>,
    pub skills: Vec<GuideSkill>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Instructions {
    pub path: String,
    pub headings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuideSkill {
    pub path: String,
    pub name: String,
    pub about: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetProjectGuide {
    pub project: ProjectId,
}

endpoint!(
    GetProjectGuide: GET "/v2/projects/{project}/guide" (project), Operate => ProjectGuide
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetGuidePart {
    pub project: ProjectId,
    pub sum: String,
    pub path: String,
}

endpoint!(
    GetGuidePart: GET "/v2/projects/{project}/guide/part" (project), Operate => SkillToReview
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetGuideFile {
    pub project: ProjectId,
    pub sum: String,
    pub path: String,
    pub file: String,
}

endpoint!(
    GetGuideFile: GET "/v2/projects/{project}/guide/file" (project), Operate => SkillFile
);
