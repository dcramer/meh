use crate::older_drafts::{self, OlderDrafts};
use meh_client::{
    board::Stores,
    drafts::{self, Of},
    now_ms,
    outbox::Outbox,
    reach::nobody_answers_at,
};
use meh_link::{
    client::{self, ClientError, Paired},
    keys::{DeviceKey, replace_private},
    pairing::{Code, DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use std::{
    io,
    path::{Path, PathBuf},
};

const LOCAL_BYTES: u64 = 100_000_000;

pub fn stores_in(home: &Path) -> io::Result<Stores> {
    let stores = Stores::open_after(home, |outbox| older_drafts(home, outbox))?;
    if drafts::folder(home).exists() {
        let _ = std::fs::remove_file(older_drafts::file(home));
    }
    stores.local.set_most(LOCAL_BYTES);
    Ok(stores)
}

fn older_drafts(home: &Path, outbox: &mut Outbox) -> Result<Vec<(Of, String)>, String> {
    let file = older_drafts::file(home);
    let mut older = OlderDrafts::load(&file).map_err(|error| error.to_string())?;
    if older.waits_for_a_gateway() {
        let paired = kept_in(home).ok_or("this phone isn't paired")?;
        older.hand_over(outbox, paired.gateway)?;
        older.save(&file).map_err(|error| error.to_string())?;
    }
    Ok(older.typed())
}

fn kept_in(home: &Path) -> Option<Paired> {
    let kept = std::fs::read(file(home)).ok()?;
    serde_json::from_slice(&kept).ok()
}

fn file(home: &Path) -> PathBuf {
    home.join("paired.json")
}

pub fn key_file(home: &Path) -> PathBuf {
    home.join("key")
}

pub fn with(home: &Path) -> Option<Paired> {
    kept_in(home).filter(|_| key_file(home).exists())
}

pub fn keeps(home: &Path, paired: &Paired) {
    let text = serde_json::to_vec_pretty(paired).map_err(io::Error::other);
    let kept = text.and_then(|text| replace_private(&file(home), &text));
    if let Err(error) = kept {
        meh_telemetry::report!(error, "couldn't keep where the gateway is");
    }
}

pub fn forgets(home: &Path) {
    let _ = std::fs::remove_file(file(home));
    let _ = std::fs::remove_file(key_file(home));
}

pub fn invited(link: &str, code: &str) -> Result<(Vec<String>, Code), &'static str> {
    let invitation = client::read_invitation(link);
    let (addresses, beside) =
        invitation.ok_or("Paste the link from Add device on your computer")?;
    let typed = code.trim().to_uppercase();
    let code = match typed.is_empty() {
        true => beside,
        false => typed.parse::<Code>().ok(),
    };
    let code = code.ok_or("A code is six letters and numbers, such as K7Q4M2")?;
    Ok((addresses, code))
}

pub fn words(error: &ClientError) -> String {
    match error {
        ClientError::Unreachable { address } => nobody_answers_at(std::slice::from_ref(address)),
        other => {
            let said = other.to_string();
            let mut letters = said.chars();
            letters.next().map_or(said.clone(), |first| {
                first.to_uppercase().chain(letters).collect()
            })
        }
    }
}

pub async fn pairs(
    addresses: Vec<String>,
    code: Code,
    name: String,
) -> Result<Box<(Paired, DeviceKey)>, String> {
    let key = DeviceKey::generate();
    let device = DeviceId::made_at(now_ms());
    for address in &addresses {
        let introduction = Introduction {
            id: device,
            key: key.public(),
            name: name.clone(),
            kind: DeviceKind::Phone,
        };
        match client::pair(address, &code, false, introduction).await {
            Ok((paired, _)) => return Ok(Box::new((paired, key))),
            Err(ClientError::Unreachable { .. }) => {}
            Err(error) => return Err(words(&error)),
        }
    }
    Err(nobody_answers_at(&addresses))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gateway_that_doesnt_answer_sends_you_to_your_network_and_vpn() {
        let tried = ["100.91.0.2:7433".to_owned(), "192.168.1.40:7433".to_owned()];
        let both = nobody_answers_at(&tried);
        assert!(
            both.contains("100.91.0.2:7433 or 192.168.1.40:7433"),
            "{both}"
        );
        for check in ["it's on", "same network", "Tailscale"] {
            assert!(both.contains(check), "{both}");
        }
    }

    #[test]
    fn what_an_older_app_kept_is_asked_for_again_if_it_cant_be_read() {
        let home = meh_testing::Folder::new();
        let file = older_drafts::file(&home);
        std::fs::create_dir(&file).expect("it can't be read");
        let mut stores = stores_in(&home).expect("the rest opens");
        assert!(stores.drafts.couldnt_save().is_some());
        drop(stores);
        std::fs::remove_dir(&file).expect("it was there");
        std::fs::write(&file, r#"{"typed":{"new":"Kept"}}"#).expect("a file");
        let stores = stores_in(&home).expect("the stores");
        assert_eq!(stores.drafts.text(&Of::New), "Kept");
        assert!(!file.exists());
    }
}
