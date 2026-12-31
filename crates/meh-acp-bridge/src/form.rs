use agent_client_protocol_schema::v2::{
    CreateElicitationRequest, ElicitationFormMode, ElicitationMode, ElicitationSessionScope,
};
use meh_acp_client::form::to_schema;
use serde_json::Value;

pub fn to_elicitation(session: &str, params: &Value) -> Option<CreateElicitationRequest> {
    let scope = ElicitationSessionScope::new(session.to_owned());
    let mode = ElicitationMode::Form(ElicitationFormMode::new(scope, to_schema(params)?));
    let message = params["message"].as_str().unwrap_or_default();
    Some(CreateElicitationRequest::new(mode, message))
}
