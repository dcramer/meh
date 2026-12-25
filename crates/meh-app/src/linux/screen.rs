use std::{
    io::{BufRead as _, BufReader},
    process::{Child, Command, Stdio},
};

pub struct Ends(pub Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn screen() -> (Ends, String) {
    let mut screen = Command::new("Xvfb")
        .args(["-displayfd", "1", "-noreset", "-nolisten", "tcp"])
        .args(["-nolisten", "unix"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("this needs Xvfb, which mise setup installs");
    let mut number = String::new();
    let out = screen.stdout.take().unwrap();
    BufReader::new(out).read_line(&mut number).unwrap();
    (Ends(screen), format!(":{}", number.trim()))
}

pub fn runs_on(display: &str, test: &str) -> Command {
    let mut again = Command::new(std::env::current_exe().unwrap());
    again
        .args(["--exact", test, "--nocapture"])
        .env("DISPLAY", display)
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .env_remove("GDK_BACKEND");
    again
}
