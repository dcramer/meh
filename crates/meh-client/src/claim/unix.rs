use std::{
    fs::{File, TryLockError},
    io,
    path::{Path, PathBuf},
};
use tokio::net::{UnixListener, UnixStream};

pub struct Door {
    listener: UnixListener,
    _lock: File,
}

fn socket(folder: &Path) -> PathBuf {
    folder.join("app.sock")
}

impl Door {
    pub fn take(folder: &Path) -> io::Result<Option<Self>> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join("app.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let socket = socket(folder);
        match std::fs::remove_file(&socket) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        Ok(Some(Self {
            listener: UnixListener::bind(socket)?,
            _lock: lock,
        }))
    }

    pub async fn next(&mut self) -> io::Result<UnixStream> {
        Ok(self.listener.accept().await?.0)
    }
}

pub async fn knock(folder: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(socket(folder)).await
}
