//! The slides of the Recap.

use gpui::prelude::*;
use gpui::{AnyElement, Div, Hsla, Role, div};
use musify_core::history::StatRow;
use musify_core::i18n::format::{
    DateStyle, NameStyle, format_day_number, format_decimal, format_number, month_name,
};
use musify_core::i18n::{t, t_with};
use musify_core::recap::insights::{Metrics, PersonalityId};
use musify_core::recap::palette::RecapPalette;
use musify_core::recap::{RecapData, SlideId};
use musify_ui::theme::shadow;
use musify_ui::*;

use super::charts::{genre_bars, hour_chart, month_chart};
use super::timing::{Steps, count_up, eased, rise, stagger};
use crate::media::*;

/// The colors of the year, ready to paint with.
#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub ink: Hsla,
    pub soft: Hsla,
    pub accent: Hsla,
    pub panel: Hsla,
    /// The first color of the background, for text on `ink`.
    pub bg: Hsla,
}

impl Colors {
    pub fn of(palette: &RecapPalette) -> Self {
        Self {
            ink: theme::hex(palette.ink),
            soft: theme::hex(palette.ink_soft),
            accent: theme::hex(palette.accent),
            panel: theme::hex(palette.panel.rgb).opacity(palette.panel.alpha as f32),
            bg: theme::hex(palette.bg_from),
        }
    }
}

/// What a slide is drawn from.
pub(super) struct Slide<'a> {
    pub data: &'a RecapData,
    pub colors: Colors,
    pub preview: bool,
    /// Width of the slide's content in design pixels.
    pub width: f32,
    /// Width of the whole stage, which the large type follows.
    pub stage: f32,
    /// Seconds since the slide appeared.
    pub t: f32,
}

/// `clamp(min, share of the stage, max)` for type that grows with the stage.
fn fluid(stage: f32, share: f32, min: f32, max: f32) -> f32 {
    (stage * share).clamp(min, max)
}

fn kicker(text: String, c: Colors) -> Div {
    div()
        .type_sm()
        .bold()
        .widest()
        .text_color(c.soft)
        .child(text.to_uppercase())
}

fn headline(text: String, xl: bool, stage: f32, c: Colors) -> Div {
    let (size, leading) = match xl {
        true => (fluid(stage, 0.11, 40., 88.), 0.95),
        false => (fluid(stage, 0.065, 28., 52.), 1.05),
    };
    div()
        .type_px(size, size * leading)
        .extrabold()
        .tight()
        .text_color(c.ink)
        .child(balanced(text))
}

/// A line of secondary text in the large size.
fn lead(text: String, c: Colors) -> Div {
    div().type_lg().text_color(c.soft).child(text)
}

/// A small pill on the panel color, only as wide as its text.
fn chip(text: String, color: Hsla, c: Colors) -> Div {
    div().flex().child(
        div()
            .rounded_full()
            .px(u(16.))
            .py(u(6.))
            .bg(c.panel)
            .type_sm()
            .bold()
            .text_color(color)
            .child(text),
    )
}

fn big_number(value: String, label: Option<String>, stage: f32, c: Colors) -> Div {
    let size = fluid(stage, 0.19, 64., 152.);
    div()
        .flex()
        .flex_col()
        .gap(u(4.))
        .child(
            div()
                .type_px(size, size)
                .extrabold()
                .tight()
                .tabular()
                .text_color(c.accent)
                .child(value),
        )
        .children(label.map(|label| div().type_xl().semibold().text_color(c.ink).child(label)))
}

/// A small heading in capitals above a title and an artist.
fn titled(label: String, title: &str, artist: Option<&str>, c: Colors) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .type_xs()
                .bold()
                .wider()
                .text_color(c.soft)
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .truncate()
                .type_lg()
                .bold()
                .text_color(c.ink)
                .child(title.to_owned()),
        )
        .children(artist.map(|artist| {
            div()
                .truncate()
                .type_sm()
                .text_color(c.soft)
                .child(artist.to_owned())
        }))
}

fn body(width: f32) -> Div {
    div().flex().flex_col().gap(u(20.)).w(u(width))
}

