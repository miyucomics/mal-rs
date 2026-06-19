#![warn(clippy::pedantic)]

use rustyline::{Editor, history::DefaultHistory};
use std::cell::RefCell;

thread_local! {
    static EDITOR : RefCell<Wrapper> = {
        let mut editor = Editor::new().unwrap();
        let _ = editor.load_history(".history");
        RefCell::new(Wrapper { editor })
    };
}

// just exists so history can automatically be saved when the editor is dropped
struct Wrapper {
    editor: Editor<(), DefaultHistory>,
}

impl Drop for Wrapper {
    fn drop(&mut self) {
        let _ = self.editor.save_history(".history");
    }
}

#[must_use]
pub fn readline(prompt: &str) -> Option<String> {
    EDITOR.with_borrow_mut(|wrapper| match wrapper.editor.readline(prompt) {
        Ok(line) => {
            if !line.trim().is_empty() {
                let _ = wrapper.editor.add_history_entry(line.as_str());
            }
            Some(line)
        }
        Err(_) => None,
    })
}
