//! Files attached to the message being written: picked, dropped or pasted.
//! Only their paths are kept, and pasted pictures in memory; the session reads
//! them when the message is sent.

use std::path::{Path, PathBuf};

use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    notification::Notification,
};
use gpui_kit::*;
use mc_runtime::UserInput;

use crate::theme::{Palette, palette, radius, space, text};
use crate::{App, backdrop};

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

/// A pasted picture's name; `index` counts the draft's pictures from zero.
/// Why a session would refuse this prompt, if that is already certain.
pub fn refusal(root: Option<&Path>, paths: &[PathBuf]) -> Option<String> {
    let Some(root) = root else {
        return Some("Choose a project folder first.".to_owned());
    };
    let outside = paths.iter().find(|path| !path.starts_with(root))?;
    Some(format!(
        "{} is outside the project folder. Remove it or copy it into the project.",
        file_name(outside)
    ))
}

/// The prompt as the session takes it: the text, then files and pasted pictures.
/// Paths inside the project become relative; the backend refuses all others.
pub fn inputs(text: &str, root: Option<&Path>, paths: &[PathBuf], images: &[gpui_kit::Image]) -> Vec<UserInput> {
    let text = (!text.is_empty()).then(|| UserInput::Text(text.to_owned()));
    let files = paths.iter().map(|path| {
        let inside = root.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(path);
        let path = inside.to_string_lossy().replace('\\', "/");
        let extension = inside.extension().and_then(|extension| extension.to_str());
        let picture = extension.is_some_and(|extension| {
            ["png", "jpg", "jpeg", "gif", "webp"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        });
        if picture {
            UserInput::Image { path }
        } else {
            UserInput::File { path }
        }
    });
    let pictures = images.iter().enumerate().map(|(index, image)| UserInput::ImageBytes {
        name: image_name(index),
        bytes: image.bytes.clone(),
    });
    text.into_iter().chain(files).chain(pictures).collect()
}

pub fn image_name(index: usize) -> String {
    format!("Pasted image {}", index + 1)
}

/// A neutral message in the window's corner. Fixed texts only, so nothing
/// private or secret can end up on screen.
fn show_problem(message: &'static str, window: &mut Window, cx: &mut gpui_kit::App) {
    let note = Notification::new().icon(IconName::TriangleAlert).message(message);
    window.push_notification(note, cx);
}

/// What a paste adds to the draft in place of text.
#[derive(Debug, PartialEq)]
enum Pasted {
    Files(Vec<PathBuf>),
    Image(Image),
}

/// Copied files win. A picture counts only without text beside it, because
/// office programs copy text together with a picture of it.
fn pasted(entries: &[ClipboardEntry]) -> Option<Pasted> {
    let files: Vec<PathBuf> = entries
        .iter()
        .filter_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(paths) => Some(paths.paths()),
            _ => None,
        })
        .flatten()
        .cloned()
        .collect();
    if !files.is_empty() {
        return Some(Pasted::Files(files));
    }
    if entries
        .iter()
        .any(|entry| matches!(entry, ClipboardEntry::String(text) if !text.text().is_empty()))
    {
        return None;
    }
    entries.iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(Pasted::Image(image.clone())),
        _ => None,
    })
}