/// One slide. `buttons` are those of the closing slide.
pub(super) fn slide(id: SlideId, args: &Slide, buttons: Option<AnyElement>) -> AnyElement {
    let c = args.colors;
    let mut steps = Steps::new(args.t);
    let data = args.data;
    let content = body(args.width);
    match id {
        SlideId::Intro => intro(content, args, &mut steps),
        SlideId::Minutes => minutes(content, args, &mut steps),
        SlideId::TopSong => top_song(content, args, &mut steps),
        SlideId::TopSongs => ranked(
            content,
            args,
            &mut steps,
            t("recap.slides.topSongs.kicker"),
            t("recap.slides.topSongs.headline"),
            &data.top_songs,
            Kind::Songs,
        ),
        SlideId::TopArtists => {
            let artist = data
                .top_artists
                .first()
                .map_or("", |row| row.title.as_str());
            ranked(
                content,
                args,
                &mut steps,
                t("recap.slides.topArtists.kicker"),
                t_with(
                    "recap.slides.topArtists.headline",
                    &[("artist", artist.into())],
                ),
                &data.top_artists,
                Kind::Artists,
            )
        }
        SlideId::TopAlbums => ranked(
            content,
            args,
            &mut steps,
            t("recap.slides.topAlbums.kicker"),
            t("recap.slides.topAlbums.headline"),
            &data.top_albums,
            Kind::Albums,
        ),
        SlideId::Genres => {
            let genre = data.genres.first().map_or("", |g| g.row.title.as_str());
            let title = t_with("recap.slides.genres.headline", &[("genre", genre.into())]);
            let content = content
                .child(steps.rise(kicker(t("recap.slides.genres.kicker"), c)))
                .child(steps.rise(headline(title, false, args.stage, c)));
            let start = steps.delay();
            content.child(genre_bars(&data.genres, c, args.width, start, args.t))
        }
        SlideId::Personality => personality(content, args, &mut steps),
        SlideId::TimeOfDay => time_of_day(content, args, &mut steps),
        SlideId::Streak => streak(content, args, &mut steps),
        SlideId::Discoveries => discoveries(content, args, &mut steps),
        SlideId::Months => months(content, args, &mut steps),
        SlideId::Summary => summary(content, args, &mut steps, buttons),
    }
    .into_any_element()
}

fn intro(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let year = args.data.year.to_string();
    let title = t_with("recap.title", &[("year", year.into())]);
    let mut content = content
        .child(steps.rise(kicker(t("recap.slides.intro.kicker"), c)))
        .child(steps.rise(headline(title, true, args.stage, c)))
        .child(steps.rise(lead(t("recap.slides.intro.text"), c).max_w(u(448.))));
    if args.preview {
        content = content.child(steps.rise(chip(t("recap.previewNote"), c.ink, c)));
    }
    content
}

fn minutes(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let data = args.data;
    let counted = count_up(data.minutes, args.t, 1.6);
    let detail = t_with(
        "recap.slides.minutes.detail",
        &[("days", data.days.into()), ("hours", data.hours.into())],
    );
    let tiles = [
        (data.summary.plays, "recap.slides.minutes.plays"),
        (data.summary.distinct_tracks, "recap.slides.minutes.tracks"),
        (data.summary.active_days, "recap.slides.minutes.days"),
    ]
    .map(|(value, label)| {
        div()
            .flex_1()
            .min_w_0()
            .rounded(u(12.))
            .p(u(12.))
            .bg(c.panel)
            .child(
                div()
                    .type_2xl()
                    .extrabold()
                    .tabular()
                    .text_color(c.ink)
                    .child(format_number(value as f64)),
            )
            .child(div().type_xs().text_color(c.soft).child(t(label)))
    });
    content
        .child(steps.rise(kicker(t("recap.slides.minutes.kicker"), c)))
        .child(steps.rise(big_number(
            format_number(counted as f64),
            Some(t("recap.slides.minutes.unit")),
            args.stage,
            c,
        )))
        .child(steps.rise(lead(detail, c)))
        .child(steps.rise(div().pt(u(8.)).flex().gap(u(12.)).children(tiles)))
}

