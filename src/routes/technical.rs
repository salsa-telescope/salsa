use axum::{
    Extension, Router,
    http::HeaderMap,
    response::{Html, IntoResponse},
    routing::get,
};

use crate::i18n::Language;
use crate::models::user::User;
use crate::routes::index::render_main;

pub fn routes() -> Router {
    Router::new()
        .route("/", get(get_technical))
        .route("/receiver", get(get_receiver))
        .route("/data-formats", get(get_data_formats))
        .route("/pointing", get(get_pointing))
        .route("/horizon", get(get_horizon))
        .route("/optics", get(get_optics))
        .route("/rot2prog", get(get_rot2prog))
        .route("/lna", get(get_lna))
}

fn content_page(
    name: &str,
    fallback: &str,
    lang: Language,
    user: Option<User>,
    headers: &HeaderMap,
) -> Html<String> {
    let content = crate::routes::read_content_page(name, lang, fallback);
    Html(if headers.get("hx-request").is_some() {
        content
    } else {
        render_main(user, lang, content)
    })
}

async fn get_technical(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "technical",
        "<p>Technical information not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_receiver(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "receiver",
        "<p>Receiver documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_data_formats(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "data-formats",
        "<p>Data format documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_pointing(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "pointing",
        "<p>Pointing documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_horizon(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "horizon",
        "<p>Horizon documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_optics(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "optics",
        "<p>Optics documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_rot2prog(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "rot2prog",
        "<p>ROT2PROG documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}

async fn get_lna(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    content_page(
        "lna",
        "<p>LNA documentation not available.</p>",
        lang,
        user,
        &headers,
    )
}
