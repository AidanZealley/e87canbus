//! What a board says to itself, which only USB carries.

use cancraft_engine::Module;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::ModulePage;
use crate::inspector::mono;
use crate::look::{self, Look as _, button};

impl ModulePage {
    /// Follows the newest line for as long as that is what is in view.
    pub(super) fn render_log(
        &self,
        module: &Module,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = cx.palette();
        if at_the_end(&self.log) {
            self.log.scroll_to_bottom();
        }
        let lines: Vec<String> = module.log.iter().cloned().collect();
        let text = lines.join("\n");
        let empty = lines.is_empty().then(|| {
            div()
                .text_color(palette.quiet)
                .child("Nothing yet. The board's reset button makes it say how it starts.")
        });
        v_flex()
            .id("debug-log")
            .test_support()
            .flex_none()
            .h(px(220.))
            .border_t_1()
            .border_color(palette.line)
            .child(
                h_flex()
                    .flex_none()
                    .h(look::TOOLBAR)
                    .px_4()
                    .justify_between()
                    .child(div().font_medium().child("Debug log"))
                    .children((!text.is_empty()).then(|| {
                        button("copy-log").label("Copy").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        })
                    })),
            )
            .child(
                div()
                    .id("log-lines")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.log)
                    .px_4()
                    .pb_3()
                    .children(empty)
                    .child(mono(cx).text_color(palette.text).children(
                        lines.into_iter().enumerate().map(|(index, line)| {
                            div().id(("log-line", index)).test_support().child(line)
                        }),
                    )),
            )
    }
}

/// Or near enough, as a line can be half out of view.
fn at_the_end(log: &ScrollHandle) -> bool {
    -log.offset().y >= log.max_offset().y - px(8.)
}
