use gpui::prelude::*;
use gpui::{Context, Window, div};

pub struct ConnectServer;

impl ConnectServer {
    pub fn new(_cancel: bool, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for ConnectServer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