fn top_song(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let content = content.child(steps.rise(kicker(t("recap.slides.topSong.kicker"), c)));
    let Some(song) = args.data.top_songs.first() else {
        return content;
    };
    let edge = fluid(args.stage, 0.32, 120., 220.);
    let title = fluid(args.stage, 0.07, 28., 56.);
    let plays = t_with(
        "recap.slides.topSong.plays",
        &[("count", song.plays.into())],
    );
    let cover = Cover::new(song.cover.as_deref(), edge).shadow(vec![shadow(12., 40., 0.35)]);
    let texts = div()
        .flex()
        .flex_col()
        .gap(u(4.))
        .flex_1()
        .flex_basis(u(224.))
        .min_w_0()
        .child(
            div()
                .type_px(title, title * 1.05)
                .extrabold()
                .tight()
                .text_color(c.ink)
                .child(song.title.clone()),
        )
        .children(
            song.artist
                .clone()
                .map(|artist| div().type_xl().semibold().text_color(c.soft).child(artist)),
        )
        .child(chip(plays, c.accent, c).mt(u(8.)));
    content.child(
        steps.rise(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(u(24.))
                .child(cover)
                .child(texts),
        ),
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Songs,
    Artists,
    Albums,
}

fn ranked_row(args: &Slide, index: usize, row: &StatRow, kind: Kind) -> Div {
    let c = args.colors;
    let big = index == 0;
    let round = kind == Kind::Artists;
    let edge = if big { 72. } else { 52. };
    let fallback = if round {
        Fallback::Artist
    } else {
        Fallback::Album
    };
    let subtitle = (!round).then(|| row.artist.clone()).flatten();
    let count = t_with("recap.plays", &[("count", row.plays.into())]);
    // Narrow stages only have room for the number.
    let plays = if args.stage >= 448. {
        count.clone()
    } else {
        format_number(row.plays as f64)
    };
    let title = div()
        .id(("recap-title", index))
        .truncate()
        .bold()
        .text_color(c.ink)
        .map(|this| match big {
            true => this.type_2xl(),
            false => this.type_lg(),
        })
        .tip(row.title.clone())
        .child(row.title.clone());
    div()
        .flex()
        .items_center()
        .gap(u(16.))
        .child(
            div()
                .flex_none()
                .w(u(28.))
                .flex()
                .justify_end()
                .type_2xl()
                .extrabold()
                .tabular()
                .text_color(c.accent)
                .child((index + 1).to_string()),
        )
        .child(
            div().flex_none().w(u(72.)).flex().justify_center().child(
                Cover::new(row.cover.as_deref(), edge)
                    .round(round)
                    .fallback(fallback)
                    .flat(),
            ),
        )
        .child(div().flex_1().min_w_0().child(title).children(
            subtitle.map(|artist| div().truncate().type_sm().text_color(c.soft).child(artist)),
        ))
        .child(
            div()
                .id(("recap-plays", index))
                .flex_none()
                .type_sm()
                .tabular()
                .text_color(c.soft)
                .tip(count)
                .child(plays),
        )
}

fn ranked(
    content: Div,
    args: &Slide,
    steps: &mut Steps,
    above: String,
    title: String,
    rows: &[StatRow],
    kind: Kind,
) -> Div {
    let c = args.colors;
    let content = content
        .child(steps.rise(kicker(above, c)))
        .child(steps.rise(headline(title, false, args.stage, c)));
    let start = steps.delay();
    let list = rows
        .iter()
        .enumerate()
        .map(|(i, row)| rise(args.t, start + stagger(i), ranked_row(args, i, row, kind)));
    content.child(div().flex().flex_col().gap(u(12.)).children(list))
}

fn personality_icon(id: PersonalityId) -> Icon {
    match id {
        PersonalityId::NightOwl => Icon::Moon,
        PersonalityId::EarlyBird => Icon::Sunrise,
        PersonalityId::Explorer => Icon::Compass,
        PersonalityId::Loyalist => Icon::Repeat,
        PersonalityId::GenreHopper => Icon::Layers,
        PersonalityId::WeekendListener => Icon::CalendarDays,
        PersonalityId::AllRounder => Icon::Disc3,
    }
}

fn percent(share: f64) -> u32 {
    (share * 100.).round() as u32
}

/// The number behind the verdict.
fn fact(id: PersonalityId, metrics: &Metrics) -> String {
    let share = |key: &str, value: f64| t_with(key, &[("percent", percent(value).into())]);
    let genres = |key: &str| t_with(key, &[("count", metrics.genre_count.into())]);
    match id {
        PersonalityId::NightOwl => share("recap.slides.personality.factNight", metrics.night_share),
        PersonalityId::EarlyBird => share(
            "recap.slides.personality.factMorning",
            metrics.morning_share,
        ),
        PersonalityId::Explorer => share(
            "recap.slides.personality.factExplore",
            metrics.explore_share,
        ),
        PersonalityId::Loyalist => {
            let value = format_decimal(metrics.repeat_factor, 0, 1);
            t_with(
                "recap.slides.personality.factRepeat",
                &[("value", value.into())],
            )
        }
        PersonalityId::GenreHopper => genres("recap.slides.personality.factGenres"),
        PersonalityId::WeekendListener => share(
            "recap.slides.personality.factWeekend",
            metrics.weekend_share,
        ),
        PersonalityId::AllRounder => genres("recap.slides.personality.factAllRounder"),
    }
}

/// The name of a listener type.
pub(super) fn personality_name(id: PersonalityId) -> String {
    t(&format!("recap.personality.{}.name", id.key()))
}

fn personality(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let found = args.data.personality;
    let disc = div()
        .size(u(80.))
        .rounded_full()
        .bg(c.panel)
        .center()
        .child(
            icon(personality_icon(found.id))
                .size(40.)
                .stroke(1.5)
                .color(c.accent),
        );
    let text = t(&format!("recap.personality.{}.text", found.id.key()));
    content
        .child(steps.rise(kicker(t("recap.slides.personality.kicker"), c)))
        .child(steps.rise(div().flex().child(disc)))
        .child(steps.rise(headline(personality_name(found.id), true, args.stage, c)))
        .child(steps.rise(lead(text, c).max_w(u(512.))))
        .child(steps.rise(chip(fact(found.id, &found.metrics), c.ink, c)))
}

fn time_of_day(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let content = content.child(steps.rise(kicker(t("recap.slides.timeOfDay.kicker"), c)));
    let Some(time) = &args.data.time_of_day else {
        return content;
    };
    let part = t(&format!("recap.slides.timeOfDay.part.{}", time.part.key()));
    let detail = t_with(
        "recap.slides.timeOfDay.detail",
        &[
            ("percent", percent(time.share).into()),
            ("hour", time.peak_hour.into()),
        ],
    );
    let content = content
        .child(steps.rise(headline(part, true, args.stage, c)))
        .child(steps.rise(lead(detail, c)));
    let chart = div()
        .id("recap-hours")
        .role(Role::Image)
        .aria_label(t("recap.slides.timeOfDay.chart"))
        .child(hour_chart(time, c, steps));
    content.child(chart)
}

fn streak(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let streak = args.data.streak;
    let above = steps.rise(kicker(t("recap.slides.streak.kicker"), c));
    let flame = steps.rise(div().child(icon(Icon::Flame).size(56.).stroke(1.5).color(c.accent)));
    let days = count_up(streak.days, args.t, 1.2).to_string();
    let unit = t_with("recap.slides.streak.unit", &[("count", streak.days.into())]);
    let number = steps.rise(big_number(days, Some(unit), args.stage, c));
    let day = |day| format_day_number(day, DateStyle::DayMonth);
    let range = t_with(
        "recap.slides.streak.range",
        &[
            ("from", day(streak.start_day).into()),
            ("to", day(streak.end_day).into()),
        ],
    );
    content
        .child(above)
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(16.))
                .child(flame)
                .child(number),
        )
        .child(steps.rise(lead(range, c)))
}

