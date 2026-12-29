use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

pub fn text_response(status: StatusCode, text: impl Into<String>) -> Response {
    (status, format!("{}\n", text.into())).into_response()
}
