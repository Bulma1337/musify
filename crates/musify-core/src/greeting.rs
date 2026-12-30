//! The greeting on the home page.

/// The i18n key of the greeting for a local hour of day (0–23).
pub fn greeting_for_hour(hour: u32) -> &'static str {
    match hour {
        5..=10 => "home.greeting.morning",
        11..=17 => "home.greeting.day",
        _ => "home.greeting.evening",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_greeting_for_the_hour() {
        for (hour, expected) in [
            (0, "evening"),
            (4, "evening"),
            (5, "morning"),
            (10, "morning"),
            (11, "day"),
            (17, "day"),
            (18, "evening"),
            (23, "evening"),
        ] {
            assert_eq!(
                greeting_for_hour(hour),
                format!("home.greeting.{expected}"),
                "hour {hour}"
            );
        }
    }
}
