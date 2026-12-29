use std::{ffi::OsString, io, path::Path};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};

const LONGEST: usize = 200;

pub struct Door {
    name: OsString,
    waiting: NamedPipeServer,
}

fn name(folder: &Path) -> OsString {
    let folder = folder.to_string_lossy().to_lowercase();
    let plain = folder.chars().rev().take(LONGEST);
    let plain = plain.map(|c| if c.is_alphanumeric() { c } else { '-' });
    let plain: Vec<_> = plain.collect();
    let plain: String = plain.into_iter().rev().collect();
    format!(r"\\.\pipe\meh-app-{plain}").into()
}

impl Door {
    pub fn take(folder: &Path) -> io::Result<Option<Self>> {
        let name = name(folder);
        let first = ServerOptions::new().first_pipe_instance(true).create(&name);
        match first {
            Ok(waiting) => Ok(Some(Self { name, waiting })),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn next(&mut self) -> io::Result<NamedPipeServer> {
        self.waiting.connect().await?;
        let next = ServerOptions::new().create(&self.name)?;
        Ok(std::mem::replace(&mut self.waiting, next))
    }
}

pub async fn knock(folder: &Path) -> io::Result<NamedPipeClient> {
    ClientOptions::new().open(name(folder))
}
