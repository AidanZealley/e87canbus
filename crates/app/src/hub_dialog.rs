//! Choosing which hub to talk to.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{App, AppContext as _, ParentElement as _, Styled as _, Window, div, rems};

use crate::fake_car::{Sort, buttons};

/// Asks for an address, starting from the current one.
pub fn open(
    current: &str,
    connect: impl Fn(String, &mut Window, &mut App) + 'static,
    fake_car: impl Fn(Sort, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let address = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Address and port")
            .default_value(current.to_owned())
    });
    address.update(cx, |address, cx| address.focus(window, cx));
    let (connect, fake_car) = (Rc::new(connect), Rc::new(fake_car));
    window.open_dialog(cx, move |dialog, window, _| {
        let (input, connect) = (address.clone(), connect.clone());
        let fake_car = fake_car.clone();
        dialog
            .w(rems(36.).to_pixels(window.rem_size()))
            .title("Connect to a hub")
            .child(
                v_form().child(
                    field()
                        .label("Address")
                        .description("Remembered for next time.")
                        .child(Input::new(&address)),
                ),
            )
            .on_ok(move |_, window, cx| {
                let address = with_port(input.read(cx).value().trim());
                if address.is_empty() {
                    return false;
                }
                connect(address, window, cx);
                true
            })
            .footer(
                DialogFooter::new()
                    .gap_2()
                    .children(buttons(move |sort, window: &mut Window, cx: &mut App| {
                        window.close_dialog(cx);
                        fake_car(sort, window, cx);
                    }))
                    .child(div().flex_1())
                    .child(
                        DialogClose::new().child(Button::new("cancel").outline().label("Cancel")),
                    )
                    .child(
                        DialogAction::new()
                            .child(Button::new("connect").primary().label("Connect")),
                    ),
            )
    });
}

/// People remember the hub's address, not its port.
fn with_port(address: &str) -> String {
    if address.is_empty() || address.contains(':') {
        address.into()
    } else {
        format!("{address}:{}", cancraft_core::hub::DEFAULT_PORT)
    }
}

#[cfg(test)]
mod tests {
    use super::with_port;

    #[test]
    fn the_port_is_optional() {
        assert_eq!(with_port("10.0.0.2"), "10.0.0.2:8735");
        assert_eq!(with_port("10.0.0.2:9000"), "10.0.0.2:9000");
        assert_eq!(with_port(""), "");
    }
}