/// Dropped or pasted paths: the folder that becomes the project (only where one
/// can still be chosen), the files to attach, and whether a folder is left over.
fn sort_paths(
    paths: Vec<PathBuf>,
    can_choose_project: bool,
    is_folder: impl Fn(&Path) -> bool,
) -> (Option<PathBuf>, Vec<PathBuf>, bool) {
    let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| is_folder(path));
    let mut folders = folders.into_iter();
    let project = if can_choose_project { folders.next() } else { None };
    (project, files, folders.next().is_some())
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
                // Fails only when the window is gone.
                let _ = cx.update(|window, cx| show_problem("Couldn't open the folder dialog.", window, cx));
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
                    let _ = cx.update(|window, cx| show_problem("Couldn't open the file dialog.", window, cx));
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

    /// Adds dropped or pasted paths to the open draft. On the start page a
    /// folder becomes the project instead.
    fn add_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.chats.active_id();
        let (project, files, folder_left) = sort_paths(paths, target.is_none(), Path::is_dir);
        if project.is_some() {
            self.chats.new_project_folder = project;
        }
        if let Some(draft) = self.chats.draft_mut(target) {
            draft.add_files(files);
        }
        if folder_left {
            let message = if target.is_none() {
                "Only one folder can be the project folder."
            } else {
                "Folders can't be attached. Add files instead."
            };
            show_problem(message, window, cx);
        }
        cx.notify();
    }

    /// Takes files and pictures out of a paste. False leaves it to the input
    /// field, which inserts the text.
    pub(crate) fn paste_attachments(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match pasted(item.entries()) {
            Some(Pasted::Files(paths)) => self.add_paths(paths, window, cx),
            Some(Pasted::Image(image)) => {
                if let Some(draft) = self.chats.draft_mut(self.chats.active_id()) {
                    draft.add_image(image);
                    cx.notify();
                }
            }
            None => return false,
        }
        true
    }

    /// Covers the window while files are dragged over it, and takes the drop.
    /// See-through and without effect on the mouse otherwise.
    pub(crate) fn drop_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        let hint = if self.chats.active().is_some() {
            "Drop files to attach"
        } else {
            "Drop files to attach, or a folder to use as the project"
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .p(px(space::S4))
            .bg(cx.theme().overlay)
            .opacity(0.)
            .drag_over::<ExternalPaths>(|style, _, _, _| style.opacity(1.))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.add_paths(paths.paths().to_vec(), window, cx);
                this.focus_prompt(window, cx);
            }))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_2()
                    .border_dashed()
                    .border_color(colors.border_strong)
                    .rounded(px(radius::LG))
                    .child(
                        backdrop::surface(radius::FULL, cx)
                            .px(px(space::S6))
                            .py(px(space::S3))
                            // Above the glass.
                            .child(div().relative().child(hint)),
                    ),
            )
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
        let draft = self.chats.draft();
        if draft.attachments.is_empty() && draft.images.is_empty() {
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
        let images = draft.images.iter().enumerate().map(|(index, image)| {
            let id = image.id();
            chip(image_name(index), colors).pr(px(space::S1)).child(
                Button::new(SharedString::from(format!("remove-image-{target:?}-{id}")))
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip("Remove image")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.chats.active_id() == target
                            && let Some(draft) = this.chats.draft_mut(target)
                        {
                            draft.images.retain(|image| image.id() != id);
                            cx.notify();
                        }
                    })),
            )
        });
        Some(
            div()
                .relative()
                .flex()
                .flex_wrap()
                .gap(px(space::S2))
                .children(chips)
                .children(images),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Pasted, file_name, pasted, sort_paths};
    use gpui_kit::{ClipboardEntry, ClipboardString, ExternalPaths, Image, ImageFormat};
    use std::path::PathBuf;

    #[test]
    fn pasted_text_stays_text_and_files_and_pictures_are_attached() {
        let text = ClipboardEntry::String(ClipboardString::new("hello".into()));
        let image = Image::from_bytes(ImageFormat::Png, vec![1]);
        let picture = ClipboardEntry::Image(image.clone());
        let files = ClipboardEntry::ExternalPaths(ExternalPaths(vec![PathBuf::from("a.rs")].into()));
        assert_eq!(pasted(std::slice::from_ref(&text)), None);
        assert_eq!(pasted(&[text.clone(), picture.clone()]), None);
        assert_eq!(pasted(&[picture]), Some(Pasted::Image(image)));
        assert_eq!(pasted(&[text, files]), Some(Pasted::Files(vec!["a.rs".into()])));
    }

    #[test]
    fn a_folder_becomes_the_project_only_on_the_start_page() {
        let paths = || vec![PathBuf::from("dir"), PathBuf::from("a.rs")];
        let is_folder = |path: &std::path::Path| path.extension().is_none();
        let file = vec![PathBuf::from("a.rs")];
        assert_eq!(
            sort_paths(paths(), true, is_folder),
            (Some("dir".into()), file.clone(), false)
        );
        assert_eq!(sort_paths(paths(), false, is_folder), (None, file, true));
        let two = vec!["one".into(), "two".into()];
        assert_eq!(sort_paths(two, true, is_folder), (Some("one".into()), vec![], true));
    }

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

    #[test]
    fn the_prompt_keeps_order_and_names_project_files_relative_to_the_project() {
        use mc_runtime::UserInput;
        let root = std::path::Path::new("project");
        let paths = [root.join("src").join("main.rs"), root.join("Shot.PNG")];
        let picture = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, vec![1, 2, 3]);
        let inputs = super::inputs("look", Some(root), &paths, &[picture]);
        assert!(matches!(&inputs[0], UserInput::Text(text) if text == "look"));
        assert!(matches!(&inputs[1], UserInput::File { path } if path == "src/main.rs"));
        assert!(matches!(&inputs[2], UserInput::Image { path } if path == "Shot.PNG"));
        assert!(matches!(&inputs[3], UserInput::ImageBytes { bytes, .. } if bytes == &[1, 2, 3]));
        assert_eq!(inputs.len(), 4);
        assert!(super::inputs("", Some(root), &[], &[]).is_empty());
    }

    #[test]
    fn a_missing_folder_or_a_file_outside_it_is_refused_before_sending() {
        let root = std::path::Path::new("project");
        assert!(super::refusal(None, &[]).is_some());
        assert_eq!(super::refusal(Some(root), &[root.join("a.rs")]), None);
        let reason = super::refusal(Some(root), &["elsewhere/key.txt".into()]).unwrap();
        assert!(reason.starts_with("key.txt is outside"), "{reason}");
    }
}
