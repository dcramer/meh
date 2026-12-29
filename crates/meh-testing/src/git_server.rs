use std::{
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

pub struct GitServer {
    root: PathBuf,
}

pub struct GitQuery<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub header: &'a (dyn Fn(&str) -> String + Sync),
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct GitReply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub enum Committed<'a> {
    File(&'a str, &'a str),
    Program(&'a str, &'a str),
    Link(&'a str, &'a str),
    Bytes(&'a str, &'a [u8]),
}

fn git() -> Command {
    let mut git = Command::new("git");
    for name in ["GIT_DIR", "GIT_INDEX_FILE", "GIT_PREFIX", "GIT_WORK_TREE"] {
        git.env_remove(name);
    }
    git
}

fn runs(git: &mut Command, input: Vec<u8>) -> Vec<u8> {
    let git = git.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut running = git.spawn().unwrap();
    let mut stdin = running.stdin.take().unwrap();
    let sending = thread::spawn(move || stdin.write_all(&input));
    let said = running.wait_with_output().unwrap();
    let _ = sending.join().unwrap();
    said.stdout
}

impl GitServer {
    pub fn of(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn folder_of(&self, repository: &str) -> PathBuf {
        self.root.join(format!("{repository}.git"))
    }

    pub fn commit(&self, repository: &str, files: &[Committed<'_>]) -> String {
        self.commits(repository, None, files)
    }

    pub fn commit_on(&self, repository: &str, parent: &str, files: &[Committed<'_>]) -> String {
        self.commits(repository, Some(parent), files)
    }

    fn commits(&self, repository: &str, parent: Option<&str>, files: &[Committed<'_>]) -> String {
        let folder = self.folder_of(repository);
        if !folder.exists() {
            let made = git().args(["init", "-q", "--bare"]).arg(&folder).status();
            assert!(made.unwrap().success());
            let head = &mut git();
            let head = head.current_dir(&folder);
            let head = head.args(["symbolic-ref", "HEAD", "refs/heads/main"]);
            assert!(head.status().unwrap().success());
            for setting in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
                let git = &mut git();
                let set = git.current_dir(&folder).args(["config", setting, "true"]);
                assert!(set.status().unwrap().success());
            }
        }
        let who = "T <t@example.com> 1700000000 +0000";
        let mut commit = format!(
            "reset refs/heads/main\n\ncommit refs/heads/main\nmark :1\ncommitter {who}\ndata 0\n"
        );
        if let Some(parent) = parent {
            commit += &format!("from {parent}\ndeleteall\n");
        }
        let mut commit = commit.into_bytes();
        for file in files {
            let (mode, path, content) = match file {
                Committed::File(path, content) => ("100644", path, content.as_bytes()),
                Committed::Program(path, content) => ("100755", path, content.as_bytes()),
                Committed::Link(path, to) => ("120000", path, to.as_bytes()),
                Committed::Bytes(path, content) => ("100644", path, *content),
            };
            let size = content.len();
            commit.extend(format!("M {mode} inline {path}\ndata {size}\n").into_bytes());
            commit.extend_from_slice(content);
            commit.push(b'\n');
        }
        commit.extend(b"\nget-mark :1\n");
        let mut import = git();
        import.args(["fast-import", "--quiet", "--force"]);
        let said = runs(import.current_dir(folder), commit);
        String::from_utf8(said).unwrap().trim().to_owned()
    }

    pub fn answer(&self, asked: GitQuery<'_>) -> GitReply {
        let has = |name| (asked.header)(name);
        let mut backend = git();
        backend
            .arg("http-backend")
            .env("GIT_PROJECT_ROOT", &self.root)
            .env("GIT_HTTP_EXPORT_ALL", "1")
            .env("REMOTE_USER", "dana")
            .env("REQUEST_METHOD", asked.method)
            .env("PATH_INFO", asked.path)
            .env("QUERY_STRING", asked.query)
            .env("CONTENT_TYPE", has("content-type"))
            .env("HTTP_CONTENT_ENCODING", has("content-encoding"))
            .env("GIT_PROTOCOL", has("git-protocol"));
        let said = runs(&mut backend, asked.body);
        let end = said.windows(4).position(|four| four == b"\r\n\r\n");
        let (head, body) = said.split_at(end.unwrap() + 4);
        let head = str::from_utf8(head).unwrap().trim().lines();
        let headers = head.map(|line| line.split_once(": ").unwrap());
        let (status, headers): (Vec<_>, Vec<_>) = headers.partition(|(name, _)| *name == "Status");
        let status = status
            .first()
            .map_or(200, |(_, its)| its[..3].parse().unwrap());
        let headers = headers.into_iter();
        GitReply {
            status,
            headers: headers
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
            body: body.to_vec(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}
