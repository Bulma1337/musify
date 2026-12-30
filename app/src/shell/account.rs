//! The account menu in the title bar: the connected server and user, switching between saved servers,
//! adding one, settings and signing out.

use gpui::prelude::*;
use gpui::{App, Role, Window, div};
use musify_core::i18n::{t, t_with};
use musify_core::model::ServerConfig;
use musify_ui::*;

use crate::state::actions::with_session;
use crate::state::{AppState as _, Route};

/// "music.example.com": the address without scheme (it never contains credentials).
fn host(server: &ServerConfig) -> &str {
    let address = server
        .url
        .split_once("://")
        .map_or(&*server.url, |(_, rest)| rest);
    address.split('/').next().unwrap_or(address)
}

fn initial(server: &ServerConfig) -> String {
    let name = if server.username.trim().is_empty() {
        &server.name
    } else {
        &server.username
    };
    let first = name.trim().chars().next();
    first.map_or_else(|| "?".to_owned(), |first| first.to_uppercase().collect())
}

pub fn account_button(window: &mut Window, cx: &mut App) -> Option<impl IntoElement + use<>> {
    let server = cx.session().active_server()?.clone();
    let accent = cx.accent();
    let state = Interaction::new("account", window, cx);
    let place = Probe::new("account", window, cx);
    let bounds = place.clone();
    Some(
        state
            .track(div().id("account"))
            .role(Role::Button)
            .aria_label(t("account.menu"))
            .tip(format!("{} · {}", server.username, server.name))
            .occlude()
            .relative()
            .mx(u(4.))
            .flex_none()
            .self_center()
            .size(u(32.))
            .center()
            .cursor_pointer()
            .child(
                button::scaled_layer(if state.hovered { 1.05 } else { 1. })
                    .rounded_full()
                    .bg(accent.fill()),
            )
            .children(state.ring(999., cx))
            .child(place.element())
            .child(
                div()
                    .relative()
                    .type_sm()
                    .bold()
                    .text_color(accent.on)
                    .child(initial(&server)),
            )
            .on_click(move |_, window, cx| {
                open_menu(menu(cx), Anchor::below_end(bounds.bounds()), window, cx);
            }),
    )
}

fn menu(cx: &App) -> Menu {
    let session = cx.session();
    let Some(active) = session.active_server().cloned() else {
        return Menu::new();
    };
    let mut place = format!("{} · {}", active.name, host(&active));
    if session.offline {
        place = format!("{place} · {}", t("account.offline"));
    }
    let user = active.username.clone();
    let servers = session.servers.iter().map(|server| {
        let is_active = server.id == active.id;
        let id = server.id.clone();
        MenuItem::new(server.name.clone())
            .detail(format!("{} · {}", server.username, host(server)))
            .checked(is_active, cx)
            .on_select(move |_, cx| {
                if !is_active {
                    let id = id.clone();
                    with_session(cx, move |session| session.switch_server(&id));
                }
            })
    });
    let sign_out = t_with("account.signOut", &[("server", active.name.clone().into())]);
    Menu::new()
        .custom(move |_, _| {
            div()
                .px(u(12.))
                .pt(u(8.))
                .pb(u(6.))
                .child(div().truncate().bold().child(user.clone()))
                .child(
                    div()
                        .truncate()
                        .type_xs()
                        .text_color(theme::subdued())
                        .child(place.clone()),
                )
                .into_any_element()
        })
        .separator()
        .label(t("account.servers"))
        .items(servers)
        .item(
            MenuItem::new(t("account.addServer"))
                .icon(icon(Icon::Plus))
                .on_select(|_, cx| with_session(cx, |session| session.set_adding(true))),
        )
        .separator()
        .item(
            MenuItem::new(t("settings.title"))
                .icon(icon(Icon::Settings))
                .on_select(|_, cx| cx.navigate(Route::Settings)),
        )
        .item(
            MenuItem::new(sign_out)
                .icon(icon(Icon::LogOut))
                .on_select(move |window, cx| confirm_sign_out(&active, window, cx)),
        )
}

fn confirm_sign_out(server: &ServerConfig, window: &mut Window, cx: &mut App) {
    let id = server.id.clone();
    let title = t_with(
        "account.signOutTitle",
        &[("server", server.name.clone().into())],
    );
    confirm(
        Confirm {
            title: title.into(),
            text: t("account.signOutBody").into(),
            cancel: t("account.cancel").into(),
            confirm: t("account.signOutConfirm").into(),
            danger: true,
        },
        window,
        cx,
        move |_, cx| {
            let id = id.clone();
            with_session(cx, move |session| session.remove_server(&id));
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(url: &str, username: &str) -> ServerConfig {
        serde_json::from_value(serde_json::json!({
            "id": "1", "kind": "subsonic", "name": "heim", "url": url, "username": username,
            "addedAt": "2026-01-01T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn shows_the_address_without_scheme_and_path() {
        assert_eq!(
            host(&server("https://music.example.com/navi", "")),
            "music.example.com"
        );
        assert_eq!(host(&server("http://10.0.0.2:4533", "")), "10.0.0.2:4533");
    }

    #[test]
    fn letter_of_the_user_or_the_server() {
        assert_eq!(initial(&server("", "ärzte")), "Ä");
        assert_eq!(initial(&server("", " ")), "H");
    }
}
