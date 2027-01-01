use std::sync::Arc;

use e87_engine::{Connection, Engine, State, Trace};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::*;

/// The window: connection at the top, live traffic below.
pub struct Shell {
    state: Arc<State>,
    trace: Arc<Trace>,
}

impl Shell {
    pub fn new(engine: Engine, cx: &mut Context<Self>) -> Self {
        let (mut state, mut trace) = (engine.state(), engine.trace());
        let shell = Self {
            state: state.borrow_and_update().clone(),
            trace: trace.borrow_and_update().clone(),
        };
        cx.spawn(async move |this, cx| {
            // Holding the engine here keeps it running for as long as the window is open.
            let _engine = engine;
            loop {
                tokio::select! {
                    changed = state.changed() => if changed.is_err() { return },
                    changed = trace.changed() => if changed.is_err() { return },
                }
                let state = state.borrow_and_update().clone();
                let trace = trace.borrow_and_update().clone();
                let updated = this.update(cx, |this, cx| {
                    (this.state, this.trace) = (state, trace);
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        })
        .detach();
        shell
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connection = match &self.state.connection {
            Connection::Disconnected => "Not connected".into(),
            Connection::Connecting {
                address,
                problem: None,
            } => format!("Connecting to {address}"),
            Connection::Connecting {
                address,
                problem: Some(problem),
            } => format!("Trying {address} again: {problem}"),
            Connection::Connected { hub, .. } => hub.name.clone(),
        };
        let rows = self.trace.rows.iter().map(|((bus, id), row)| {
            let name = self
                .state
                .messages
                .get(*bus, *id)
                .map_or(String::new(), |message| message.name.clone());
            h_flex()
                .gap_4()
                .child(div().w(px(70.)).child(bus.label()))
                .child(div().w(px(70.)).child(id.to_string()))
                .child(div().w(px(180.)).child(row.latest.frame.data.to_string()))
                .child(name)
        });
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().font_semibold().child(connection))
            .child(v_flex().gap_1().text_sm().children(rows))
    }
}