fn discoveries(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let found = &args.data.summary.discoveries;
    let count = count_up(found.tracks, args.t, 1.2);
    let unit = t_with(
        "recap.slides.discoveries.unit",
        &[("count", found.tracks.into())],
    );
    let mut content = content
        .child(steps.rise(kicker(t("recap.slides.discoveries.kicker"), c)))
        .child(steps.rise(big_number(
            format_number(count as f64),
            Some(unit),
            args.stage,
            c,
        )));
    if found.artists > 0 {
        let artists = t_with(
            "recap.slides.discoveries.artists",
            &[("count", found.artists.into())],
        );
        content = content.child(steps.rise(lead(artists, c)));
    }
    if let Some(best) = found.top.first() {
        let card = div()
            .flex()
            .items_center()
            .gap(u(16.))
            .rounded(u(16.))
            .p(u(12.))
            .bg(c.panel)
            .child(Cover::new(best.cover.as_deref(), 64.).flat())
            .child(titled(
                t("recap.slides.discoveries.best"),
                &best.title,
                best.artist.as_deref(),
                c,
            ));
        // Only as wide as what is in it.
        content = content.child(steps.rise(div().flex().child(card.min_w_0())));
    }
    content
}

fn months(content: Div, args: &Slide, steps: &mut Steps) -> Div {
    let c = args.colors;
    let data = args.data;
    let peak = data
        .peak_month
        .as_ref()
        .and_then(|peak| data.months.iter().position(|m| m.month == peak.month));
    let mut content = content.child(steps.rise(kicker(t("recap.slides.months.kicker"), c)));
    if let (Some(month), Some(index)) = (&data.peak_month, peak) {
        let minutes = format_number((month.ms as f64 / 60_000.).round());
        let title = t_with(
            "recap.slides.months.headline",
            &[
                (
                    "month",
                    month_name(index as u32 + 1, NameStyle::Long).into(),
                ),
                ("minutes", minutes.into()),
            ],
        );
        content = content.child(steps.rise(headline(title, false, args.stage, c)));
    }
    content.child(month_chart(&data.months, peak, c, args.width, steps))
}

