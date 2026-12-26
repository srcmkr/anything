//! The dialog that asks for a new name.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{App, AppContext as _, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _};
use gpui_component::{
    ActiveTheme as _, WindowExt as _,
    input::{Input, InputState},
    v_flex,
};
use rust_i18n::t;

use crate::desktop::{self, RenameError};

/// How much of a name is selected at first: all but the extension, which
/// mostly stays. Folders have none.
fn stem_len(name: &str, is_dir: bool) -> usize {
    let stem = match name.rfind('.') {
        Some(dot) if dot > 0 && !is_dir => &name[..dot],
        _ => return name.len(),
    };
    match stem.strip_suffix(".tar") {
        Some(stem) if !stem.is_empty() => stem.len(),
        _ => stem.len(),
    }
}

/// Asks for a new name for `path`, called `name` in the index, and renames
/// it. `done` gets the old path and the new name (as kept in the index). If
/// it does not work, the dialog stays open and says why.
pub fn ask(
    path: PathBuf,
    name: String,
    is_dir: bool,
    window: &mut Window,
    cx: &mut App,
    done: impl Fn(&Path, String, &mut App) + 'static,
) {
    let input = cx.new(|cx| InputState::new(window, cx));
    input.update(cx, |input, cx| {
        input.set_value(name.clone(), window, cx);
        input.set_selected_range(0..stem_len(&name, is_dir), cx);
    });
    // The field may not take every character of a strange name; what counts
    // as a change is what was typed.
    let before = input.read(cx).value();
    // What went wrong, and with which name.
    let problem: Rc<RefCell<Option<(String, String)>>> = Rc::default();
    let busy = Rc::new(Cell::new(false));
    let done = Rc::new(done);

    window.open_alert_dialog(cx, {
        let input = input.clone();
        move |alert, _, cx| {
            let typed = input.read(cx).value();
            let message = problem.borrow().as_ref().filter(|(name, _)| *name == *typed).map(|(_, text)| text.clone());
            let (path, before, input) = (path.clone(), before.clone(), input.clone());
            let (problem, busy, done) = (problem.clone(), busy.clone(), done.clone());
            alert
                .confirm()
                .title(t!("rename.title"))
                .ok_text(t!("rename.title"))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&input))
                        .when_some(message, |this, message| {
                            this.child(div().text_sm().text_color(cx.theme().danger).child(message))
                        }),
                )
                .on_ok(move |_, window, cx| {
                    let name = input.read(cx).value().to_string();
                    if name == *before {
                        return true;
                    }
                    if busy.replace(true) {
                        return false;
                    }
                    let task = cx.background_spawn({
                        let (path, name) = (path.clone(), name.clone());
                        async move { desktop::rename(&path, &anything_core::name::to_os(&name)) }
                    });
                    let (path, problem, busy, done) = (path.clone(), problem.clone(), busy.clone(), done.clone());
                    window
                        .spawn(cx, async move |cx| {
                            let result = task.await;
                            cx.update(|window, cx| {
                                busy.set(false);
                                let text = match result {
                                    Ok(_) => {
                                        window.close_dialog(cx);
                                        done(&path, name, cx);
                                        return;
                                    }
                                    Err(RenameError::Taken) => t!("rename.taken").into_owned(),
                                    Err(RenameError::Invalid) => t!("rename.invalid").into_owned(),
                                    Err(RenameError::Other(error)) => t!("note.failed", error = error).into_owned(),
                                };
                                *problem.borrow_mut() = Some((name, text));
                                window.refresh();
                            })
                            .ok();
                        })
                        .detach();
                    false
                })
        }
    });
    input.update(cx, |input, cx| input.focus(window, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_name_without_its_extension() {
        let selected = |name: &'static str, is_dir| &name[..stem_len(name, is_dir)];
        assert_eq!(selected("Rechnung.pdf", false), "Rechnung");
        assert_eq!(selected("Rechnung 1.2.pdf", false), "Rechnung 1.2");
        assert_eq!(selected("backup.tar.gz", false), "backup");
        assert_eq!(selected(".tar.gz", false), ".tar");
        assert_eq!(selected(".bashrc", false), ".bashrc");
        assert_eq!(selected("README", false), "README");
        assert_eq!(selected("Fotos 24.12", true), "Fotos 24.12");
    }
}
