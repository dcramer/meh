use super::wall::{Behind, Runs, Wall};
use crate::{
    adapter::Reply,
    runner::{
        server::runner_pid_file,
        starting::{New, Starts},
    },
};
use std::{fs, os::unix::net::UnixListener, path::PathBuf, sync::Arc};

pub struct InRoom {
    pub wall: Arc<dyn Wall>,
    pub behind: Behind,
    pub program: PathBuf,
}

impl InRoom {
    async fn starts(&self, new: New<'_>) -> Result<u32, String> {
        let room = &self.behind.room;
        let said = |error: std::io::Error| error.to_string();
        room.make().map_err(said)?;
        fs::create_dir_all(&self.behind.work).map_err(said)?;
        let listener = UnixListener::bind(&new.socket).map_err(said)?;
        let command = [
            self.program.clone().into(),
            "runner".into(),
            "--home".into(),
            room.runner().into(),
            "--id".into(),
            new.id.into(),
            "--program".into(),
            self.program.clone().into(),
            self.wall.first_part().into(),
        ];
        let runs = Runs {
            command: command.into(),
            listens_on: listener.into(),
        };
        let raised = self.wall.raise(&self.behind, runs).await?;
        let file = runner_pid_file(&room.sockets(), new.id);
        fs::write(file, raised.first.to_string()).map_err(said)?;
        Ok(raised.first)
    }
}

impl Starts for InRoom {
    fn start<'a>(&'a self, new: New<'a>) -> Reply<'a, u32> {
        Box::pin(self.starts(new))
    }

    fn pid_of(&self, id: &str, _said: u32, _peer: Option<u32>) -> Option<u32> {
        let file = runner_pid_file(&self.behind.room.sockets(), id);
        fs::read_to_string(file).ok()?.trim().parse().ok()
    }
}
