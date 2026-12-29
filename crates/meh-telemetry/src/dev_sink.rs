use crate::Receiver;
use sentry::Transport;
#[cfg(debug_assertions)]
use std::path::{Path, PathBuf};
#[cfg(debug_assertions)]
use std::sync::OnceLock;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct DevSink(Mutex<Option<Open>>);

struct Open {
    address: String,
    receiver: Receiver,
    transport: Arc<dyn Transport>,
}

impl DevSink {
    pub fn to(&self) -> Option<(Receiver, Arc<dyn Transport>)> {
        self.at(address())
    }

    fn at(&self, address: Option<String>) -> Option<(Receiver, Arc<dyn Transport>)> {
        let mut open = self.0.lock().ok()?;
        if open.as_ref().map(|open| &open.address) != address.as_ref() {
            *open = address.and_then(Open::new);
        }
        let open = open.as_ref()?;
        Some((open.receiver.clone(), open.transport.clone()))
    }
}

impl Open {
    fn new(address: String) -> Option<Self> {
        let receiver = Receiver::at(&address).filter(Receiver::is_here)?;
        let transport = receiver.transport()?;
        Some(Self {
            address,
            receiver,
            transport,
        })
    }
}

#[cfg(debug_assertions)]
static TRACES_FILE: OnceLock<Option<PathBuf>> = OnceLock::new();

#[cfg(debug_assertions)]
pub(crate) fn address() -> Option<String> {
    let fallback = || {
        TRACES_FILE
            .get_or_init(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|exe| traces_file_for_exe(&exe))
            })
            .as_deref()
    };
    resolve_address(
        std::env::var("MEH_TRACES_TO").ok().as_deref(),
        std::env::var("MEH_TRACES_TO_FILE").ok().as_deref(),
        fallback,
    )
}

#[cfg(debug_assertions)]
fn resolve_address<'a>(
    direct: Option<&str>,
    file: Option<&str>,
    fallback: impl FnOnce() -> Option<&'a Path>,
) -> Option<String> {
    if let Some(own) = direct {
        return non_empty(own);
    }
    if let Some(file) = file {
        return non_empty(file).and_then(|path| read_address(Path::new(&path)));
    }
    fallback().and_then(read_address)
}

#[cfg(debug_assertions)]
fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(debug_assertions)]
fn read_address(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| non_empty(&text))
}

#[cfg(debug_assertions)]
fn traces_file_for_exe(exe: &Path) -> Option<PathBuf> {
    let profile_dir = exe.parent()?.ancestors().find(|dir| {
        dir.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| matches!(name, "debug" | "ios-dev"))
    })?;
    let parent = profile_dir.parent()?;
    if is_target_dir(parent) {
        return Some(parent.join("traces-to"));
    }
    let grandparent = parent.parent()?;
    is_target_dir(grandparent).then(|| grandparent.join("traces-to"))
}

#[cfg(debug_assertions)]
fn is_target_dir(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = dir.metadata() else {
            return false;
        };
        if meta.permissions().mode() & 0o002 != 0 {
            return false;
        }
    }
    dir.join("CACHEDIR.TAG").is_file()
        || dir.join(".rustc_info.json").is_file()
        || dir.join(".mbx-built-lockfile").is_file()
}

#[cfg(not(debug_assertions))]
pub(crate) fn address() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_follows_the_address_and_never_leaves_this_device() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let developing = DevSink::default();
        let to = |address: &str| {
            let (receiver, _) = developing.at(Some(address.into()))?;
            Some(receiver.dsn().port())
        };
        let session = "http://key@127.0.0.1:8970/stream/01a2/0";
        assert_eq!(to(session), Some(8970));
        assert_eq!(to("http://key@localhost:8971/1"), Some(8971));
        assert_eq!(to("https://key@example.com/1"), None);
        assert_eq!(to("nonsense"), None);
        assert!(developing.at(None).is_none());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn address_resolution_prefers_env_and_never_falls_back_past_explicit_env() {
        let dir = meh_testing::TestDir::new();
        let explicit = dir.join("explicit");
        let fallback = dir.join("fallback");
        std::fs::write(&explicit, "http://key@127.0.0.1:8970/explicit\n").unwrap();
        std::fs::write(&fallback, "http://key@127.0.0.1:8971/fallback\n").unwrap();

        assert_eq!(
            resolve_address(Some("http://key@127.0.0.1:8969/direct"), None, || Some(
                &fallback
            )),
            Some("http://key@127.0.0.1:8969/direct".to_owned()),
        );
        assert_eq!(
            resolve_address(Some(""), Some(explicit.to_str().unwrap()), || Some(
                &fallback
            )),
            None,
        );
        assert_eq!(
            resolve_address(None, Some(explicit.to_str().unwrap()), || Some(&fallback)),
            Some("http://key@127.0.0.1:8970/explicit".to_owned()),
        );
        let missing = dir.join("missing");
        assert_eq!(
            resolve_address(None, Some(missing.to_str().unwrap()), || Some(&fallback)),
            None,
        );
        assert_eq!(resolve_address(None, Some(""), || Some(&fallback)), None,);
        assert_eq!(
            resolve_address(None, None, || Some(&fallback)),
            Some("http://key@127.0.0.1:8971/fallback".to_owned()),
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn traces_file_is_only_found_inside_a_cargo_target_directory() {
        let dir = meh_testing::TestDir::new();
        let target = dir.join("target");
        let expected = target.join("traces-to");
        std::fs::create_dir_all(target.join("debug/deps")).unwrap();
        std::fs::create_dir_all(target.join("x86_64-unknown-linux-gnu/debug")).unwrap();
        std::fs::create_dir_all(target.join("aarch64-apple-ios-sim/ios-dev")).unwrap();

        assert_eq!(traces_file_for_exe(&target.join("debug/meh-app")), None);

        std::fs::write(target.join(".rustc_info.json"), "{}").unwrap();
        assert_eq!(
            traces_file_for_exe(&target.join("debug/meh-app")),
            Some(expected.clone()),
        );
        assert_eq!(
            traces_file_for_exe(&target.join("debug/deps/mehd-1234")),
            Some(expected.clone()),
        );
        assert_eq!(
            traces_file_for_exe(&target.join("x86_64-unknown-linux-gnu/debug/mehd")),
            Some(expected.clone()),
        );
        assert_eq!(
            traces_file_for_exe(&target.join("aarch64-apple-ios-sim/ios-dev/libmeh_phone.a")),
            Some(expected),
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let world_writable = dir.join("public");
            std::fs::create_dir_all(world_writable.join("debug")).unwrap();
            std::fs::write(world_writable.join("CACHEDIR.TAG"), "").unwrap();
            std::fs::set_permissions(&world_writable, std::fs::Permissions::from_mode(0o777))
                .unwrap();
            assert_eq!(
                traces_file_for_exe(&world_writable.join("debug/mehd")),
                None,
            );
        }
    }
}