fn summary(content: Div, args: &Slide, steps: &mut Steps, buttons: Option<AnyElement>) -> Div {
    let c = args.colors;
    let data = args.data;
    let year = data.year.to_string();
    let title = t_with("recap.title", &[("year", year.into())]);
    let above = steps.rise(kicker(t("recap.slides.summary.kicker"), c));
    let title = steps.rise(headline(title, false, args.stage, c));

    let song = data.top_songs.first().map(|song| {
        div()
            .flex()
            .items_center()
            .gap(u(12.))
            .child(Cover::new(song.cover.as_deref(), 56.).flat())
            .child(titled(
                t("recap.slides.summary.song"),
                &song.title,
                song.artist.as_deref(),
                c,
            ))
    });
    let mut facts = vec![(
        t("recap.slides.summary.minutes"),
        format_number(data.minutes as f64),
    )];
    if let Some(artist) = data.top_artists.first() {
        facts.push((t("recap.slides.summary.artist"), artist.title.clone()));
    }
    if let Some(genre) = data.genres.first() {
        facts.push((t("recap.slides.summary.genre"), genre.row.title.clone()));
    }
    facts.push((
        t("recap.slides.summary.personality"),
        personality_name(data.personality.id),
    ));
    // Two columns inside the panel's padding.
    let column = (args.width - 32. - 16.) / 2.;
    let grid = facts.chunks(2).map(|pair| {
        div()
            .flex()
            .gap(u(16.))
            .children(pair.iter().map(|(label, value)| {
                div()
                    .w(u(column))
                    .min_w_0()
                    .child(div().type_xs().text_color(c.soft).child(label.clone()))
                    .child(
                        div()
                            .truncate()
                            .bold()
                            .text_color(c.ink)
                            .child(value.clone()),
                    )
            }))
    });
    let panel = steps.rise(
        div()
            .flex()
            .flex_col()
            .gap(u(12.))
            .rounded(u(16.))
            .p(u(16.))
            .bg(c.panel)
            .children(song)
            .child(div().flex().flex_col().gap(u(8.)).children(grid)),
    );
    let delay = steps.delay();
    content
        .child(above)
        .child(title)
        .child(panel)
        // The buttons only fade: moving them would move their targets.
        .children(buttons.map(|buttons| div().opacity(eased(args.t, delay, 0.55)).child(buttons)))
        .when(args.preview, |this| {
            this.child(
                div()
                    .type_sm()
                    .text_color(c.soft)
                    .child(t("recap.previewNote")),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_type_follows_the_stage_within_limits() {
        assert_eq!(fluid(568., 0.11, 40., 88.).round(), 62.);
        assert_eq!(fluid(200., 0.11, 40., 88.), 40.);
        assert_eq!(fluid(2000., 0.11, 40., 88.), 88.);
    }
}
