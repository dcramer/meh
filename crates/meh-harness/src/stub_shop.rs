use crate::{DoorSpec, Program, Shop, spec::SidecarSpec};
use meh_proto::profile::Harness;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct OneProgram(Program);

impl OneProgram {
    pub fn at(path: PathBuf) -> Self {
        Self(Program {
            path,
            ..Program::default()
        })
    }

    pub fn is_in_use(&self) -> bool {
        Arc::strong_count(&self.0.in_use) > 1
    }
}

impl Shop for OneProgram {
    fn ready(&self, _: Harness) -> Result<Program, String> {
        Ok(self.0.clone())
    }

    fn sidecar(&self) -> SidecarSpec {
        SidecarSpec {
            node: PathBuf::new(),
            script: PathBuf::new(),
        }
    }

    fn door(&self) -> DoorSpec<'_> {
        DoorSpec {
            program: Path::new(""),
            socket: Path::new(""),
        }
    }

    fn path(&self) -> Option<String> {
        None
    }
}
