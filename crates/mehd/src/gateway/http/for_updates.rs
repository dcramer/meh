use super::{Result, extract::Json};
use crate::gateway::{
    Gateway,
    components::members::{make_challenge, sign_in},
};
use axum::{Router, extract::State, routing::post};
use meh_link::api::members::{Challenge, MakeChallenge, SignIn, Token};

pub fn routes() -> Router<Gateway> {
    Router::new()
        .route("/v1/challenge", post(challenge))
        .route("/v1/token", post(token))
}

async fn challenge(State(gateway): State<Gateway>) -> Result<Json<Challenge>> {
    make_challenge(gateway, MakeChallenge {}).await.map(Json)
}

async fn token(State(gateway): State<Gateway>, Json(says): Json<SignIn>) -> Result<Json<Token>> {
    sign_in(gateway, says).await.map(Json)
}
