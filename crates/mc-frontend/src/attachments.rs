//! Files attached to the message being written. Only their paths are kept;
//! nothing is read or sent until a backend is connected.

use std::path::{Path, PathBuf};

use gpui_kit::component::{
    Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
};
use gpui_kit::*;

use crate::App;
use crate::theme::{Palette, palette, radius, space, text};

/// Lucide's paperclip; the component library's default icons do not have it.
const PAPERCLIP: &[u8] = include_bytes!("../assets/icons/paperclip.svg");

pub fn paperclip() -> Icon {
    Icon::default().data(PAPERCLIP)
}

/// The file's name without its folders.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Opens the system's folder dialog. Cancelling it does nothing.
pub fn pick_folder(
    prompt: &'static str,
    window: &mut Window,
    cx: &mut Context<App>,
    chosen: impl FnOnce(&mut App, PathBuf, &mut Window, &mut Context<App>) + 'static,
) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(prompt.into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let folder = match picked.await {
            Ok(Ok(Some(paths))) => paths.into_iter().next(),
            Ok(Err(error)) => {
                eprintln!("folder dialog failed: {error}");
                return;
            }
            _ => None,
        };
        if let Some(folder) = folder {
            // Fails only when the window is gone.
            let _ = this.update_in(cx, |this, window, cx| chosen(this, folder, window, cx));
        }
    })
    .detach();
}

/// A box with a file's name, as shown in the input field and in messages.
pub fn chip(name: String, colors: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::S2))
        .max_w_full()
        .px(px(space::S3))
        .py(px(space::S1))
        .border_1()
        .border_color(colors.border)
        .rounded(px(radius::MD))
        .text_size(px(text::SM))
        .child(paperclip().small().text_color(colors.text_muted))
        .child(div().min_w_0().truncate().child(name))
}

impl App {
    /// Opens the system's file dialog.
    pub(crate) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.chats.active_id();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            // Cancelling the dialog gives no files.
            let files = match picked.await {
                Ok(Ok(files)) => files.unwrap_or_default(),
                Ok(Err(error)) => {
                    eprintln!("file dialog failed: {error}");
                    return;
                }
                Err(_) => return,
            };
            // Fails only when the window is gone.
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(draft) = this.chats.draft_mut(target) {
                    draft.add_files(files);
                    if this.chats.active_id() == target {
                        this.focus_prompt(window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// The start page's folder choice is reused for subsequent new chats.
    pub(crate) fn pick_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        pick_folder("Choose project folder", window, cx, |this, folder, _, cx| {
            this.chats.new_project_folder = Some(folder);
            cx.notify();
        });
    }

    /// The attached files above the input, each with a button to remove it.
    pub(crate) fn attachment_chips(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.chats.draft().attachments.is_empty() {
            return None;
        }
        let target = self.chats.active_id();
        let colors = palette(cx);
        let chips = self.chats.draft().attachments.iter().enumerate().map(|(index, path)| {
            let path = path.clone();
            chip(file_name(&path), colors).pr(px(space::S1)).child(
                Button::new(SharedString::from(format!("remove-file-{target:?}-{index}")))
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip("Remove file")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.chats.active_id() == target
                            && let Some(draft) = this.chats.draft_mut(target)
                            && draft.attachments.get(index).is_some_and(|file| file == &path)
                        {
                            draft.attachments.remove(index);
                            cx.notify();
                        }
                    })),
            )
        });
        Some(div().relative().flex().flex_wrap().gap(px(space::S2)).children(chips))
    }
}

#[cfg(test)]
mod tests {
    use super::file_name;
    use std::path::PathBuf;

    #[test]
    fn a_file_is_attached_only_once() {
        let mut draft = crate::chat::Draft::default();
        draft.add_files(vec!["a/one.rs".into(), "b/one.rs".into(), "b/one.rs".into()]);
        assert_eq!(
            draft.attachments,
            [PathBuf::from("a/one.rs"), PathBuf::from("b/one.rs")]
        );
    }

    #[test]
    fn chips_show_the_name_without_folders() {
        assert_eq!(file_name(&PathBuf::from("src/main.rs")), "main.rs");
    }
}
