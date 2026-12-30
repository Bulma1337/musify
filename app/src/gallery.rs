//! All parts of the design system on one page, for checking them by eye (`--shots`).

use gpui::prelude::*;
use gpui::{Bounds, Context, Entity, Window, div, point, px, size};
use musify_ui::*;

pub struct Gallery {
    scroll: Scroll,
    name: Entity<InputState>,
    password: Entity<InputState>,
    volume: f32,
    on: bool,
    mode: usize,
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = text_input("geheim", "", window, cx);
        password.update(cx, |state, cx| state.set_masked(true, window, cx));
        Self {
            scroll: Scroll::new(),
            name: text_input("", "http://192.168.1.10:4533", window, cx),
            password,
            volume: 0.62,
            on: true,
            mode: 1,
        }
    }

    pub fn open(&self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            "menu" => {
                let sub = Menu::new()
                    .item(MenuItem::new("Neue Playlist").icon(icon(Icon::Plus)))
                    .separator()
                    .items((0..30).map(|i| MenuItem::new(format!("Playlist {i}"))));
                let menu = Menu::new()
                    .item(MenuItem::new("Zur Warteschlange hinzufügen").icon(icon(Icon::ListEnd)))
                    .item(MenuItem::new("Als Nächstes wiedergeben").icon(icon(Icon::ListStart)))
                    .separator()
                    .item(
                        MenuItem::new("Zur Playlist hinzufügen")
                            .icon(icon(Icon::ListPlus))
                            .submenu(sub),
                    )
                    .item(MenuItem::new("Zu Favoriten hinzufügen").icon(icon(Icon::Heart)))
                    .separator()
                    .item(
                        MenuItem::new("Künstlerseite öffnen")
                            .icon(icon(Icon::Mic2))
                            .disabled(true),
                    );
                open_menu(menu, Anchor::Point(point(px(490.), px(462.))), window, cx);
            }
            "dialog" => confirm(
                Confirm {
                    title: "Playlist löschen?".into(),
                    text: "„Abendfahrt“ wird vom Server gelöscht. Das lässt sich nicht rückgängig machen.".into(),
                    cancel: "Abbrechen".into(),
                    confirm: "Löschen".into(),
                    danger: true,
                },
                window,
                cx,
                |_, cx| toast("Gelöscht", cx),
            ),
            "toast" => {
                toast("Zur Warteschlange hinzugefügt", cx);
                toast_error("Der Server ist nicht erreichbar.", cx);
            }
            "account" => {
                let button = Bounds::new(point(px(1244.), px(16.)), size(px(32.), px(32.)));
                let menu = Menu::new()
                    .custom(|_, _| {
                        div()
                            .px(u(12.))
                            .pt(u(8.))
                            .pb(u(6.))
                            .child(div().bold().child("musify"))
                            .child(
                                div()
                                    .type_xs()
                                    .text_color(theme::subdued())
                                    .child("Navidrome (lokal) · 127.0.0.1:4533"),
                            )
                            .into_any_element()
                    })
                    .separator()
                    .label("Server")
                    .item(
                        MenuItem::new("Navidrome (lokal)")
                            .detail("musify · 127.0.0.1:4533")
                            .checked(true, cx),
                    )
                    .item(MenuItem::new("Server hinzufügen").icon(icon(Icon::Plus)))
                    .separator()
                    .item(MenuItem::new("Einstellungen").icon(icon(Icon::Settings)));
                open_menu(menu, Anchor::below_end(button), window, cx);
            }
            _ => {}
        }
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = cx.accent();
        let row = || div().flex().items_center().gap(u(16.));
        let set_volume = cx.listener(|this, value: &f32, _, cx| {
            this.volume = *value;
            cx.notify();
        });
        let types = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .type_3xl()
                    .extrabold()
                    .tight()
                    .child("Guten Abend, Überschrift 30"),
            )
            .child(
                div()
                    .type_2xl()
                    .bold()
                    .tight()
                    .child("Zuletzt hinzugefügt 24"),
            )
            .child(div().type_base().child("Pulse Width 16/24"))
            .child(
                div()
                    .type_sm()
                    .text_color(theme::subdued())
                    .child("Artist A 14/20"),
            )
            .child(div().type_xs().bold().widest().child("DEIN RÜCKBLICK 12"));
        let rows = virtual_rows(
            "rows",
            |_, window| (500, upx(56., window)),
            |index, _, _, _| {
                div()
                    .id(("row", index))
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(u(16.))
                    .px(u(16.))
                    .rounded(u(4.))
                    .hover(|this| this.bg(theme::highlight()))
                    .child(
                        div()
                            .w(u(36.))
                            .text_right()
                            .text_color(theme::subdued())
                            .child(format!("{}", index + 1)),
                    )
                    .child(format!("Titel {}", index + 1))
                    .into_any_element()
            },
        );
        scroll_area("gallery", &self.scroll)
            .p(u(24.))
            .flex()
            .flex_col()
            .gap(u(20.))
            .child(types)
            .child(
                row()
                    .child(Button::new("b1", "Verbinden").on_click(|_, _, cx| toast("Klick", cx)))
                    .child(Button::new("b2", "Abbrechen").secondary())
                    .child(Button::new("b3", "Später").ghost())
                    .child(Button::new("b4", "Löschen").danger().size(ButtonSize::Sm))
                    .child(Button::new("b5", "Lädt").loading(true))
                    .child(
                        Button::new("b6", "Wiedergabe")
                            .size(ButtonSize::Lg)
                            .icon(icon(Icon::Play).filled(true)),
                    ),
            )
            .child(
                row()
                    .child(IconButton::new("i1", Icon::Shuffle, "Zufällig"))
                    .child(IconButton::new("i2", Icon::Repeat, "Wiederholen").active(true))
                    .child(
                        IconButton::new("i3", Icon::SkipForward, "Weiter")
                            .icon(|icon| icon.filled(true)),
                    )
                    .child(
                        IconButton::new("i4", Icon::Heart, "Favorit")
                            .size(40.)
                            .icon_size(28.),
                    )
                    .child(IconButton::new("i5", Icon::Trash2, "Entfernen").disabled(true))
                    .child(Spinner::new(24.))
                    .child(icon(Icon::Heart).size(24.).filled(true).color(accent.base))
                    .child(
                        icon(Icon::Disc3)
                            .size(48.)
                            .stroke(1.5)
                            .color(theme::muted()),
                    ),
            )
            .child(
                row()
                    .child(
                        Switch::new("s1", "An", self.on).on_change(
                            cx.listener(|this, on: &bool, _, cx| {
                                this.on = *on;
                                cx.notify();
                            })
                            .to_value(),
                        ),
                    )
                    .child(Switch::new("s2", "Aus", !self.on))
                    .child(Switch::new("s3", "Fest", true).disabled(true))
                    .child(
                        Segmented::new(
                            "seg",
                            "Lautstärke angleichen",
                            self.mode,
                            ["Aus", "Titel", "Album", "Automatisch"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, label)| Choice::new(i, label))
                                .collect(),
                        )
                        .on_change(cx.listener(
                            |this, mode: &usize, _, cx| {
                                this.mode = *mode;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div().w(u(300.)).child(
                    Slider::new("volume", "Lautstärke", self.volume)
                        .on_change(move |value, window, cx| set_volume(&value, window, cx)),
                ),
            )
            .child(div().w(u(420.)).child(RangeSlider::new(
                "bass",
                "Bass",
                2.5,
                -12.0..=12.0,
                0.5,
                |value| format!("{value:+.1} dB").into(),
            )))
            .child(
                row()
                    .items_start()
                    .child(
                        TextField::new("Adresse", &self.name)
                            .hint("Mit http:// oder https://")
                            .w(u(300.)),
                    )
                    .child(
                        TextField::new("Passwort", &self.password)
                            .revealable("Anzeigen", "Verbergen")
                            .error(Some("Benutzername oder Passwort ist falsch.".into()))
                            .w(u(300.)),
                    )
                    .child(
                        select("lang", "Sprache", "Deutsch", |cx| {
                            Menu::new()
                                .item(MenuItem::new("Deutsch").checked(true, cx))
                                .item(MenuItem::new("English"))
                        })
                        .w(u(200.)),
                    ),
            )
            .child(div().w(u(200.)).type_sm().child(Marquee::new(
                "marquee",
                theme::surface(),
                "Ein sehr langer Titel, der nicht in die Zeile passt (Remastered 2019)",
            )))
            .child(sticky(
                0.,
                None,
                div()
                    .w_full()
                    .h(u(36.))
                    .bg(theme::elevated())
                    .px(u(16.))
                    .child("Bleibt oben stehen"),
            ))
            .child(rows)
    }
}
