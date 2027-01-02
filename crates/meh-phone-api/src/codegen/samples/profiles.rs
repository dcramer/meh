use super::{device, profile, text};
use crate::*;

const METHODS: [SignInMethod; 6] = [
    SignInMethod::Subscription,
    SignInMethod::Plan,
    SignInMethod::Key,
    SignInMethod::Cloud,
    SignInMethod::Provider,
    SignInMethod::ProviderOauth,
];

fn limits() -> ProfileLimits {
    let windows = [None, Some(62.5)].map(|left| LimitWindow {
        name: text("Weekly"),
        left,
        says_left: left.map(|_| text("62% left")),
        low: left.is_some(),
        resets: text("Monday"),
    });
    ProfileLimits {
        windows: windows.into(),
        note: Some(text("Shown after the first reply.")),
    }
}

fn agent_update(action: Option<AgentUpdateAction>) -> AgentUpdateInfo {
    AgentUpdateInfo {
        name: text("Acme Code"),
        title: text("2.2.0 is available"),
        checked: text("Checked 3m ago"),
        action,
        behind: vec![AgentUpdateBehind {
            device: device(),
            name: text("studio"),
            version: text("2.1.1"),
            words: text("Couldn't update"),
            went_wrong: true,
        }],
    }
}

pub fn profiles() -> Vec<ProfileInfo> {
    let least = ProfileInfo {
        id: profile(),
        name: text("Work Acme"),
        agent: text("Acme"),
        harness: text("acme"),
        icon: text("agent-acme"),
        account: text("Subscription"),
        group: None,
        env: vec![],
        needs: None,
        says: text("62% left"),
        is_low: false,
        needs_you: false,
        lacks_a_model: false,
        key: None,
        provider: None,
        same: vec![profile()],
        sign_in_button: None,
        sign_in_on: None,
        sign_in_method: None,
        is_oauth_provider: false,
        can_sign_in_again: false,
        devices: vec![],
        devices_say: text("None"),
        remove_summary: text("Its threads stay."),
        limits: None,
        agent_update: None,
        has_update: false,
        aloud: text("Work Acme, 62% left"),
    };
    let most = ProfileInfo {
        group: Some(text("Work")),
        env: vec![ProfileEnvVar {
            name: text("EDITOR"),
            value: text("vim"),
        }],
        needs: Some(text("Not signed in")),
        is_low: true,
        needs_you: true,
        lacks_a_model: true,
        key: Some(super::THREAD.parse().unwrap()),
        provider: Some(text("openrouter")),
        sign_in_button: Some(text("Sign in")),
        sign_in_on: Some(device()),
        is_oauth_provider: true,
        can_sign_in_again: true,
        devices: vec![ProfileDevice {
            id: device(),
            name: text("studio"),
            icon: text("monitor"),
            signed_in: true,
            can_sign_in: true,
            detail: text("Signed in"),
        }],
        limits: Some(limits()),
        agent_update: Some(agent_update(Some(AgentUpdateAction::Update))),
        has_update: true,
        ..least.clone()
    };
    let checks = ProfileInfo {
        agent_update: Some(agent_update(Some(AgentUpdateAction::Check))),
        ..least.clone()
    };
    let signs_in = METHODS.map(|method| ProfileInfo {
        sign_in_method: Some(method),
        agent_update: Some(agent_update(None)),
        ..least.clone()
    });
    [least, most, checks].into_iter().chain(signs_in).collect()
}

pub fn agent_choices() -> Vec<AgentChoice> {
    let sites = [None, Some(text("acme.test"))];
    let choices = sites.map(|site_name| AgentChoice {
        harness: text("acme"),
        name: text("Acme Code"),
        icon: text("agent-acme"),
        site_name,
    });
    choices.into()
}

pub fn billing_options() -> BillingOptions {
    let agents = || {
        vec![ProviderAgent {
            harness: text("acme"),
            name: text("Acme Code"),
            icon: text("agent-acme"),
        }]
    };
    let keys = [None, Some(text("acme"))].map(|harness| KeyChoice {
        id: text("anthropic"),
        needs_a_name: harness.is_none(),
        harness,
        name: text("Anthropic"),
        title: text("Add an Anthropic key"),
        icon: text("agent-acme"),
        starts: text("sk-ant-"),
        says: text("Acme Code"),
        agents: agents(),
    });
    BillingOptions {
        plans: vec![PlanChoice {
            harness: text("acme"),
            icon: text("agent-acme"),
            method: SignInMethod::Subscription,
            name: text("Acme"),
            detail: text("Pro or Max"),
        }],
        oauth_providers: vec![OAuthProviderChoice {
            id: text("openrouter"),
            name: text("OpenRouter"),
            icon: text("openrouter"),
            needs_a_name: true,
            allows_key: true,
            says: text("Acme Code"),
            agents: agents(),
        }],
        key_names: Some(text("Anthropic and OpenAI")),
        keys: keys.into(),
    }
}
