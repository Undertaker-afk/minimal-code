//! In-memory chat actions from the sidebar.

use std::cell::Cell;

use gpui_kit::component::{
    Disableable, WindowExt,
    button::Button,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::App;
use crate::chat::ChatId;
use crate::theme::{CHAT_DIALOG_WIDTH, control, palette, space, text};

impl App {
    pub(crate) fn rename_chat(&mut self, id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(chat) = self.chats.get(id) else {
            return;
        };
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_placeholder("Chat name", window, cx);
            input.set_value(chat.title.clone(), window, cx);
            input
        });
        let app = cx.entity();
        let submit = cx.subscribe_in(&name, window, move |this, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
            }
            if let InputEvent::PressEnter { shift: false, .. } = event {
                let title = input.read(cx).value();
                if this.chats.rename(id, &title) {
                    this.persist_title(id, cx);
                    window.close_dialog(cx);
                    cx.notify();
                }
            }
        });
        let needs_focus = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            let _keep_subscription = &submit;
            if needs_focus.replace(false) {
                name.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            }
            let invalid = name.read(cx).value().trim().is_empty();
            let name = name.clone();
            let app = app.clone();
            dialog
                .title("Rename chat")
                .w(px(CHAT_DIALOG_WIDTH))
                .close_button(false)
                // Enter reaches the dialog too; only a valid rename may close it.
                .on_ok(|_, _, _| false)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2))
                        .child(Input::new(&name).h(px(control::ROW)))
                        .when(invalid, |this| {
                            this.child(
                                div()
                                    .text_size(px(text::SM))
                                    .text_color(palette(cx).text_muted)
                                    .child("Enter a chat name."),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(space::S2))
                                .child(cancel_button())
                                .child(
                                    Button::new("save-chat-name")
                                        .outline()
                                        .h(px(control::ROW))
                                        .label("Save")
                                        .disabled(invalid)
                                        .on_click(move |_, window, cx| {
                                            let title = name.read(cx).value();
                                            app.update(cx, |this, cx| {
                                                if this.chats.rename(id, &title) {
                                                    this.persist_title(id, cx);
                                                    window.close_dialog(cx);
                                                    cx.notify();
                                                }
                                            });
                                        }),
                                ),
                        ),
                )
        });
    }

    pub(crate) fn confirm_delete_chat(&mut self, id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let Some(chat) = self.chats.get(id) else {
            return;
        };
        let prompt = format!("Delete “{}”? This cannot be undone.", chat.title);
        let app = cx.entity();
        let cancel_focus = cx.focus_handle();
        let delete_focus = cx.focus_handle();
        let needs_focus = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if needs_focus.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let app = app.clone();
            let delete_focus = delete_focus.clone();
            dialog
                .title("Delete chat")
                .w(px(CHAT_DIALOG_WIDTH))
                .close_button(false)
                .child(
                    div().flex().flex_col().gap(px(space::S4)).child(prompt.clone()).child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(space::S2))
                            .child(cancel_button().track_focus(&cancel_focus))
                            .child(
                                Button::new("delete-chat")
                                    .outline()
                                    .h(px(control::ROW))
                                    .label("Delete")
                                    .track_focus(&delete_focus.clone())
                                    .on_click(move |event, window, cx| {
                                        // The key can reach this only by Tab to the button: Cancel has the
                                        // focus first, so Enter or Space there never deletes.
                                        let deliberate = match event {
                                            ClickEvent::Mouse(_) | ClickEvent::Touch(_) => true,
                                            _ => delete_focus.is_focused(window),
                                        };
                                        if deliberate {
                                            window.close_dialog(cx);
                                            app.update(cx, |this, cx| {
                                                this.end_session(id, cx);
                                                let stored = this.chats.get(id).and_then(|chat| chat.stored.clone());
                                                if this.chats.delete(id) {
                                                    this.forget_stored(stored);
                                                    this.restore_draft(window, cx);
                                                    let app = cx.entity();
                                                    window.defer(cx, move |window, cx| {
                                                        app.update(cx, |this, cx| this.focus_prompt(window, cx));
                                                    });
                                                }
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    ),
                )
        });
    }
}

fn cancel_button() -> Button {
    Button::new("cancel-chat-action")
        .outline()
        .h(px(control::ROW))
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx))
}
