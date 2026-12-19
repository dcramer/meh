use crate::gateway::{GatewayError, Result};
use meh_link::{servers::AUTHORIZATION, shared::McpServer};

const LONGEST_NAME_OF_A_KEY: usize = 200;

fn can_be_a_header(name: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    name.chars().all(is_fine)
}

fn can_be_a_variable(name: &str) -> bool {
    !name.contains('=') && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub fn with_key(
    called: &str,
    mut server: McpServer,
    typed: Option<&str>,
) -> Result<(McpServer, String)> {
    let refused = |why: &str| Err(GatewayError::Worker(why.into()));
    let is_short = |name: &str| !name.is_empty() && name.len() <= LONGEST_NAME_OF_A_KEY;
    let secret = match &mut server {
        McpServer::Command { secrets, .. } => {
            let Some(name) = typed.map(str::trim).filter(|name| !name.is_empty()) else {
                return refused("say which variable the key goes in");
            };
            if !is_short(name) || !can_be_a_variable(name) {
                return refused("that can't be the name of a variable");
            }
            if !secrets.iter().any(|its| its == name) {
                secrets.push(name.to_owned());
            }
            name.to_owned()
        }
        McpServer::Http {
            secrets, sign_in, ..
        } => {
            let name = typed.map_or(AUTHORIZATION, str::trim);
            if !is_short(name) || !can_be_a_header(name) {
                return refused("that can't be the name of a header");
            }
            *sign_in = false;
            let its = secrets
                .iter()
                .find(|(its, _)| its.eq_ignore_ascii_case(name));
            match its {
                Some((_, held)) => held.clone(),
                None => {
                    let held = format!("{called} {name}");
                    secrets.insert(name.to_owned(), held.clone());
                    held
                }
            }
        }
    };
    Ok((server, secret))
}
